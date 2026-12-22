/**
 * Contract guards for DESIGN.md gap ④ (「Module 分组下的 ignore / add-to-VCS
 * 缺失」): the module group row of the commit change tree must offer the
 * untracked capabilities its file siblings offer, over the module's own scope.
 *
 * Source assertions rather than renders (same posture as statusbar-menus):
 * CommitPanel is a component and nothing here is about rendering — it is about
 * which code path a menu row fires.
 *
 * 1. D52③ 「两个入口必须走同一代码路径」: the module rows may not open a second
 *    staging/ignore pipeline. `api.repoStage` / `api.repoIgnore` stay called
 *    exactly once in the file (the `toggleStage` / `ignorePaths` lanes) and the
 *    module rows call those lanes.
 * 2. The scope law is the engine's longest-root attribution
 *    (`core/src/adapters/modules.rs`; changeTree.ts's private `moduleOf`).
 *    CommitPanel re-derives it for the untracked lane, so the function bodies
 *    must stay character-identical modulo whitespace — a drifted copy would
 *    silently disagree with the tree the user is clicking.
 * 3. `node.path === ''` is the `(root)` sentinel row (`moduleNodes`), so the
 *    owner comparison must map it to the null root, not to a module literally
 *    named `''`.
 */
import '../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

const src = path.resolve(import.meta.dirname, '..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');

const commitPanel = read('components', 'commit', 'CommitPanel.tsx');
const changeTree = read('lib', 'changeTree.ts');

/** Body of a top-level `function NAME(...) { ... }`, whitespace-normalized. */
function body(source: string, name: string): string {
  const match = source.match(new RegExp(`function ${name}\\([^)]*\\)[^{]*\\{([\\s\\S]*?)\\n\\}`));
  assert.ok(match, `${name} not found`);
  return match[1].replace(/\s+/g, ' ').trim();
}

test('module rows fire the one staging and one ignore pipeline (D52③)', () => {
  // The engine calls stay one-per-file: the lanes are `toggleStage`/`ignorePaths`,
  // and a module-specific bypass would be the second entry point D52③ forbids.
  assert.equal(commitPanel.match(/api\.repoStage\(/g)?.length, 1, 'a second repoStage call bypasses the lane');
  assert.equal(commitPanel.match(/api\.repoIgnore\(/g)?.length, 1, 'a second repoIgnore call bypasses the lane');
  // Add to VCS rides toggleStage with stage=true (the file arm's `add-vcs` lane);
  // the ignore pair rides ignorePaths with both targets (the file arm's pair).
  assert.match(commitPanel, /id: 'add-vcs-module'[\s\S]{0,200}?toggleStage\(moduleKeys, true\)/);
  assert.match(commitPanel, /id: 'ignore-module'[\s\S]{0,200}?ignorePaths\(modulePaths, 'gitignore'\)/);
  assert.match(commitPanel, /id: 'exclude-module'[\s\S]{0,200}?ignorePaths\(modulePaths, 'exclude'\)/);
  // Existing catalog labels only — no invented copy in either locale.
  for (const key of ['context.addToVcs', 'context.addToGitignore', 'context.addToExclude']) {
    assert.ok(commitPanel.includes(`t('${key}')`), `module rows lost the ${key} label`);
  }
});

test('module untracked scope re-derives changeTree.ts longest-root ownership verbatim', () => {
  // The tree groups by `moduleOf`; the menu scopes by `longestModuleRoot`. If
  // the two ever disagree, a row ignores files another row claims first.
  assert.equal(body(commitPanel, 'longestModuleRoot'), body(changeTree, 'moduleOf'));
  // The `(root)` sentinel row (path '') owns exactly the paths no root claims.
  assert.match(commitPanel, /const owner = nodePath === '' \? null : nodePath/);
  // Untracked rows only — the tracked part of a module already rides stage/unstage.
  assert.match(commitPanel, /change\.kind === 'untracked' && longestModuleRoot\(change\.path, roots\) === owner/);
});

test('module scope is read from the snapshot, not collectKeys, and only in module mode', () => {
  // The unversioned section is flat (changeTree.ts: "untracked never merges
  // in"), so subtree keys can never carry a module's untracked files.
  assert.match(commitPanel, /moduleUntrackedChanges\(node\.path, changes, snapshot\?\.moduleRoots \?\? \[\]\)/);
  // Reference identity against the section roots, not a path comparison:
  // `moduleNodes` rebuilds nested folders trie-relatively, so a nested folder
  // could share the string of a different module's root.
  assert.match(commitPanel, /groupMode === 'module' && sections\.some\(\(section\) => section\.nodes\.some\(\(top\) => top === node\)\)/);
});
