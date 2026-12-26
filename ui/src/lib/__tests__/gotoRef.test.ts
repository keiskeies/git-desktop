/**
 * §5.4 Go to Hash / Branch / Tag — pure resolver contract + source wiring.
 *
 * The resolver has no DOM/git dependency by design, so every accepted and
 * refused spelling is exercised directly. The wiring assertions pin the three
 * lanes the requirement names: a loaded hit calls selectCommit + scrolls the
 * virtualizer; a missing branch/tag focuses the ref and clears text; a hash
 * not among loaded rows goes through the store's `filter.hash` lane (filterOf
 * is untouched at its 4–64 hex heuristic).
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { GOTO_ERROR_KEYS, GOTO_HASH_MAX, GOTO_HASH_MIN, loadedCommitOf, resolveGoto } from '../gotoRef';
import type { BranchTreeDto } from '../../api/types';
import { log_en, log_zh, log_zhTW, log_jaJP, log_koKR, log_deDE, log_frFR, log_esES, log_ruRU } from '../../i18n/locales/log';
import { palette_en, palette_zh, palette_zhTW, palette_jaJP, palette_koKR, palette_deDE, palette_frFR, palette_esES, palette_ruRU } from '../../i18n/locales/palette';

const OID_A = 'a1b2c3d4e5f60718293a4b5c6d7e8f9012345678';
const OID_B = 'b2c3d4e5f60718293a4b5c6d7e8f901234567890';
const commits = [{ id: OID_A }, { id: OID_B }];

const tree: BranchTreeDto = {
  head: 'refs/heads/main',
  local: [
    { name: 'main', id: OID_A, isHead: true },
    { name: 'feature/x', id: OID_B, isHead: false },
  ],
  remotes: [{ remote: 'origin', branches: [{ name: 'main', id: OID_B, isHead: false }] }],
  tags: [{ name: 'v1.0', id: OID_B }],
};

test('full 40-hex loaded id is a commit hit, exact and case-insensitive', () => {
  assert.deepEqual(resolveGoto(OID_A, commits, tree), { kind: 'commit', id: OID_A });
  assert.deepEqual(resolveGoto(OID_A.toUpperCase(), commits, tree), { kind: 'commit', id: OID_A });
  assert.equal(GOTO_HASH_MIN, 4);
  assert.equal(GOTO_HASH_MAX, 40);
});

test('7-character abbreviated hex resolves to the loaded row, and ambiguity is never guessed', () => {
  assert.deepEqual(resolveGoto(OID_A.slice(0, 7), commits, tree), { kind: 'commit', id: OID_A });
  assert.deepEqual(resolveGoto('A1B2C3D', commits, tree), { kind: 'commit', id: OID_A });
  const twins = [{ id: 'abc1234aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' }, { id: 'abc1234bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb' }];
  assert.deepEqual(resolveGoto('abc1234', twins, tree), { kind: 'error', error: 'ambiguous' });
});

test('valid hex not among loaded rows stays a hash target (lowercased), never notFound', () => {
  assert.deepEqual(resolveGoto('deadbeef', commits, tree), { kind: 'hash', hash: 'deadbeef' });
  assert.deepEqual(resolveGoto('DEAD', commits, tree), { kind: 'hash', hash: 'dead' });
  assert.deepEqual(resolveGoto('0'.repeat(40), commits, tree), { kind: 'hash', hash: '0'.repeat(40) });
});

test('hex shorter than 4 and longer than 40 are refused with distinct classifications', () => {
  assert.deepEqual(resolveGoto('abc', commits, tree), { kind: 'error', error: 'hashLength' });
  assert.deepEqual(resolveGoto('a'.repeat(41), commits, tree), { kind: 'error', error: 'hashLength' });
});

test('branch spellings: short name, refs/heads, origin/x, refs/tags and tag name', () => {
  assert.deepEqual(resolveGoto('main', commits, tree), { kind: 'ref', refKind: 'local', refKey: 'local:main', oid: OID_A, name: 'main' });
  assert.deepEqual(resolveGoto('feature/x', commits, tree), { kind: 'ref', refKind: 'local', refKey: 'local:feature/x', oid: OID_B, name: 'feature/x' });
  assert.equal(resolveGoto('refs/heads/main', commits, tree).kind, 'ref');
  assert.equal((resolveGoto('refs/heads/main', commits, tree) as { refKey: string }).refKey, 'local:main');
  assert.deepEqual(resolveGoto('origin/main', commits, tree), { kind: 'ref', refKind: 'remote', refKey: 'remote:origin/main', oid: OID_B, name: 'origin/main' });
  assert.equal((resolveGoto('refs/remotes/origin/main', commits, tree) as { refKey: string }).refKey, 'remote:origin/main');
  assert.deepEqual(resolveGoto('v1.0', commits, tree), { kind: 'ref', refKind: 'tag', refKey: 'tag:v1.0', oid: OID_B, name: 'v1.0' });
  assert.equal((resolveGoto('refs/tags/v1.0', commits, tree) as { refKey: string }).refKey, 'tag:v1.0');
});

test('local beats remote, remote beats tag; an unknown plain name is notFound, never a text search', () => {
  const localWins: BranchTreeDto = {
    local: [{ name: 'shared', id: OID_A, isHead: false }],
    remotes: [{ remote: 'shared', branches: [{ name: 'x', id: OID_B, isHead: false }] }],
    tags: [{ name: 'shared', id: OID_B }],
  };
  assert.equal((resolveGoto('shared', commits, localWins) as { refKind: string }).refKind, 'local');
  assert.equal((resolveGoto('origin/main', commits, { ...tree, tags: [{ name: 'origin/main', id: OID_A }] }) as { refKind: string }).refKind, 'remote');
  assert.deepEqual(resolveGoto('no-such-branch', commits, tree), { kind: 'error', error: 'notFound' });
  assert.deepEqual(resolveGoto('main', commits, null), { kind: 'error', error: 'notFound' });
});

test('revision expressions and command-looking inputs are refused, never forwarded', () => {
  for (const bad of ['A..B', 'main..origin/main', 'main@{1}', 'HEAD~1', 'main^', 'main:file.txt', 'main?', 'main*', 'main\\x']) {
    assert.deepEqual(resolveGoto(bad, commits, tree), { kind: 'error', error: 'expression' }, bad);
  }
  for (const bad of ['-x', '--help', '-']) {
    assert.deepEqual(resolveGoto(bad, commits, tree), { kind: 'error', error: 'option' }, bad);
  }
});

test('empty and whitespace inputs have their own classifications', () => {
  assert.deepEqual(resolveGoto('', commits, tree), { kind: 'error', error: 'empty' });
  for (const bad of [' main', 'main ', 'ma in', 'main\n', 'main\t']) {
    assert.deepEqual(resolveGoto(bad, commits, tree), { kind: 'error', error: 'whitespace' }, JSON.stringify(bad));
  }
});

test('loadedCommitOf maps a ref tip (full oid) to the loaded row, errors to null', () => {
  assert.equal(loadedCommitOf({ kind: 'commit', id: OID_A }, commits), OID_A);
  assert.equal(loadedCommitOf(resolveGoto('main', commits, tree), commits), OID_A);
  assert.equal(loadedCommitOf(resolveGoto('v1.0', commits, tree), commits), OID_B);
  assert.equal(loadedCommitOf(resolveGoto('deadbeef', commits, tree), commits), null);
  assert.equal(loadedCommitOf(resolveGoto('nope', commits, tree), commits), null);
});

test('every error classification has a non-empty key in all nine log locales', () => {
  const locales = [log_en, log_zh, log_zhTW, log_jaJP, log_koKR, log_deDE, log_frFR, log_esES, log_ruRU] as Record<string, string>[];
  for (const key of Object.values(GOTO_ERROR_KEYS)) {
    const leaf = key.replace(/^log\./, '');
    for (const [index, locale] of locales.entries()) {
      assert.ok((locale[leaf] ?? '').trim().length > 0, `${key} missing in locale #${index}`);
    }
  }
  for (const key of ['gotoRef', 'gotoRefField', 'gotoRefPlaceholder', 'gotoRefHint', 'gotoRefOk', 'gotoRefHashFiltered', 'gotoRefScoped']) {
    for (const [index, locale] of locales.entries()) {
      assert.ok((locale[key] ?? '').trim().length > 0, `${key} missing in locale #${index}`);
    }
  }
  const palettes = [palette_en, palette_zh, palette_zhTW, palette_jaJP, palette_koKR, palette_deDE, palette_frFR, palette_esES, palette_ruRU] as Record<string, string>[];
  for (const [index, palette] of palettes.entries()) {
    assert.ok((palette.gotoRef ?? '').trim().length > 0, `palette.gotoRef missing in locale #${index}`);
  }
});

const root = path.resolve(import.meta.dirname, '../../..');
const readSrc = (relative: string) => fs.readFileSync(path.resolve(root, 'src', relative), 'utf8');

test('CommitListPane wiring: loaded hit selects + scrolls; hash lane uses filter.hash; ref lane clears text', () => {
  const pane = readSrc('components/log/CommitListPane.tsx');
  assert.match(pane, /ag:goto-ref/);
  assert.match(pane, /<GotoRefDialog/);
  assert.match(pane, /setSelectedIds\(\[loadedId\]\)/);
  assert.match(pane, /setActiveRow\(index\)/);
  assert.match(pane, /virtualizer\.scrollToIndex\(index/);
  assert.match(pane, /selectCommit\(repoId, loadedId\)/);
  assert.match(pane, /setFilterText\(target\.hash\)/);
  assert.match(pane, /focusRef\(target\.refKey\)/);
  // The existing hex/text heuristic must not have changed.
  assert.ok(pane.includes('if (!regex && /^[0-9a-f]{4,64}$/i.test(trimmed)) filter.hash = trimmed;'));
  assert.ok(pane.includes("else filter.text = trimmed;"));
});

test('registry, palette executor and dialog source agree on the goto-ref command', () => {
  const registry = readSrc('lib/commandRegistry.ts');
  assert.match(registry, /id: 'goto-ref', group: 'git', labelKey: 'palette\.gotoRef'/);
  assert.match(registry, /\| 'goto-ref'/);
  const palette = readSrc('components/shell/CommandPalette.tsx');
  assert.match(palette, /'goto-ref': \(\) => \{/);
  assert.match(palette, /dispatch\('ag:goto-ref'\)/);
  const dialog = readSrc('components/log/GotoRefDialog.tsx');
  assert.match(dialog, /resolveGoto\(value, commits, tree\)/);
  assert.match(dialog, /onTarget\(target\)/);
  assert.match(dialog, /message\.warning\(/);
});
