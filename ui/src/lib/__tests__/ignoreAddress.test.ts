/**
 * Contract tests for ignoreAddress.ts (DESIGN.md 2.11.1 「编辑入口」, gap ④;
 * 2.12.8 测试 discipline: the routing table is asserted, not sampled).
 *
 * What each assertion falsifies:
 * - the address-form tests fail if a call site stops producing one of the three
 *   spellings the engine parses (`domain/ignore.rs::parse_ignore_address`) — the
 *   dialog would open on a refusal sentence instead of a file;
 * - the null tests fail if the helper starts *guessing*: a route that answers
 *   `.gitignore` for "some other file" would offer to write a versioned file the
 *   user never pointed at, which is the failure mode this module exists to
 *   prevent, and the exact reason no `defaultIgnoreAddress()` exists;
 * - the global-excludes test fails if an absolute provenance ever routes
 *   somewhere: `IgnoreRule.file` is absolute exactly when the rule comes from
 *   `core.excludesFile`, and that file must never be edited by this app;
 * - the scope test fails if a nested `.gitignore` is folded onto the root one —
 *   git resolves each file relative to its own directory, so the two are
 *   different files with different effects;
 * - the two-entry-points-agree test fails if the menu arms drift into two
 *   grammars (one arm answering where the other refuses is invisible in review
 *   because each file looks self-consistent).
 *
 * No `harness.mjs` import on purpose: like commandRegistry, this module is pure
 * and must import in plain node with no window shim.
 */
import test from 'node:test';
import assert from 'node:assert/strict';

import { EXCLUDE_ADDRESS, ROOT_GITIGNORE_ADDRESS, ruleAddress, worktreeAddress } from '../ignoreAddress';

/** The engine's three address forms, spelled the way `display_path` prints them. */
test('the three address forms round-trip through both entry points', () => {
  for (const address of [ROOT_GITIGNORE_ADDRESS, 'sub/.gitignore', EXCLUDE_ADDRESS]) {
    assert.equal(ruleAddress(address), address);
    assert.equal(worktreeAddress(address), address);
  }
  // Pinned as literals as well as through the constants: the constants are what
  // the palette commands send, and a renamed constant would otherwise keep every
  // assertion above passing while the wire form changed.
  assert.equal(ROOT_GITIGNORE_ADDRESS, '.gitignore');
  assert.equal(EXCLUDE_ADDRESS, '.git/info/exclude');
});

test('provenance that is not an ignore file answers null instead of guessing', () => {
  for (const file of [
    null,
    undefined,
    '',
    '   ',
    'README.md',
    '.gitattributes',
    'docs/notes.md',
    '.gitignore.bak',
    // A file *named* gitignore without the leading dot is not the file git reads.
    'gitignore',
    'my.gitignore',
    // `.exclude` and `.git/info/exclude` are different things; only the second is
    // an address.
    'exclude',
    '.git/exclude',
  ]) {
    assert.equal(ruleAddress(file), null, `ruleAddress(${JSON.stringify(file)})`);
    assert.equal(worktreeAddress(file), null, `worktreeAddress(${JSON.stringify(file)})`);
  }
});

test('the global excludes file is unaddressable, in both absolute spellings', () => {
  // `IgnoreRule.file` is absolute for a rule from `core.excludesFile`
  // (domain/ignored.rs). Each of these ends in a recognizable file name, so a
  // weaker check (suffix-only, or drive-prefix-only) would route it and offer to
  // edit the user's profile.
  for (const absolute of [
    '/home/user/.config/git/ignore',
    '/home/user/.gitignore',
    'C:/Users/me/.gitignore',
    'C:\\Users\\me\\AppData\\Roaming\\git\\ignore',
    '\\\\server\\share\\.gitignore',
    // The engine refuses any component carrying a colon, not just a drive prefix
    // (domain/ignore.rs), and the helper has to agree or a path like this becomes
    // a "valid" repository directory on one side of the boundary only.
    'sub/C:/x/.gitignore',
  ]) {
    assert.equal(ruleAddress(absolute), null, `ruleAddress(${absolute})`);
    assert.equal(worktreeAddress(absolute), null, `worktreeAddress(${absolute})`);
  }
});

test('a scoped .gitignore keeps its directory', () => {
  assert.equal(ruleAddress('sub/.gitignore'), 'sub/.gitignore');
  assert.equal(ruleAddress('a/b/c/.gitignore'), 'a/b/c/.gitignore');
  assert.equal(worktreeAddress('packages/app/.gitignore'), 'packages/app/.gitignore');
  // Case-sensitive, like the file names git matches: `.GitIgnore` is a different
  // file on every case-sensitive filesystem this client ships on.
  assert.equal(ruleAddress('sub/.GitIgnore'), null);
});

test('separator spelling normalizes, so a platform path still routes', () => {
  assert.equal(ruleAddress('sub\\.gitignore'), 'sub/.gitignore');
  assert.equal(worktreeAddress('.git\\info\\exclude'), EXCLUDE_ADDRESS);
  assert.equal(ruleAddress('  sub/.gitignore  '), 'sub/.gitignore');
});

test('both entry points agree on every routed shape', () => {
  // One routing table behind two names: the ignored-row arm and the file-row arm
  // of the commit menu must not disagree about what counts as an ignore file.
  const shapes = [
    '.gitignore',
    'sub/.gitignore',
    '.git/info/exclude',
    'README.md',
    'C:/x/.gitignore',
    '/etc/.gitignore',
    '',
    null,
    undefined,
  ];
  for (const shape of shapes) {
    assert.equal(ruleAddress(shape), worktreeAddress(shape), `both routes answer alike for ${JSON.stringify(shape)}`);
  }
});
