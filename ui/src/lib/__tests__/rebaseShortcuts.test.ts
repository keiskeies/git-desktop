import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import type { CommitDto, RebaseEntryDto } from '../../api/types';
import {
  buildFixup,
  buildSquashCommits,
  buildSquashInto,
  isContiguousChain,
  shortcutBlockReason,
  squashIntoCandidates,
  validateShortcutEntries,
  type ShortcutState,
} from '../rebaseShortcuts';

function commit(id: string, parent: string | null, summary = `commit ${id}`): CommitDto {
  return {
    id,
    parents: parent ? [parent] : [],
    refs: [],
    summary,
    authorName: 'A',
    authorEmail: 'a@example.com',
    authorTime: 0,
    committerName: 'A',
    committerEmail: 'a@example.com',
    committerTime: 0,
    time: 0,
    onCurrent: false,
  };
}

/** newest -> oldest, the order the Log hands us */
const linear = [commit('d', 'c'), commit('c', 'b'), commit('b', 'a'), commit('a', 'root'), commit('root', null)];
const selectedOldestFirst = [linear[3], linear[2], linear[1]]; // a, b, c

test('Squash Commits builds pick + squash oldest first with upstream = oldest parent', () => {
  const result = buildSquashCommits(linear, selectedOldestFirst);
  assert.equal(result.ok, true);
  if (!result.ok) return;
  assert.equal(result.upstream, 'root');
  assert.deepEqual(result.entries.map((e: RebaseEntryDto) => [e.id, e.action]), [
    ['a', 'pick'],
    ['b', 'squash'],
    ['c', 'squash'],
  ]);
  assert.equal(validateShortcutEntries(result.entries), null);
});

test('Squash Commits with two selected rows', () => {
  const result = buildSquashCommits(linear, [linear[1], linear[0]]);
  assert.equal(result.ok, true);
  if (!result.ok) return;
  assert.equal(result.upstream, 'b');
  assert.deepEqual(result.entries.map((e) => e.action), ['pick', 'squash']);
});

test('Squash Commits rejects fewer than two rows', () => {
  assert.deepEqual(buildSquashCommits(linear, [linear[0]]), { ok: false, errorKey: 'rebase.hintSelectTwo' });
  assert.deepEqual(buildSquashCommits(linear, []), { ok: false, errorKey: 'rebase.hintSelectTwo' });
});

test('Squash Commits rejects a gap in the first-parent chain', () => {
  // a and c, skipping b
  assert.deepEqual(buildSquashCommits(linear, [linear[3], linear[1]]), { ok: false, errorKey: 'rebase.hintContiguous' });
  // wrong order (newest->oldest) is not a chain either
  assert.deepEqual(buildSquashCommits(linear, [...selectedOldestFirst].reverse()), { ok: false, errorKey: 'rebase.hintContiguous' });
});

test('Squash Commits rejects the root commit as the oldest selected row', () => {
  assert.deepEqual(buildSquashCommits(linear, [linear[4], linear[3]]), { ok: false, errorKey: 'rebase.rootCommit' });
});

test('isContiguousChain requires adjacency', () => {
  assert.equal(isContiguousChain([linear[2], linear[1]]), true);
  assert.equal(isContiguousChain([linear[2], linear[0]]), false);
  assert.equal(isContiguousChain([]), false);
});

test('Fixup picks the parent then fixups the selected commit, upstream = grandparent', () => {
  const result = buildFixup(linear, linear[1]); // c
  assert.equal(result.ok, true);
  if (!result.ok) return;
  assert.equal(result.upstream, 'a');
  assert.deepEqual(result.entries.map((e) => [e.id, e.action]), [
    ['b', 'pick'],
    ['c', 'fixup'],
  ]);
});

test('Fixup rejects a root commit and a root parent', () => {
  assert.deepEqual(buildFixup(linear, linear[4]), { ok: false, errorKey: 'rebase.rootCommit' });
  // a's parent is the root commit: the pick boundary would be the root, with no upstream before it
  assert.deepEqual(buildFixup(linear, linear[3]), { ok: false, errorKey: 'rebase.rootCommit' });
  // ... but folding b into a is fine: the upstream is the root commit itself
  assert.equal(buildFixup(linear, linear[2]).ok, true);
});

test('Fixup rejects a parent that is not loaded', () => {
  const orphan = commit('x', 'missing');
  assert.deepEqual(buildFixup([orphan], orphan), { ok: false, errorKey: 'rebase.hintParentMissing' });
});

test('Squash Into candidates are loaded first-parent ancestors, oldest first', () => {
  // source c (linear[1]) -> ancestors b, a, root
  assert.deepEqual(squashIntoCandidates(linear, 'c').map((c) => c.id), ['root', 'a', 'b']);
  assert.deepEqual(squashIntoCandidates(linear, 'root'), []);
});

test('Squash Into picks intermediate commits and squashes the source into the target', () => {
  const result = buildSquashInto(linear, 'd', 'b');
  assert.equal(result.ok, true);
  if (!result.ok) return;
  assert.equal(result.upstream, 'a');
  assert.deepEqual(result.entries.map((e) => [e.id, e.action]), [
    ['b', 'pick'],
    ['c', 'pick'],
    ['d', 'squash'],
  ]);
});

test('Squash Into with adjacent rows', () => {
  const result = buildSquashInto(linear, 'c', 'b');
  assert.equal(result.ok, true);
  if (!result.ok) return;
  assert.equal(result.upstream, 'a');
  assert.deepEqual(result.entries.map((e) => e.action), ['pick', 'squash']);
});

test('Squash Into rejects a non-ancestor target and the root target', () => {
  assert.deepEqual(buildSquashInto(linear, 'b', 'c'), { ok: false, errorKey: 'rebase.errLeadingSquash' });
  assert.deepEqual(buildSquashInto(linear, 'c', 'c'), { ok: false, errorKey: 'rebase.errLeadingSquash' });
  assert.deepEqual(buildSquashInto(linear, 'c', 'root'), { ok: false, errorKey: 'rebase.rootCommit' });
});

test('validateShortcutEntries mirrors the dialog rules', () => {
  const row = (action: RebaseEntryDto['action']): RebaseEntryDto => ({ id: 'x', action, summary: 'x' });
  assert.equal(validateShortcutEntries([]), 'rebase.errEmpty');
  assert.equal(validateShortcutEntries([row('drop')]), 'rebase.errNoKept');
  assert.equal(validateShortcutEntries([row('squash')]), 'rebase.errLeadingSquash');
  assert.equal(validateShortcutEntries([row('drop'), row('fixup')]), 'rebase.errNoPrevious');
  assert.equal(validateShortcutEntries([row('pick'), row('fixup')]), null);
});

const clearState: ShortcutState = {
  opsBlocked: false,
  protectedBranch: false,
  hasMore: false,
  logSort: 'committer_time',
  firstParent: false,
  noMerges: false,
  filterActive: false,
  branchScoped: false,
  detached: false,
};

test('shortcutBlockReason is null for a clean default view', () => {
  assert.equal(shortcutBlockReason(clearState), null);
});

test('shortcutBlockReason precedence: ops lock then protection then truncation', () => {
  assert.equal(shortcutBlockReason({ ...clearState, opsBlocked: true, protectedBranch: true, hasMore: true }), 'conflict.blocksCommit');
  assert.equal(shortcutBlockReason({ ...clearState, protectedBranch: true, hasMore: true }), 'log.protectedBranchHint');
  assert.equal(shortcutBlockReason({ ...clearState, hasMore: true, detached: true }), 'rebase.hintTruncated');
});

test('shortcutBlockReason disables a detached or branch-pinned view', () => {
  assert.equal(shortcutBlockReason({ ...clearState, detached: true }), 'rebase.hintCurrentBranch');
  assert.equal(shortcutBlockReason({ ...clearState, branchScoped: true }), 'rebase.hintCurrentBranch');
});

test('shortcutBlockReason disables non-default sorts and graph filters', () => {
  assert.equal(shortcutBlockReason({ ...clearState, logSort: 'author_time' }), 'rebase.hintFiltered');
  assert.equal(shortcutBlockReason({ ...clearState, logSort: 'topo' }), 'rebase.hintFiltered');
  assert.equal(shortcutBlockReason({ ...clearState, firstParent: true }), 'rebase.hintFiltered');
  assert.equal(shortcutBlockReason({ ...clearState, noMerges: true }), 'rebase.hintFiltered');
  assert.equal(shortcutBlockReason({ ...clearState, filterActive: true }), 'rebase.hintFiltered');
});

test('pane wires all three verbs and gates them before opening the dialog', () => {
  const pane = fs.readFileSync(path.resolve(import.meta.dirname, '../../components/log/CommitListPane.tsx'), 'utf8');
  assert.match(pane, /from '..\/..\/lib\/rebaseShortcuts'/);
  for (const key of ['menuSquashCommits', 'menuFixup', 'menuSquashInto']) {
    assert.ok(pane.includes(`t('rebase.${key}')`), `missing literal t('rebase.${key}')`);
  }
  assert.ok(pane.includes('truncated: hasMore'));
  assert.ok(pane.includes('buildSquashCommits(commits, targets)'));
  assert.ok(pane.includes('buildFixup(commits, commit)'));
  assert.ok(pane.includes('buildSquashInto(commits, commit.id,'));
  assert.ok(pane.includes('squashIntoCandidates(commits, commit.id)'));
  assert.ok(pane.includes('shortcutBlockReason('));
  const remap = pane.slice(pane.indexOf('const shortcutMessage = (key: string)'), pane.indexOf('const shortcutMessage = (key: string)') + 3000);
  assert.ok(remap.includes("case 'rebase.hintTruncated': return t('rebase.hintTruncated');"));
});

test('every new rebase locale key exists in all nine locales', () => {
  const locale = fs.readFileSync(path.resolve(import.meta.dirname, '../../i18n/locales/rebase.ts'), 'utf8');
  const keys = ['menuSquashCommits', 'menuFixup', 'menuSquashInto', 'hintCurrentBranch', 'hintFiltered', 'hintTruncated', 'hintContiguous', 'hintSelectTwo', 'hintNoTarget', 'hintParentMissing'];
  for (const key of keys) {
    const count = locale.split(`${key}:`).length - 1;
    assert.equal(count, 9, `${key} should exist in 9 locales, saw ${count}`);
  }
});
