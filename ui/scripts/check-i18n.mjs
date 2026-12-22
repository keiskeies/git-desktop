#!/usr/bin/env node
/**
 * Guards the engine i18n contract: every message key a Rust command can emit
 * must have copy in every locale, so users never see a raw key such as
 * `push.rejected` in the UI. Scans ApiError/GitError constructors, domain
 * `#[error("...")]` display keys and message_key() match arms.
 *
 * The second half guards the *screen* copy: every translation key the UI
 * references literally must exist, because i18next falls back to rendering the
 * key itself - a missing entry shows up on screen as `context.openEditorDisabled`
 * in an otherwise localised menu, which a build can only catch mechanically.
 *
 * Scope and its limits, stated so the gate is not trusted beyond what it does:
 * - a literal that is the direct first argument of a translate call
 *   (`t('ns.key')`, `i18n.t('ns.key')`, `translate('ns.key', t)`) must resolve in
 *   full: its namespace must exist *and* the key must sit in it (TRANSLATE_CALL);
 * - any other namespaced string literal is checked only when its namespace is
 *   known (see the note on the broad pass above the `namespaces` skip) — outside
 *   a call position a dotted literal is as often a version tag or a config path
 *   as copy, and demanding copy for `github.com` is how gates get switched off;
 * - keys built at runtime (`t(`status.${kind}`)`, `t(error)`, table lookups) cannot
 *   be resolved statically, so the scan checks that every *literal half* of such an
 *   expression exists where it is written as a literal (e.g. the `status.*` table is
 *   covered by the status namespace itself, and enum-keyed helpers are typed against
 *   the Rust enum, which check-bindings mirrors);
 * - a string that is the value of a `code:` property is an engine diagnostic
 *   code rather than a message key, and is excluded (only `messageKey` reaches
 *   i18next);
 * - a key literal carrying the `__unknown__` marker is excluded, but only inside
 *   `__tests__`: see UNKNOWN_MARKER for why forward-compatibility probes need it
 *   and why production sources may not use it;
 * - plurals are matched by stem, since i18next resolves `key` to `key_one` /
 *   `key_other` and a copy catalog stores only the suffixed forms.
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { transformSync } from 'esbuild';

const here = path.dirname(fileURLToPath(import.meta.url));
const uiRoot = path.resolve(here, '..');
const repoRoot = path.resolve(uiRoot, '..');

/**
 * Evaluate one TS module and return its exports. The catalog is split one
 * namespace per file, so relative `require`s are resolved and evaluated here
 * with a cache — esbuild transforms a single file at a time and would otherwise
 * leave a `require('./locales/x')` that nothing can answer, which Node reports as
 * ambiguous module syntax rather than as a missing copy key.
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

const { resources } = await loadModule(path.join(uiRoot, 'src/i18n/resources.ts'));
const { engineMessages } = await loadModule(path.join(uiRoot, 'src/i18n/engineMessages.ts'));
// The file-kind classifier doubles as this gate's file-name oracle — see
// LOOKS_LIKE_FILE. It is dependency-free by design (`fileKind.ts` states the rule),
// so evaluating it here needs no more than the module loader this script already has.
const { fileKindOf } = await loadModule(path.join(uiRoot, 'src/lib/fileKind.ts'));

const leaves = (node, prefix = '') =>
  Object.entries(node).flatMap(([key, value]) =>
    value && typeof value === 'object' ? leaves(value, prefix ? `${prefix}.${key}` : key) : [prefix ? `${prefix}.${key}` : key],
  );

/**
 * The forms a Rust source can write a `message_key` in. Each is keyed on the *shape*
 * of the code rather than on the text of the key, because the gate's whole value is
 * that a new error arm fails the build: a pattern that guessed at key names would
 * need maintaining, and a missed arm shows up on screen as a raw key.
 *
 * - `Self::new("CODE", "ns.key")` and any other error constructor: the two-argument
 *   shape is what carries a message key, whatever the type is called. An earlier
 *   revision matched only `ApiError` / `GitError` by name and silently skipped every
 *   helper that builds through `Self::new`.
 * - `"E_CODE", "ns.key"`: the positional pair handed to `GitError::new`, `mapped`,
 *   `succeed_or_conflict` and `into_result`. Matching the `E_` prefix of the diagnostic
 *   code (core's documented naming) keeps the shape without matching the far more
 *   common adjacent-string pairs of paths and file names in the adapter tests.
 * - `Err("ns.key")`: a validator that returns the key itself (`Result<(), &'static
 *   str>`), which is how the submodule and worktree path checks report.
 * - `message_key: "ns.key"` (and any `*_key:` field): a struct literal, used by the
 *   settings issues and the fetch-step DTOs. The optional spelling `error_key:
 *   Some("ns.key")` needs its own pattern: the literal sits inside `Some(...)` and the field
 *   pattern stops at the parenthesis. Measured over the same two trees the optional form adds
 *   exactly one key (`error.git_unparsable_version`) and no noise — a `*_key:` field has no
 *   non-copy use here, unlike the bare `Some("…")` form the `#[error]` note above rejects.
 * - `=> Some("ns.key")`: an arm of a function returning `Option<&'static str>`, which is
 *   how an enum reports copy only for the states worth showing (the watch modes). The
 *   bare `=> "ns.key"` shape above cannot see it, and matching `Some("…")` anywhere
 *   would: measured over core/src and src-tauri/src, ten literals sit inside `Some(...)`,
 *   and seven of them are fixtures or config keys (`Some("github.com")`, `Some("user.name")`,
 *   `Some("v1.0")`). Anchoring on the arm arrow keeps the shape and drops the noise; the
 *   reverse spelling `Some("user.name") =>` is a match *pattern* and stays unmatched.
 *
 * - `E_CODE, "ns.key"` with the code as an *identifier*: the same positional pair, but
 *   spelled with one of the `E_*` constants this crate publishes instead of a literal.
 *   Measured over core/src and src-tauri/src, the literal form above sees 319 of the
 *   engine's keys and this form adds exactly the two the recovery lane mints
 *   (`config.repair_refused`, `repair.unavailable`) plus `config.failed` it already had —
 *   no noise, because the `E_` prefix is this project's diagnostic-code naming and is
 *   never used for a path, config key or fixture. Anchoring on the prefix rather than on
 *   `[A-Z_]+` keeps a `(PATH, "a.txt")`-shaped pair out of the catalogue.
 * - `"job.x"`: a job title key. These are invisible to every other pattern because
 *   `Router::run_job` takes the key as a bare string argument that carries no code and no
 *   `_key:` field, and `JobHandle::MESSAGE_KEY` holds the cancellation copy in a `const`.
 *   A bare dotted literal is normally refused (see below), so this is a deliberate
 *   namespace exception: measured over the same two trees, the `job.` namespace has 12
 *   literals in 3 files and all 12 are job titles, because the namespace exists only for
 *   the Task Center label. Codes in the `jobs.` namespace do not match — the quote has to
 *   sit directly in front of `job.`.
 *
 * - A function whose *name* ends in `_key` and whose return type is a static string
 *   hands back copy, so every literal it can reach is a key — including the ones written
 *   as `if … { "ns.key" } else { "ns.other" }`, which no arm- or field-shaped pattern
 *   above can see. Measured over core/src and src-tauri/src: nine functions match
 *   (`action_key`, `erase_message_key`, `label_key`, `message_key`, `platform_key`,
 *   `save_message_key`, `settings_key`, `summary_key`, `warning_key`) and they add three
 *   keys over 383 (`clone.done`, `clone.partial`, `rebase.invalid_todo`) — all three real,
 *   all three already carrying copy, and all three invisible before this pass existed.
 *   The two anchors are load-bearing: dropping the name and keeping only `-> &'static str`
 *   matches 33 functions whose literals are *not* copy (`file_name`, `thread_name`,
 *   `placeholder`), and dropping the return type reads the dotted literals that sit in a
 *   `const` array of module markers (`"settings.gradle"`) or inside a `#[test]`
 *   (`"diff.custom.textconv"`). Either relaxation makes the gate demand copy for a file
 *   name, which is the "fails on unrelated edits and gets switched off" failure mode.
 *   The convention this pass depends on is therefore a rule for Rust authors: a function
 *   that returns a message key is named `*_key` and returns `&'static str`.
 *
 * Test code is out of scope, symmetrically with the UI half below: `TEST_GATE` plus
 * `testGatedRanges` hold the rule and why skipping it cannot hide a shipped defect, and
 * `--list-test-gated` prints every key the exemption covers so the relaxation stays
 * auditable. The mask in `blankNonCode` is load-bearing: two files (`errorscan.rs`,
 * `blocking.rs`) carry the marker inside a string literal rather than gating an item, and
 * `command_tags.rs` counts a brace as a character literal, so a raw-text scan would either
 * over-exempt production code or demand copy for punctuation.
 *
 * Deliberately *not* matched: a bare dotted literal anywhere. Measured over core/src
 * and src-tauri/src that form is dominated by fixtures (`a.txt`), git config keys
 * (`core.autocrlf`) and remote hosts (`github.com`), so a gate built on it would fail
 * on unrelated edits and be switched off - the failure mode this file's own history
 * (17 keys shipping without copy) is here to prevent.
 */
const ENGINE_KEY_PATTERNS = [
  /\b(?:[A-Z]\w*|Self)::new\(\s*"[^"]*"\s*,\s*"([a-z][a-z0-9_]*\.[a-z0-9_.]+)"/g,
  /"E_[A-Z0-9_]*"\s*,\s*"([a-z][a-z0-9_]*\.[a-z0-9_.]+)"/g,
  /\bE_[A-Z0-9_]+\s*,\s*"([a-z][a-z0-9_]*\.[a-z0-9_.]+)"/g,
  /\bErr\(\s*"([a-z][a-z0-9_]*\.[a-z0-9_.]+)"\s*\)/g,
  /\b[a-z_]*key:\s*"([a-z][a-z0-9_]*\.[a-z0-9_.]+)"/g,
  // The same field when the struct makes it optional: the literal is inside `Some(...)` and
  // the field pattern above stops at the parenthesis. `#[error(…)]` proves a bare `Some("…")`
  // anywhere is too wide, but a `_key:` *field* has no non-copy use in this workspace —
  // measured over core/src and src-tauri/src, the shape adds exactly one key
  // (`error.git_unparsable_version`, the Git-probe verdict) and no noise.
  /\b[a-z_]*key:\s*Some\(\s*"([a-z][a-z0-9_]*\.[a-z0-9_.]+)"/g,
  /#\[error\("([a-z][a-z0-9_.]*)"\)\]/g,
  /=> "([a-z][a-z0-9_]*\.[a-z0-9_.]+)"/g,
  /=> Some\(\s*"([a-z][a-z0-9_]*\.[a-z0-9_.]+)"\s*\)/g,
  /"(job\.[A-Za-z0-9_]+)"/g,
];

/**
 * The head of a function that hands back copy: a name ending in `_key` and a return type
 * of `&'static str`. Both halves of the anchor are load-bearing — see the note above.
 * The capture ends on the body's opening brace so the body can be walked from there.
 */
const KEY_FUNCTION = /\bfn\s+(\w*_key)\s*(?:<[^>]*>)?\s*\((?:[^{}]|"[^"]*")*\)\s*->\s*&\s*'static\s+str\s*\{/g;

/** Any dotted lowercase literal, used only *inside* a function already anchored as a key source. */
const DOTTED_LITERAL = /"([a-z][a-z0-9_]*\.[a-z0-9_.]+)"/g;

/**
 * The exact marker this project spells test gating with. Measured over core/src and
 * src-tauri/src: 116 occurrences, and not one alternate spelling (`cfg all tests`,
 * `cfg(test, feature = …)`) — so matching the literal is a fact about this tree rather
 * than a guess at Rust grammar. Two consequences are pinned by `selfTest`: a line whose
 * text merely *contains* the marker is not gating (`errorscan.rs` advances over the
 * sequence byte by byte and `blocking.rs` cuts its own walk at `text.find(…)`, so the
 * marker lives inside a string literal there), and the attribute binds the *next* item,
 * which is a `mod tests` in 101 of the 116 cases and a bare helper or fixture type in
 * the other 15 (`command_tags.rs`'s walker, `cli.rs`'s test-only clone-plan mirror).
 */
const TEST_GATE = /^[ \t]*#\[cfg\(test\)\][ \t]*$/gm;

/**
 * A copy of `source` with every comment, string and character literal replaced by spaces.
 * Length and line breaks are preserved, so an index in the mask is the same index in the
 * source and the key patterns can keep matching against the real text while anything that
 * counts delimiters reads the mask.
 *
 * The mask exists because this tree contains the shapes that break a naive brace count:
 * `errorscan.rs` steps over the byte sequence `#[cfg(test)]` and `blocking.rs` cuts its own
 * source walk at `text.find("#[cfg(test)]")`, so the marker appears *inside a string* in
 * three places, and format strings hold `{}` pairs that are not delimiters. Prose is not
 * structure, and a scanner that reads it as structure eventually mis-places a boundary.
 * Rust's nested block comments are nested here for the same reason a flat search for the
 * terminator is not.
 */
function blankNonCode(source) {
  const out = source.split('');
  const blank = (from, to) => {
    for (let i = from; i < to && i < out.length; i += 1) if (out[i] !== '\n') out[i] = ' ';
  };
  const n = source.length;
  let i = 0;
  while (i < n) {
    const c = source[i];
    if (c === '/' && source[i + 1] === '/') {
      const end = source.indexOf('\n', i);
      blank(i, end < 0 ? n : end);
      i = end < 0 ? n : end;
      continue;
    }
    if (c === '/' && source[i + 1] === '*') {
      let depth = 0;
      let j = i;
      while (j < n) {
        if (source.startsWith('/*', j)) { depth += 1; j += 2; }
        else if (source.startsWith('*/', j)) { depth -= 1; j += 2; if (depth === 0) break; }
        else j += 1;
      }
      blank(i, j);
      i = j;
      continue;
    }
    if (c === 'r') {
      let hashes = 0;
      while (source[i + 1 + hashes] === '#') hashes += 1;
      if (source[i + 1 + hashes] === '"') {
        const closer = '"' + '#'.repeat(hashes);
        const end = source.indexOf(closer, i + 2 + hashes);
        const stop = end < 0 ? n : end + closer.length;
        blank(i, stop);
        i = stop;
        continue;
      }
    }
    if (c === '"') {
      let j = i + 1;
      while (j < n && source[j] !== '"') j += source[j] === '\\' ? 2 : 1;
      blank(i, Math.min(j + 1, n));
      i = Math.min(j + 1, n);
      continue;
    }
    if (c === "'") {
      const literal = /^'(?:\\(?:['\\nrt0]|x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]{6}\})|[^'\\\n])'/.exec(source.slice(i, i + 10));
      if (literal) {
        blank(i, i + literal[0].length);
        i += literal[0].length;
        continue;
      }
    }
    i += 1;
  }
  return out.join('');
}

/**
 * The spans of a Rust source that a release build does not compile. The scope of the
 * attribute is the *item* that follows it, so each gate skips whitespace — which in the mask
 * includes the doc comments and the attributes stacked above its item (`command_tags.rs`
 * puts a `#[derive(…)]` under its gate) — and consumes the item header up to its first
 * brace plus the balanced block behind it. That covers the `mod tests` block, a bare
 * `#[cfg(test)] fn` helper and a `#[cfg(test)] mod fixtures` alike, and needs no nesting
 * bookkeeping because anything declared inside a gated `mod` or `impl` inherits the gating.
 *
 * Both bounds fail towards demanding copy rather than towards silence. The gate is matched
 * against the mask, so the marker inside a string literal — `blocking.rs` cuts its own
 * source walk at `text.find(…)`, `errorscan.rs` steps over the byte sequence — has no scope.
 * And the header stops at the first `;`: an item without a block (`use`, `const`) yields a
 * span that ends there instead of reaching into the shipped code that follows, and an
 * attribute whose block never closes yields nothing at all.
 */
function testGatedRanges(source, mask = blankNonCode(source)) {
  const spans = [];
  for (const gate of mask.matchAll(TEST_GATE)) {
    let i = gate.index + gate[0].length;
    while (i < mask.length && mask[i] === '#') {
      const end = mask.indexOf('\n', i);
      i = end < 0 ? mask.length : end;
      while (i < mask.length && /\s/.test(mask[i])) i += 1;
    }
    const brace = mask.indexOf('{', i);
    const stop = mask.indexOf(';', i);
    if (brace < 0) continue;
    if (stop >= 0 && stop < brace) {
      spans.push([gate.index, stop]);
      continue;
    }
    const close = blockEnd(mask, brace);
    if (close < 0) continue;
    spans.push([gate.index, close]);
  }
  return spans;
}

/** Whether `position` falls inside a span that only the test build compiles. */
function isTestGated(spans, position) {
  return spans.some(([start, end]) => position >= start && position < end);
}

/**
 * The index of the brace closing the block that opens at `open`, or `-1` when the block
 * never closes. Reads a mask, never the source: see `blankNonCode`.
 */
function blockEnd(mask, open) {
  let depth = 0;
  for (let i = open; i < mask.length; i += 1) {
    if (mask[i] === '{') depth += 1;
    else if (mask[i] === '}') {
      depth -= 1;
      if (depth === 0) return i;
    }
  }
  return -1;
}

/**
 * The message keys one Rust source can emit, split by whether every mint site sits behind
 * test gating. `keys` is what the gate demands copy for; `testOnly` is reported by
 * `--list-test-gated` so the exemption stays auditable rather than a silent subtraction.
 *
 * The split is per *mint position*, not per file: a fixture that asserts on a key production
 * really does emit (`executors.rs` checks the lane refusal sentences) keeps being demanded
 * from the production arm, and the exemption removes only the keys no release binary can
 * produce — measured over the current tree, that is `edit.stale` and `x.one`, two invented
 * round-trip probes in `executors.rs`'s tests, out of 550 demanded keys.
 */
function engineKeys(source) {
  const mask = blankNonCode(source);
  const spans = testGatedRanges(source, mask);
  const emitted = new Set();
  const testOnly = new Map();
  const add = (key, position) => {
    if (isTestGated(spans, position)) {
      if (!emitted.has(key)) testOnly.set(key, position);
    } else {
      emitted.add(key);
      testOnly.delete(key);
    }
  };
  for (const pattern of ENGINE_KEY_PATTERNS) {
    for (const match of source.matchAll(pattern)) add(match[1], match.index);
  }
  for (const head of source.matchAll(KEY_FUNCTION)) {
    const bodyStart = head.index + head[0].length - 1;
    // The mask decides where the body ends (a format string's braces are not braces);
    // the literals themselves are read from the real text, which is what holds the key.
    const bodyEnd = blockEnd(mask, bodyStart);
    if (bodyEnd < 0) continue;
    const body = source.slice(bodyStart, bodyEnd + 1);
    for (const match of body.matchAll(DOTTED_LITERAL)) add(match[1], bodyStart + match.index);
  }
  return { emitted, testOnly };
}

const keys = new Set();
const testGatedKeys = new Map();
function scan(dir) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) scan(full);
    else if (entry.name.endsWith('.rs')) {
      const source = fs.readFileSync(full, 'utf8');
      const { emitted, testOnly } = engineKeys(source);
      for (const key of emitted) {
        keys.add(key);
        testGatedKeys.delete(key);
      }
      for (const [key, position] of testOnly) {
        if (keys.has(key) || testGatedKeys.has(key)) continue;
        const line = source.slice(0, position).split('\n').length;
        testGatedKeys.set(key, `${path.relative(repoRoot, full).split(path.sep).join('/')}:${line}`);
      }
    }
  }
}
scan(path.join(repoRoot, 'core/src'));
scan(path.join(repoRoot, 'src-tauri/src'));

let failed = false;

/**
 * The locale set is derived, never listed: adding a language is one entry in
 * `resources.ts` (and the engine catalogue), and every gate below follows.
 * Both catalogues must agree, or a locale would ship with a silent half.
 */
const locales = Object.keys(resources);
for (const locale of locales) {
  if (!(locale in engineMessages)) {
    console.error(`${locale}: present in resources.ts but missing from engineMessages.ts`);
    failed = true;
  }
}
for (const locale of Object.keys(engineMessages)) {
  if (!(locale in resources)) {
    console.error(`${locale}: present in engineMessages.ts but missing from resources.ts`);
    failed = true;
  }
}

/**
 * i18next picks a plural form by suffix (`key_one`, `key_other`, and for
 * Russian `key_few` / `key_many`). A language whose CLDR inventory is a single
 * form — zh-TW, ja, ko — carries only `_other` and is *complete*, so parity is
 * measured on the stem: stripping a trailing plural category from each leaf
 * makes the sets comparable across languages. Alongside it, every stem a locale
 * pluralises must own `_other`, because that is the form i18next falls back to
 * when no category matches — a locale that pluralises with only `_one` would
 * render the raw key at counts its rules do not name.
 */
const PLURAL_SUFFIX = /_(zero|one|two|few|many|other)$/;
const stemsOf = (keys) => new Set(keys.map((key) => key.replace(PLURAL_SUFFIX, '')));
for (const [what, tree] of [
  ['translation', (locale) => leaves(resources[locale].translation)],
  ['engineMessages', (locale) => leaves(engineMessages[locale])],
]) {
  for (const locale of locales) {
    const keys = tree(locale);
    const suffixed = new Set(keys.filter((key) => PLURAL_SUFFIX.test(key)).map((key) => key.replace(PLURAL_SUFFIX, '')));
    const have = new Set(keys);
    const orphans = [...suffixed].filter((stem) => !have.has(`${stem}_other`)).sort();
    if (orphans.length > 0) {
      failed = true;
      console.error(`${locale}: ${what} pluralizes ${orphans.length} stem(s) without an _other form:\n  ${orphans.join('\n  ')}`);
    }
  }
}

for (const locale of locales) {
  const available = new Set([...leaves(resources[locale].translation), ...leaves(engineMessages[locale])]);
  const missing = [...keys].filter((key) => !available.has(key)).sort();
  if (missing.length > 0) {
    failed = true;
    console.error(`${locale}: ${missing.length} message key(s) without copy:\n  ${missing.join('\n  ')}`);
  }
}

/**
 * Locale parity: every locale must offer the same key *stems*.
 *
 * Without this, a key added to en-US only still passes the scan above and falls
 * back to English at runtime for every other language, which reads as a broken
 * build rather than a missing translation. Parity is measured on plural stems
 * (see `stemsOf`): each language carries the plural forms its CLDR inventory
 * needs, and comparing raw leaves would flag zh-TW/ja/ko for their canonical
 * `_other`-only shape. The `_other` rule above pins the form i18next needs to
 * exist; this pins the vocabulary.
 */
for (const [name, tree] of [
  ['translation', (locale) => leaves(resources[locale].translation)],
  ['engineMessages', (locale) => leaves(engineMessages[locale])],
]) {
  const byLocale = new Map(locales.map((locale) => [locale, stemsOf(tree(locale))]));
  const all = new Set([...byLocale.values()].flatMap((set) => [...set]));
  for (const locale of locales) {
    const available = byLocale.get(locale);
    const missing = [...all].filter((key) => !available.has(key)).sort();
    if (missing.length > 0) {
      failed = true;
      console.error(`${locale}: ${name} is missing ${missing.length} stem(s):\n  ${missing.join('\n  ')}`);
    }
  }
}

/**
 * Shadowed engine copy: an engine key that the screen catalogue also defines.
 *
 * `index.ts` merges the engine copy *under* the screen copy (`existing ?? value`),
 * so the engineMessages half of a duplicated key can never render. A shadow that
 * drifted from the screen copy is worse than dead code: the engine audit passes,
 * the string greps back like live copy, and the moment the screen entry moves the
 * stale sentence surfaces. Measured history: `submodule.failed`, `compare.unrelated`
 * and `conflict.write_failed` each carried a dead engine copy that said something
 * different from what users saw.
 *
 * Any overlap fails, identical or not: the contract is that a key the screen
 * catalogue owns has no entry here, and the losing copy is deleted rather than
 * maintained. Parity above cannot see this - both halves pass it on their own.
 */
function shadowedKeys(screen, engine) {
  const found = [];
  for (const key of leaves(engine)) {
    let node = screen;
    for (const part of key.split('.')) {
      if (node && typeof node === 'object' && part in node) node = node[part];
      else { node = undefined; break; }
    }
    if (node !== undefined) found.push(key);
  }
  return found.sort();
}

/**
 * Documented exemptions: a shadow whose screen half is in a namespace this audit
 * must not touch, so the diverging engine copy is reported to that owner instead
 * of deleted here. The list must shrink to empty; every entry is a known defect.
 */
const SHADOW_EXEMPT = new Set([]);

for (const locale of ['en-US', 'zh-CN']) {
  const shadowed = shadowedKeys(resources[locale].translation, engineMessages[locale]).filter((key) => !SHADOW_EXEMPT.has(key));
  if (shadowed.length > 0) {
    failed = true;
    console.error(
      `${locale}: ${shadowed.length} engine key(s) shadowed by screen copy — the engineMessages entry never renders, delete it:\n  ${shadowed.join('\n  ')}`,
    );
  }
}

/**
 * Screen copy: literals the UI asks i18next to translate.
 */
const available = new Set([...leaves(resources['en-US'].translation), ...leaves(engineMessages['en-US'])]);
// Both catalogues merge into a single i18next namespace at runtime, so the
// top-level group of either can legitimately appear in a t() literal.
const namespaces = new Set([
  ...leaves(resources['en-US'].translation),
  ...leaves(engineMessages['en-US']),
].map((key) => key.split('.')[0]));
const resolves = (key) =>
  available.has(key) || available.has(`${key}_one`) || available.has(`${key}_other`);

const uiFiles = [];
function collectUi(dir) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) collectUi(full);
    // Generated bindings and the catalogues themselves are not consumers.
    else if (/\.tsx?$/.test(entry.name) && entry.name !== 'bindings.ts' && !full.includes(`${path.sep}i18n${path.sep}`)) uiFiles.push(full);
  }
}
collectUi(path.join(uiRoot, 'src'));

/**
 * The translation-key grammar, written once and used twice: bare inside
 * `KEY_LITERAL`'s quotes, and inlined (same source string) into
 * `TRANSLATE_CALL`, which anchors it to the argument of a translate call.
 * `ns.key` or `ns.group.key`, either quote style; template literals are absent
 * by design — `t(`status.${kind}`)` has no static key to check, and matching
 * its `status.` prefix would report a key that does not exist as a false
 * positive.
 */
const KEY_SHAPE_BODY = '[A-Za-z][A-Za-z0-9_]*(?:\\.[A-Za-z0-9_]+)+';
const KEY_LITERAL = new RegExp(`['"](${KEY_SHAPE_BODY})['"]`, 'g');

/** The text right before a literal when it is the value of a `code` property. */
const CODE_POSITION = /\bcode:\s*$/;

/**
 * A probe key: deliberately untranslatable, because the behaviour under test *is*
 * the missing translation. `cloneOps.test.ts` asserts that a summaryKey the
 * catalogue lacks falls back to the raw key instead of an optimistic sentence, and
 * `gitGuidance.test.ts` asserts that an engine key minted after the UI was written
 * still takes the generic error arm. Both need a key no locale defines, which put
 * the gate in a false bind: add fake copy to a shipped catalogue, or drop the
 * assertion. `__unknown__` states the intent instead of smuggling it past the
 * scanner, and it is honoured only under `__tests__` — a production source asking
 * for a key with no copy is the exact defect this gate exists to catch, so the
 * marker is reported there rather than skipped (see the misplaced-marker check).
 */
const UNKNOWN_MARKER = '__unknown__';

/** A UI source that is a unit test, by directory rather than by file suffix. */
const TEST_PATH = /(^|\/)__tests__\//;

/**
 * A literal that is the direct first argument of a translate call — the one
 * position in this codebase that PROVES the string is handed to i18next.
 *
 * The broad KEY_LITERAL pass below cannot demand full resolution from its
 * position alone: measured over ui/src (excluding the catalogues, same file set
 * as `collectUi`), 51 quoted dotted literals sit in namespaces the catalogue
 * does not define, and all 51 are non-copy by design — fixture versions
 * (`'v1.0'`, `'v2.9.0'`), hosts (`'github.com'`), fake file names
 * (`'a.bin'`, `'future.bin'`), storage keys (`'t.roundtrip'`), engine-key
 * stand-ins in tests (`'some.engine.key'`) and manifest field paths inside
 * validation messages (`'sources.cargoLock'` in `lib/thirdParty.ts`). Demanding
 * copy for THOSE from every position is the false-positive class this file's
 * history says gets a gate switched off. Inside a translate call the proof is
 * positional, so the unknown namespace stops being a reason for silence: a
 * misspelled namespace (`t('lfsx.planRun')`) or a key the namespace does not
 * carry (`t('diff.renameOnlyTitles')`) renders as the raw key in a shipped
 * product, and must fail the build.
 *
 * The callee list is the translation surface measured over the same tree —
 * every call site is one of the five callee spellings, bare `t` (~1970 sites,
 * from `useTranslation()` or injected as `deps.t`), `i18n.t` (18), `d.t` (17,
 * the menu deps in `lib/branchMenu`), `translate` (15, the wrapper in
 * `FailureDialog.tsx` and the injected `Translate` parameters in `lib/*`) and
 * `host.translate` (1, `lib/diffDetach.ts`). The counts move with the tree;
 * `--list-translate-callees` recomputes them and the callee set, so this
 * comment is a measurement with its instrument shipped, not a magic list.
 * The name half is a convention for UI authors, like the Rust `*_key` rule
 * above: a function that renders copy takes a `t`/`translate` parameter or is
 * named that way. Callers through other names are not refactored here; they
 * simply stay under the broad pass, which still checks them once the namespace
 * is known.
 *
 * The call-name list and the exclusion boundary, stated exactly:
 * - MATCHED (flagged when unresolvable): a string literal that is the whole
 *   first argument of the call — the literal is followed only by whitespace and
 *   `,`/`)`, so `t(cond ? 'a' : 'b')` is NOT a match even though `'a'` sits
 *   after `t(`. The scan runs over the whole source text, not line by line,
 *   because the literal may open on the line after `t(` (BatchScanDialog,
 *   DiffArea, SettingsDialog, PushDialog all do this with resolvable keys).
 * - NOT matched, because the tool cannot prove the string is copy: dynamic keys
 *   of any shape (`t(variable)`, `t(keys[kind])`, template literals — the regex
 *   anchors on an opening quote), a ternary or otherwise non-literal first
 *   argument — its arms are covered as bare literals by the broad pass whenever
 *   their namespace is known, which is where a typo'd key inside a known
 *   namespace is still caught (EolGuardDialog's
 *   `t(cond ? 'eol.warning.a' : 'eol.warning.b')` is that shape and is why the
 *   broad pass stays).
 * Like the broad pass (documented quirk, and why `KEY_LITERAL` scans whole
 * lines), this scan reads comments too: a comment quoting `t('old.key')` after
 * the key was renamed gets flagged, which is the correct demand — the shipped
 * text and the docs would otherwise disagree about what the UI says. Adding a
 * comment stripper would need one the script does not have (naive stripping
 * breaks on `//` inside URL strings); the call anchor keeps the rule honest
 * without one, and the self-test below pins the boundary in both directions.
 */
const TRANSLATE_CALL = new RegExp(
  String.raw`(?:^|[^\w$])((?:[\w$]+\.)*(?:t|translate))\s*\(\s*(['"])(${KEY_SHAPE_BODY})\2\s*[,)]`,
  'g',
);

/** One translate-call finding: where it is, what it asks for, and why it is wrong. */
function keyProblem(file, line, key, reason) {
  return { file, line, key, reason, text: `${file}:${line}  ${key} — ${reason}` };
}

/**
 * The call-position rules (this file's header names the boundary). Returns
 * problems naming file, line, key and reason; also counts call sites so the
 * callee census in TRANSLATE_CALL's comment stays recomputable — run the
 * script with `--list-translate-callees` to print the per-callee tally.
 */
function translateCallProblems(source, isTest, relPath) {
  const problems = [];
  const callees = new Map();
  for (const match of source.matchAll(TRANSLATE_CALL)) {
    callees.set(match[1], (callees.get(match[1]) ?? 0) + 1);
    const key = match[3];
    const ns = key.split('.')[0];
    // `lastIndexOf(quote)` is the closing quote — the tail after it is only
    // optional whitespace plus `,`/`)`; walking back over the key and the
    // opening quote lands on the literal itself. The literal cannot span lines
    // (KEY_SHAPE_BODY excludes newlines), so counting newlines before it gives
    // its 1-based line.
    const quoteAt = match[0].lastIndexOf(match[2]) - key.length - 1;
    const line = source.slice(0, match.index + quoteAt).split('\n').length;
    if (key.split('.').includes(UNKNOWN_MARKER)) {
      if (!isTest) problems.push(keyProblem(relPath, line, key, `a shipped source asks for a key carrying the ${UNKNOWN_MARKER} probe marker`));
      continue;
    }
    if (resolves(key)) continue;
    const reason = namespaces.has(ns)
      ? `namespace '${ns}' exists but does not define this key`
      : `namespace '${ns}' does not exist in the catalogue`;
    problems.push(keyProblem(relPath, line, key, reason));
  }
  translateCallCallees.set(relPath, callees);
  return problems;
}

const translateCallCallees = new Map();

/**
 * A dotted literal that is a file name rather than a translation key.
 *
 * The scanner cannot tell these apart by shape alone, and the collision is live, not
 * hypothetical: `updateReport.test.ts` asserts against the text of
 * `core/src/domain/update.rs` — reading the Rust source of the lane under test is how
 * these tests pin a documented constant — and once the 4.11 self-update lane minted
 * the `update` namespace, `'update.rs'` became a literal in a namespace the UI owns
 * with no copy under it. The gate demanded Chinese copy for a file name.
 *
 * The oracle is `lib/fileKind.ts`'s extension and exact-name tables rather than a
 * list invented here, for two reasons: the classifier is the project's existing,
 * reviewed answer to "is this string a file", it already covers the shapes that
 * appear in test fixtures (`*.rs`, `*.tsx`, `yarn.lock`, `CMakeLists.txt`,
 * `.gitignore`), and it grows with the product instead of needing this script to be
 * edited in step. Only the *base name* is classified: for a key, the base name is the
 * leaf (`commit.show` → `show`, which no extension table knows), so a key keeps being
 * demanded copy even when an intermediate segment spells a tool (`tools.config.path`
 * must not be excused by fileKind's `<tool>.config.<ext>` rule).
 *
 * The exclusion cannot silently swallow real copy, because `selfTest` asserts that no
 * catalogue leaf is classified as a file — mint a key named `thing.json` and the gate
 * fails on the invariant instead of quietly never checking that leaf again.
 */
const LOOKS_LIKE_FILE = (literal) => {
  const slash = literal.lastIndexOf('/');
  return fileKindOf(slash < 0 ? literal : literal.slice(slash + 1)) !== 'generic';
};

/** Translation keys this source asks for that no locale defines. */
function unresolvedKeys(source, isTest = false) {
  const found = [];
  for (const line of source.split(/\r?\n/)) {
    for (const match of line.matchAll(KEY_LITERAL)) {
      const key = match[1];
      // The value of `code` is an engine diagnostic code (E_PUSH_REJECTED, repo.too_many)
      // that is normally matched in code rather than translated, so it must not be demanded
      // to have copy. The exclusion is a scope limit, not a claim that a code is never
      // translated: `lib/repoOps.ts` resolves `apiError.messageKey || apiError.code`, and the
      // engine uses that on purpose — a mint site may pass a namespaced key *as* its code
      // (`ApiError::new("undo.unavailable", …)`, `"branch.protected"`, `"tools.launch"`) so
      // the error still reads as copy if the inner message key comes back empty. Those keys
      // carry copy because they are reachable through that fallback. An `E_*` code has no
      // copy by design: reaching translation with one is an error-path defect in the caller
      // that lost the message key, not a missing translation, and no scanner can tell the two
      // situations apart from the catalogue side.
      if (CODE_POSITION.test(line.slice(0, match.index))) continue;
      if (LOOKS_LIKE_FILE(key)) continue;
      if (key.split('.').includes(UNKNOWN_MARKER)) {
        // Outside a test this is not a probe, it is shipped code asking for copy
        // that will never exist: report the literal verbatim so the file and line
        // point at the mistake instead of at a key nobody can grep for.
        if (!isTest) found.push(key);
        continue;
      }
      if (!namespaces.has(key.split('.')[0])) continue; // unknown namespaces are proven copy only in TRANSLATE_CALL position
      if (resolves(key)) continue;
      found.push(key);
    }
  }
  return found;
}

/**
 * Self-test: the scanners are regexes over text, so they can be silently wrong in the
 * direction that matters - reporting nothing while keys are missing. These fixtures
 * pin both directions (flagged / not flagged) against the real catalogues, which is
 * the only way a broken predicate fails the build instead of the user.
 */
function selfTest() {
  const fixture = [
    "const shown = t('commit.show');",
    "const count = t('status.changes', { count });",
    "const engine = t('push.rejected');",
    "const dynamic = t(`status.${kind}`);",
    "throw { code: 'jobs.invalid', messageKey: 'commit.selfTestMissing' };",
  ].join('\n');
  const flagged = unresolvedKeys(fixture);
  const problems = [];
  if (!flagged.includes('commit.selfTestMissing')) problems.push('an undefined key was not flagged');
  if (flagged.includes('jobs.invalid')) problems.push('a code-position string was flagged as a key');
  // The probe marker must not be a back door: it silences the *missing copy* report
  // in a test while still being flagged in a production source, where an
  // untranslatable key is a shipped defect rather than the thing under test.
  const probeSource = "const probe = decide({ summaryKey: 'clone.__unknown__.brand_new' });";
  if (unresolvedKeys(probeSource, true).length > 0) problems.push('a probe marker was flagged inside a test');
  if (!unresolvedKeys(probeSource, false).includes('clone.__unknown__.brand_new')) {
    problems.push('a probe marker outside a test was not flagged');
  }
  if (!unresolvedKeys(fixture, true).includes('commit.selfTestMissing')) problems.push('an undefined key was not flagged inside a test');
  // The file-name exclusion, pinned in both directions: a Rust file name that happens
  // to sit in a live namespace must be skipped (that collision is what introduced the
  // rule), and a key in the same shape must still be flagged.
  const fileFixture = "const src = readCore('src', 'domain', 'update.rs');\nconst shown = t('update.selfTestMissing');";
  const fileFlagged = unresolvedKeys(fileFixture, true);
  if (fileFlagged.includes('update.rs')) problems.push('a Rust file name was flagged as a key');
  if (!fileFlagged.includes('update.selfTestMissing')) problems.push('the file-name rule swallowed a real key');
  // And the invariant that keeps the rule honest: no shipped leaf may look like a
  // file, or the exclusion above stops reporting that leaf's missing copy forever.
  const lookingLikeFiles = [...available].filter(LOOKS_LIKE_FILE);
  if (lookingLikeFiles.length > 0) {
    problems.push(`catalogue key(s) read as file names, which the scanner now skips: ${lookingLikeFiles.join(', ')}`);
  }
  for (const kept of ['commit.show', 'status.changes', 'push.rejected']) {
    if (flagged.includes(kept)) problems.push(`${kept} is defined but was flagged`);
  }

  // The call-position scanner, pinned in both directions: the two defects it
  // exists for (unknown namespace, key absent from a known namespace) must fire
  // even where the broad pass stays silent, and the shapes the boundary
  // document refuses — dynamic keys, template literals, ternary arguments,
  // non-copy literals outside any call, near-miss callee names — must not.
  const strictFixture = [
    "const a = t('lfsx.planRun');", // unknown namespace: the whole point
    "const b = t('commit.selfTestMissing');", // known namespace, missing key
    "const c = i18n.t('push.rejected');", // property chain, resolves
    "const d = d.t('commit.selfTestMissing');", // deps-injected callee
    "const e = translate('commit.selfTestMissing', t);", // project wrapper
    'const f = t(`status.${kind}`);', // template: no static key to check
    "const g = t(keys[kind] ?? 'rollback.summary', { count });", // expression argument
    'const h = t(side.key, side.options);', // variable argument
    "title={t(\n  cond ? 'commit.batchEmptyNone' : 'commit.selfTestTernaryMissing',\n)}", // ternary: broad pass covers
    "const i = checkString(sourcesRaw.cargoLock, 'sources.cargoLock');", // non-copy literal, unknown ns
    "const j = host.kt('commit.selfTestMissing');", // callee name near-miss
    "const k = t('commit.show' + suffix);", // concatenation: not a literal argument
  ].join('\n');
  const strictFlagged = translateCallProblems(strictFixture, false, 'fixture');
  translateCallCallees.delete('fixture'); // the census is of shipped files only
  const strictHit = strictFlagged.map((p) => p.key);
  for (const expected of ['lfsx.planRun', 'commit.selfTestMissing', 'commit.selfTestMissing']) {
    if (!strictHit.includes(expected)) problems.push(`the translate-call scanner missed ${expected}`);
  }
  if (strictHit.length !== 4) problems.push(`the translate-call scanner reported ${strictHit.length} key(s), expected 4 (commit.selfTestMissing from t/d.t/translate, plus lfsx.planRun; found: ${strictHit.join(', ')})`);
  for (const kept of ['status.', 'sources.cargoLock', 'push.rejected', 'rollback.summary', 'commit.batchEmptyNone', 'commit.selfTestTernaryMissing']) {
    if (strictHit.includes(kept)) problems.push(`the translate-call scanner flagged ${kept}, which the boundary document refuses`);
  }
  if (!strictFlagged.some((p) => p.key === 'lfsx.planRun' && p.reason.includes("namespace 'lfsx' does not exist"))) {
    problems.push('the unknown-namespace report does not name the namespace and its reason');
  }
  if (!strictFlagged.some((p) => p.key === 'commit.selfTestMissing' && p.reason.includes("namespace 'commit' exists but does not define"))) {
    problems.push('the missing-key-in-known-namespace report does not name the namespace and its reason');
  }
  if (!strictFlagged.some((p) => p.file === 'fixture' && Number.isInteger(p.line))) {
    problems.push('a translate-call finding does not name file and line');
  }
  // The probe marker under the call scanner: silenced in a test, reported in
  // shipped code, exactly like the broad pass.
  const strictProbe = "const probe = t('clone.__unknown__.brand_new');";
  if (translateCallProblems(strictProbe, true, 'fixture').length > 0) problems.push('a probe marker in a t() call was flagged inside a test');
  translateCallCallees.delete('fixture');
  if (!translateCallProblems(strictProbe, false, 'fixture').some((p) => p.key === 'clone.__unknown__.brand_new')) {
    problems.push('a probe marker in a t() call was not flagged in shipped code');
  }
  translateCallCallees.delete('fixture');
  // The line number must survive the whole-text scan: line 3 here, not line 1.
  const strictLine = translateCallProblems("const a = 1;\nconst b = 2;\nconst bad = t('lfsx.planRun');", false, 'fixture');
  translateCallCallees.delete('fixture');
  if (!strictLine.some((p) => p.file === 'fixture' && p.line === 3)) {
    problems.push(`a translate-call finding on line 3 was reported as ${JSON.stringify(strictLine)}`);
  }

  // The shadow scanner, same discipline: its whole value is catching the overlap the
  // per-catalogue parity check structurally cannot see, so a fixture pins that it
  // fires on a duplicated leaf (identical strings included — the loser is deleted
  // either way) and stays silent on siblings, parents and screen-only keys.
  const shadowed = shadowedKeys(
    { alpha: { shared: 'screen says this', own: 'screen only' }, solo: 'screen only' },
    { alpha: { shared: 'screen says this', engine: 'engine only' }, other: 'engine only' },
  );
  if (!shadowed.includes('alpha.shared')) problems.push('a shadowed engine key was not flagged');
  for (const kept of ['alpha.own', 'alpha.engine', 'solo', 'other']) {
    if (shadowed.includes(kept)) problems.push(`${kept} is not a shadow but was flagged`);
  }

  // The engine side, same discipline: a form the scanner fails to read is a raw key on
  // screen, so every shape listed in ENGINE_KEY_PATTERNS is pinned here, together with
  // the near-misses that must *not* be read as keys (they are the reason the patterns
  // are keyed on shape rather than on key text).
  //
  // The fixture keys are snake_case because that is the grammar the patterns accept and
  // the convention every engine key follows (`grep -o '"[a-z_.]*"' core/src`); a
  // camelCase fixture would assert that the scanner misses it.
  const rust = [
    'let e = ApiError::new("E_X", "commit.self_test_rust_named");',
    'let e = Self::new("router.x", "commit.self_test_rust_self");',
    'let e = mapped(error, "E_INDEX_LOCK", "error.self_test_rust_pair");',
    // The same pair with the code as an identifier (the `E_*` constants), and a bare
    // job title key — the two shapes the engine mints that no other pattern reads.
    'let e = GitError::new(E_SELF_TEST_CODE, "commit.self_test_rust_ident_code");',
    'let t = run_job(id, "fsck", "job.self_test_rust_title", true, run);',
    'outcome.into_result("E_REBASE_FAILED", "rebase.self_test_rust_pair")',
    'fn check(path: &str) -> Result<(), &\'static str> { Err("commit.self_test_rust_err") }',
    'let issue = SettingsIssue { field: "x", message_key: "settings.self_test_rust_field" };',
    // The same field when the struct declares it optional: the literal is inside `Some(...)`,
    // which the field pattern above stops at, and the job-title pattern is namespace-scoped so
    // neither reads it. This is the shape the Git-probe verdict uses.
    'let probe = GitProbeDto { error_key: Some("error.self_test_rust_optional_field".to_string()), version: None };',
    'let title = Step { step_key: "job.self_test_rust_suffix_field".into() };',
    '#[error("commit.self_test_rust_display")]',
    'fn key(&self) -> &str { match self { Self::X => "commit.self_test_rust_arm" } }',
    'fn copy(&self) -> Option<&\'static str> { match self { Self::X => Some("watcher.self_test_rust_some_arm") } }',
    // A key function reporting through `if`/`else` instead of a match: the arms above are
    // shape-anchored on `=>` and read nothing here. This is the shape `summary_key` uses.
    'fn summary_key(&self) -> &\'static str { if self.done { "clone.self_test_rust_if_true" } else { "clone.self_test_rust_if_false" } }',
    // Near-misses for that pass: the return type alone describes a lot of helpers that
    // hand back file names and thread names, and the name alone describes lookups that
    // return a borrowed plain `&str`. Neither half may be read on its own.
    'fn label(&self) -> &\'static str { "clone.self_test_rust_wrong_name" }',
    'fn message_key(&self) -> &str { "clone.self_test_rust_not_static" }',
    // Near-misses: fixture paths, config keys and a code-shaped first element that is
    // not a diagnostic code.
    'fixture.write("a.txt", "x");',
    'let _ = ("core.autocrlf", "input");',
    'let _ = ("repo.too_many", "another.code");',
    'let _ = config.get_str("user.name");',
    'let _ = format!("{}", path);',
    // The `job.` pattern is a namespace exception, so the near-miss that matters is the
    // neighbouring plural namespace and any other dotted literal: neither may be read.
    'let _ = "jobs.self_test_rust_namespace";',
    'let _ = "status.self_test_rust_bare";',
    // `Some(...)` on the *left* of a match arm is a pattern, not a returned key; the
    // workspace uses this shape for config-key dispatch (domain/identity.rs).
    'match key { Some("user.self_test_rust_pattern") => &mut name, _ => None }',
    // An optional detail attached to a result, not a message key.
    'let _ = assert_eq!(branch.as_deref(), Some("v1.0"));',
  ].join('\n');
  const caught = engineKeys(rust).emitted;
  for (const expected of [
    'commit.self_test_rust_named',
    'commit.self_test_rust_self',
    'error.self_test_rust_pair',
    'rebase.self_test_rust_pair',
    'commit.self_test_rust_ident_code',
    'job.self_test_rust_title',
    'commit.self_test_rust_err',
    'settings.self_test_rust_field',
    'error.self_test_rust_optional_field',
    'job.self_test_rust_suffix_field',
    'commit.self_test_rust_display',
    'commit.self_test_rust_arm',
    'watcher.self_test_rust_some_arm',
    'clone.self_test_rust_if_true',
    'clone.self_test_rust_if_false',
  ]) {
    if (!caught.has(expected)) problems.push(`engine scanner missed ${expected}`);
  }
  for (const ignored of [
    'a.txt',
    'core.autocrlf',
    'repo.too_many',
    'another.code',
    'user.name',
    'user.self_test_rust_pattern',
    'v1.0',
    'clone.self_test_rust_wrong_name',
    'clone.self_test_rust_not_static',
  ]) {
    if (caught.has(ignored)) problems.push(`engine scanner flagged ${ignored}, which is not a message key`);
  }

  // Test gating, pinned in both directions, because the exemption is a subtraction and a
  // subtraction is exactly the direction this file's self-tests exist to catch. The
  // shipped tree reaches this through `executors.rs`, where a test asserts that a lane
  // keeps an engine error's own code and message key — the round-trip probe invents the
  // key `x.one`, so no release binary can emit it and demanding Chinese copy for it would
  // be demanding copy for a string that never ships.
  const gated = [
    '#[cfg(test)]',
    'mod tests {',
    '    fn probe() { let e = ApiError::new("E_X", "commit.self_test_gated"); }',
    '}',
    'let live = ApiError::new("E_X", "commit.self_test_live");',
  ].join('\n');
  const gatedScan = engineKeys(gated);
  if (gatedScan.emitted.has('commit.self_test_gated')) problems.push('a key minted only inside #[cfg(test)] was demanded');
  if (!gatedScan.testOnly.has('commit.self_test_gated')) problems.push('the test-gated key was not reported for the audit list');
  if (!gatedScan.emitted.has('commit.self_test_live')) problems.push('a shipped key after a test module was not demanded');

  // The two shapes the exemption must *not* misread, both of them live in this tree:
  // an attribute plus doc comment stacked above one gated item (so a gate does not bind
  // the previous item either), and the marker appearing inside a string literal, where it
  // has no scope at all. Get either wrong and the span runs past the tests into the
  // shipped code below, which silently stops demanding copy for real keys.
  const stacked = [
    'fn live() -> ApiError { ApiError::new("E_A", "commit.self_test_before") }',
    '#[cfg(test)]',
    '/// Doc comment mentioning #[cfg(test)] inline, which is prose, not a gate.',
    '#[allow(dead_code)]',
    '#[derive(Debug)]',
    'struct Fixture { key: String }',
    '#[cfg(test)]',
    'fn helper() { let _ = Fixture { key: "commit.self_test_helper".into() }; }',
    'fn after() -> ApiError { ApiError::new("E_B", "commit.self_test_after") }',
  ].join('\n');
  const stackedScan = engineKeys(stacked);
  for (const expected of ['commit.self_test_before', 'commit.self_test_after']) {
    if (!stackedScan.emitted.has(expected)) problems.push(`${expected} sits outside the gated item but was exempted`);
  }
  if (stackedScan.testOnly.size !== 1 || !stackedScan.testOnly.has('commit.self_test_helper')) {
    problems.push(`the stacked fixture scan exempted ${[...stackedScan.testOnly.keys()].join(', ') || 'nothing'}, expected only commit.self_test_helper`);
  }
  // An unterminated gated block exempts nothing rather than swallowing the rest of the
  // file: the failure mode of a scanner that reads too much is a raw key on screen.
  const broken = ['#[cfg(test)', 'fn oops() { let _ = ApiError::new("E_C", "commit.self_test_unterminated"); }'].join('\n');
  if (engineKeys(broken).testOnly.size > 0) problems.push('an unterminated gate exempted a key');

  if (problems.length > 0) {
    console.error(`i18n scanner self-test failed:\n  ${problems.join('\n  ')}`);
    process.exit(1);
  }
}
selfTest();

const broadFindings = new Map();
const strictProblems = [];
for (const file of uiFiles) {
  const relative = path.relative(uiRoot, file).split(path.sep).join('/');
  const source = fs.readFileSync(file, 'utf8');
  const isTest = TEST_PATH.test(relative);
  strictProblems.push(...translateCallProblems(source, isTest, relative));
  // Dedupe the broad pass per file as before; the call-position pass reports
  // every finding with its own line and must not be folded into the key map.
  const keys = new Set(unresolvedKeys(source, isTest));
  if (keys.size > 0) broadFindings.set(relative, keys);
}

// A literal reported by the strict pass and again by the broad pass on the same
// file (same key) would print twice with different reasons; keep the strict
// line — it names the exact position and the precise failure mode.
const strictKeys = new Map();
for (const p of strictProblems) {
  if (!strictKeys.has(p.file)) strictKeys.set(p.file, new Set());
  strictKeys.get(p.file).add(p.key);
}

if (strictProblems.length > 0) {
  failed = true;
  console.error(
    `UI translate calls reference ${strictProblems.length} key(s) no locale can render (i18next would print the raw key on screen):\n  ${strictProblems
      .map((p) => p.text)
      .sort()
      .join('\n  ')}`,
  );
}

const unresolved = new Map();
for (const [file, keys] of broadFindings) {
  const covered = strictKeys.get(file);
  for (const key of keys) {
    if (covered?.has(key)) continue;
    if (!unresolved.has(key)) unresolved.set(key, []);
    unresolved.get(key).push(file);
  }
}

if (unresolved.size > 0) {
  failed = true;
  const detail = [...unresolved.entries()]
    .sort()
    .map(([key, where]) => `  ${key} (${where.slice(0, 3).join(', ')})`)
    .join('\n');
  console.error(`UI references ${unresolved.size} translation key(s) that no locale defines:\n${detail}`);
}

/**
 * The exemption ledger (`--list-test-gated`): every key the engine scanner found only
 * behind `#[cfg(test)]`, with its first mint site. The exemption is a subtraction from
 * what the gate demands, so it stays inspectable rather than a silent difference between
 * what the tree mints and what the build checks; if a user-facing key ever appears here,
 * the fix is the catalogue, not this list.
 */
if (process.argv.includes('--list-test-gated')) {
  console.log(`test-gated engine keys (no copy demanded, none can ship): ${testGatedKeys.size}`);
  for (const [key, where] of [...testGatedKeys.entries()].sort()) console.log(`  ${key} — ${where}`);
}

/**
 * Unused copy is reported on demand (`--list-unused`) rather than enforced: keys
 * reached through computed lookups are invisible to the scan, so failing on them
 * would mean deleting live strings. It stays an audit tool, not a gate.
 */
if (process.argv.includes('--list-unused')) {
  const referenced = new Set();
  for (const file of uiFiles) {
    for (const match of fs.readFileSync(file, 'utf8').matchAll(KEY_LITERAL)) referenced.add(match[1]);
  }
  const unused = [...available].filter((key) => !referenced.has(key) && !referenced.has(key.replace(/_(one|other)$/, ''))).sort();
  console.log(`unused copy candidates: ${unused.length}`);
  for (const key of unused) console.log(`  ${key}`);
}

/**
 * Recomputes the callee census quoted in TRANSLATE_CALL's derivation comment —
 * the census is a measurement, so it ships with the instrument that measures
 * it; run this after renaming a translate wrapper to update the comment.
 */
if (process.argv.includes('--list-translate-callees')) {
  const tally = new Map();
  for (const callees of translateCallCallees.values()) {
    for (const [callee, count] of callees) tally.set(callee, (tally.get(callee) ?? 0) + count);
  }
  const total = [...tally.values()].reduce((a, b) => a + b, 0);
  console.log(`translate call sites: ${total}`);
  for (const [callee, count] of [...tally].sort((a, b) => b[1] - a[1])) console.log(`  ${callee}: ${count}`);
}

if (failed) {
  process.exit(1);
}
console.log(
  `i18n: ${keys.size} engine message keys, ${uiFiles.length} UI files and all ${locales.length} locales are complete.`,
);