/**
 * Contract tests for changesPatch.ts (DESIGN.md 2.14.3 创建「从提交/工作区变更
 * 生成 `.patch`」).
 *
 * What each assertion falsifies:
 * - the payload tests fail if either whole-scope dispatch stops sending
 *   `paths: []` — an omitted/undefined list is the engine's other whole-scope
 *   spelling, but `[]` is the contract the per-file exports set by passing one
 *   path, and a future refactor that drops the field changes which arm the
 *   engine reads without any UI-visible reason; the strategy test fails if the
 *   whitespace setting stops being threaded (the export would silently stop
 *   honouring 忽略空白 changes);
 * - the combiner tests fail if an empty scope ever produces writable text (the
 *   0-byte patch bug class: two empty halves must land in case 'empty' with
 *   text ''), if one empty half leaks its blank body into the document, or if
 *   the half order flips (the document claims staged-then-worktree);
 * - the separator test pins the measured fact, not the constant: two engine
 *   halves each ending in '\n' join into a document with exactly ONE blank line
 *   at the seam — two blank lines or none is a silent format change a unit test
 *   can no longer see (measured 2026-12-14, .tmp/cpx-probe/logs/measure.log);
 * - the filename tests fail if the derived name stops coming from the repo
 *   folder, or if a name Windows would refuse (illegal characters, trailing
 *   dot/space, reserved device name) reaches the save dialog instead of the
 *   'changes' fallback;
 * - the i18n tests fail if a key the panel renders is renamed in code but not
 *   in one locale (same indirection hole stageScope.test.ts closes elsewhere).
 *
 * No `harness.mjs` import on purpose: changesPatch must import cleanly in
 * plain node with no window shim — that is the module's purity contract.
 */
import test from 'node:test';
import assert from 'node:assert/strict';

import { changesPatchCommands, changesPatchFileName, joinChangesPatch } from '../changesPatch';
import { commit_en, commit_zh } from '../../i18n/locales/commit';

/** A realistic half: git ends every hunk line, so the body ends in '\n'. */
const STAGED = 'diff --git a/a.txt b/a.txt\nindex 1111111..2222222 100644\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-one\n+two\n';
const UNSTAGED = 'diff --git a/c.txt b/c.txt\nindex 3333333..4444444 100644\n--- a/c.txt\n+++ b/c.txt\n@@ -1 +1 @@\n-one\n+two\n';

test('whole-scope payloads: both commands carry paths [] with the same strategy', () => {
  const [staged, worktree] = changesPatchCommands('repo-7', 'trim_whitespaces');
  assert.deepEqual(staged, { type: 'stagedPatch', repoId: 'repo-7', paths: [], strategy: 'trim_whitespaces' });
  assert.deepEqual(worktree, { type: 'worktreePatch', repoId: 'repo-7', paths: [], strategy: 'trim_whitespaces' });
  // Dispatch order fixes the document's half order: staged answers first.
  assert.ok(staged.type === 'stagedPatch' && worktree.type === 'worktreePatch');
});

test('both halves empty is "nothing to export", never an empty document', () => {
  const joined = joinChangesPatch('', '');
  assert.equal(joined.case, 'empty');
  assert.equal(joined.text, '');
  // Whitespace-only bodies are engine noise, not content (same trim() test the
  // stash export uses before it offers a file).
  assert.equal(joinChangesPatch('  \n', '\n\t').case, 'empty');
});

test('one populated half keeps exactly that half\'s bytes', () => {
  const stagedOnly = joinChangesPatch(STAGED, '');
  assert.equal(stagedOnly.case, 'staged-only');
  assert.equal(stagedOnly.text, STAGED);
  const unstagedOnly = joinChangesPatch('', UNSTAGED);
  assert.equal(unstagedOnly.case, 'unstaged-only');
  assert.equal(unstagedOnly.text, UNSTAGED);
});

test('both halves join staged-first with exactly one blank line at the seam', () => {
  const joined = joinChangesPatch(STAGED, UNSTAGED);
  assert.equal(joined.case, 'both');
  // The exact document: neither half may gain or lose a byte at the seam.
  assert.equal(joined.text, STAGED + '\n' + UNSTAGED);
  // The seam structurally: each half ends in '\n', so JOIN '\n' renders as one
  // blank line between '+two' (last hunk line of the staged half) and the
  // first 'diff --git' of the worktree half. Two blank lines ('\n\n\n') or
  // none ('\n' glued straight onto the diff header) are silent format changes
  // this pins against.
  assert.ok(joined.text.includes('+two\n\ndiff --git a/c.txt'));
  assert.ok(!joined.text.includes('\n\n\n'));
  assert.ok(!joined.text.startsWith('\n'));
  assert.ok(joined.text.endsWith('+two\n'));
  // And never a blank document on a non-empty case:
  assert.notEqual(joined.text.trim(), '');
});

test('file name derives from the repository folder, Windows-safe', () => {
  assert.equal(changesPatchFileName({ name: '显示名', root: 'D:\\item\\ai-git' }), 'ai-git.patch');
  assert.equal(changesPatchFileName({ name: 'x', root: '/home/dev/my.app' }), 'my.app.patch');
  // Illegal characters are replaced, not dropped, so the name stays recognisable
  // (one dash per refused character: < > : are all on Windows' forbidden list).
  assert.equal(changesPatchFileName({ name: 'x', root: 'C:\\a<b>c:d' }), 'a-b-c-d.patch');
  // A trailing dot would be silently stripped by Windows, so the fallback answers
  // instead. ("myrepo", not "repo": check-i18n scans quoted `word.word` literals
  // as translation keys, and `repo.patch` would read as one.)
  assert.equal(changesPatchFileName({ name: 'myrepo', root: 'D:\\x\\bad.' }), 'myrepo.patch');
  // Reserved device names (with or without extension) never reach the dialog.
  assert.equal(changesPatchFileName({ name: 'work', root: '/srv/con' }), 'work.patch');
  assert.equal(changesPatchFileName({ name: 'work', root: '/srv/con.txt' }), 'work.patch');
  // Root unusable and tab name unusable -> the 'changes' literal the per-file
  // export already uses as its own fallback.
  assert.equal(changesPatchFileName({ name: 'con', root: '' }), 'changes.patch');
  assert.equal(changesPatchFileName(null), 'changes.patch');
});

test('the export entry\'s copy exists in both locales', () => {
  // The panel renders these through t() indirection that check-i18n's literal
  // scan cannot follow from the menu builder; pin both locales here.
  for (const key of ['exportPatch', 'exportPatchDisabled'] as const) {
    assert.equal(typeof commit_en[key], 'string');
    assert.ok(commit_en[key].trim().length > 0, `en/${key} is blank`);
    assert.equal(typeof commit_zh[key], 'string');
    assert.ok(commit_zh[key].trim().length > 0, `zh/${key} is blank`);
  }
});
