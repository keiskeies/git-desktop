/**
 * DESIGN.md 5.5 file-history rev scope: the pure contract the dialog relies on.
 *
 * Scope options come from the branch tree the log already holds (local, remote,
 * tag refs plus the no-rev Current HEAD sentinel), and switching scope is a
 * fresh window: no rows, no selected pair, no pagination, no stale error.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileHistoryScopeOptions, resetFileHistoryWindow } from '../components/log/FileHistoryDialog';

const source = fs.readFileSync(
  path.resolve(import.meta.dirname, '../components/log/FileHistoryDialog.tsx'),
  'utf8',
);

const tree = {
  head: 'main',
  local: [{ name: 'main', id: 'a', isHead: true }, { name: 'feature', id: 'b', isHead: false }],
  remotes: [{ remote: 'origin', branches: [{ name: 'main', id: 'a', isHead: false }] }],
  tags: [{ name: 'v1.0', id: 'c' }],
};

test('scope options: Current HEAD is the null-rev sentinel and every ref is a single tip', () => {
  const t = (key: string, options?: Record<string, unknown>) => `${key}:${JSON.stringify(options ?? {})}`;
  const options = fileHistoryScopeOptions(tree, t);
  assert.deepEqual(options.map((o) => o.value), [
    '',
    'refs/heads/main',
    'refs/heads/feature',
    'refs/remotes/origin/main',
    'refs/tags/v1.0',
  ]);
  assert.match(options[0].label, /scopeCurrentHeadNamed/);
  assert.match(options[0].label, /main/);
  assert.match(options[1].label, /scopeLocal/);
  assert.match(options[3].label, /scopeRemote/);
  assert.match(options[4].label, /scopeTag/);
  for (const option of options.slice(1)) {
    assert.ok(!option.value.includes('..'), 'no range syntax can be produced');
  }
  assert.deepEqual(fileHistoryScopeOptions(null, t).map((o) => o.value), ['']);
  assert.match(fileHistoryScopeOptions(null, t)[0].label, /scopeCurrentHead/);
});

test('a new scope starts from an empty window: selection and pagination reset', () => {
  const blank = resetFileHistoryWindow();
  assert.deepEqual(blank.commits, []);
  assert.deepEqual(blank.selected, []);
  assert.equal(blank.hasMore, false);
  assert.equal(blank.error, null);
  assert.equal(blank.reversed, false);
  assert.equal(blank.restoring, false);
});

test('dialog wires scopeRev into the request, resets on scope change, and clears on close', () => {
  assert.match(source, /useState<string \| null>\(null\)/);
  assert.match(source, /type: 'fileHistory', repoId, path, rev: scopeRev, limit: HISTORY_PAGE_SIZE/);
  assert.match(source, /\[open, repoId, path, scopeRev\]/);
  assert.match(source, /if \(!open\) setScopeRev\(null\)/);
  assert.match(source, /const blank = resetFileHistoryWindow\(\)/);
  assert.match(source, /setSelected\(blank\.selected\)/);
  assert.match(source, /setHasMore\(blank\.hasMore\)/);
  assert.match(source, /const branchTree = useLogStore/);
  assert.match(source, /onChange=\{\(value\) => setScopeRev\(value === CURRENT_HEAD \? null : value\)\}/);
  assert.match(source, /t\('fileHistory\.title', \{ path, scope: scopeLabel \}\)/);
  assert.match(source, /t\('fileHistory\.empty', \{ scope: scopeLabel \}\)/);
});
