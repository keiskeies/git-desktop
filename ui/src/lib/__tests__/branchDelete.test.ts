/**
 * The shared delete-branch gate (DESIGN.md 2.12.6, 2.12.1 「不可用项禁用并给原因」).
 *
 * Both TitleBar's branch menu and BranchPane's branch context menu ask this helper
 * why a delete row is unavailable, so the precedence cannot drift between the two
 * entry points. What each assertion falsifies:
 *  - a protected non-HEAD branch must be disabled with the protection hint (if the
 *    gate dropped protection, the row would dispatch into an engine refusal);
 *  - HEAD must win over protection (if the arms were reordered, the current branch
 *    would blame the protection policy instead of the always-true HEAD reason);
 *  - an unprotected non-HEAD branch stays enabled with no hint (a gate that always
 *    disables would make deletion unreachable);
 *  - the aggregate menu row (TitleBar's top-level "Delete Branch…") must enable
 *    when at least one branch is deletable, blame protection when the only
 *    non-HEAD branches are protected, and blame HEAD when the list is empty or
 *    holds HEAD only (regresses if the top-level row is conditioned on HEAD alone
 *    or on the first branch's state).
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { branchDeleteGate, branchMenuDeleteGate } from '../branchDelete';

test('HEAD outranks protection in the per-branch gate', () => {
  assert.deepEqual(branchDeleteGate({ isHead: true, protected: false }), {
    disabled: true,
    hintKey: 'branch.deleteCurrentDisabled',
  });
  assert.deepEqual(branchDeleteGate({ isHead: true, protected: true }), {
    disabled: true,
    hintKey: 'branch.deleteCurrentDisabled',
  });
});

test('a protected non-HEAD branch is disabled with the protection hint', () => {
  assert.deepEqual(branchDeleteGate({ isHead: false, protected: true }), {
    disabled: true,
    hintKey: 'log.protectedBranchHint',
  });
});

test('a free non-HEAD branch is enabled with no hint', () => {
  const gate = branchDeleteGate({ isHead: false, protected: false });
  assert.equal(gate.disabled, false);
  assert.equal(gate.hintKey, null);
});

test('the aggregate delete row enables when any non-HEAD branch is free', () => {
  const gate = branchMenuDeleteGate(
    [
      { isHead: true, name: 'main' },
      { isHead: false, name: 'feature' },
    ],
    (name) => name === 'main',
  );
  assert.equal(gate.disabled, false);
  assert.equal(gate.hintKey, null);
});

test('the aggregate delete row blames protection when every non-HEAD branch is protected', () => {
  const gate = branchMenuDeleteGate(
    [
      { isHead: true, name: 'main' },
      { isHead: false, name: 'release/1.0' },
    ],
    () => true,
  );
  assert.equal(gate.disabled, true);
  assert.equal(gate.hintKey, 'log.protectedBranchHint');
});

test('the aggregate delete row blames HEAD for an empty list or HEAD only', () => {
  for (const branches of [[], [{ isHead: true, name: 'main' }]]) {
    const gate = branchMenuDeleteGate(branches, () => false);
    assert.equal(gate.disabled, true);
    assert.equal(gate.hintKey, 'branch.deleteCurrentDisabled');
  }
});

test('a protected HEAD alone still reports the HEAD reason', () => {
  const gate = branchMenuDeleteGate([{ isHead: true, name: 'main' }], () => true);
  assert.equal(gate.disabled, true);
  assert.equal(gate.hintKey, 'branch.deleteCurrentDisabled');
});

const titleBar = fs.readFileSync(path.resolve(import.meta.dirname, '../../components/shell/TitleBar.tsx'), 'utf8');
const branchPane = fs.readFileSync(path.resolve(import.meta.dirname, '../../components/log/BranchPane.tsx'), 'utf8');

/** The source from a menu item id up to the next sibling item or the list end. */
function entryText(source: string, id: string): string {
  const start = source.indexOf(`id: '${id}'`);
  assert.ok(start >= 0, `entry ${id} is missing`);
  const next = source.indexOf("id: '", start + 1);
  return source.slice(start, next < 0 ? undefined : next);
}

test('both delete entries take their disabled state and hint from the shared gate', () => {
  assert.ok(titleBar.includes("from '../../lib/branchDelete'"), 'TitleBar no longer shares the delete gate');
  assert.ok(branchPane.includes("from '../../lib/branchDelete'"), 'BranchPane no longer shares the delete gate');
  assert.match(titleBar, /branchMenuDeleteGate\(local, isProtected\)/);
  assert.match(titleBar, /branchDeleteGate\(\{ isHead: branch\.isHead, protected: isProtected\(branch\.name\) \}\)/);
  assert.match(branchPane, /branchDeleteGate\(\{ isHead: branch\.isHead, protected: deleteProtected \}\)/);
  // The old subtree's inline OR belonged to one surface only; it must not come
  // back as a second precedence table beside the helper.
  assert.ok(!branchPane.includes('branch.isHead || deleteProtected'), 'BranchPane re-inlined the two-condition gate');
  assert.doesNotMatch(entryText(titleBar, 'delete-branch'), /disabled:\s*local\.filter/, 'TitleBar fell back to the HEAD-only aggregate');
  assert.ok(!branchPane.includes('branch.isHead ? t(\'branch.deleteCurrentDisabled\')'), 'BranchPane re-inlined the hint precedence');
});

test('the title-bar top-level delete row is danger, like the branch pane row', () => {
  const titleDelete = entryText(titleBar, 'delete-branch');
  assert.match(titleDelete, /danger: true/);
  assert.match(titleDelete, /disabled: deleteGate\.disabled/);
  assert.match(titleDelete, /hint: deleteGate\.hintKey \? t\(deleteGate\.hintKey\) : undefined/);
  const paneDelete = entryText(branchPane, 'delete');
  assert.match(paneDelete, /danger: true/);
  assert.match(paneDelete, /disabled: deleteGate\.disabled/);
  assert.match(paneDelete, /hint: deleteGate\.hintKey \? t\(deleteGate\.hintKey\) : undefined/);
});

test('title-bar toolbar: focus-only commit button is demoted, and the icons point the right way', () => {
  assert.ok(!titleBar.includes('ag-sync-btn is-primary'), 'the focus-only commit button is styled as the primary action again');
  assert.match(titleBar, /t\('palette\.focusCommit'\)/);
  assert.match(titleBar, /t\('shell\.focusCommitHint'\)/);
  assert.match(titleBar, /<CloudDownloadOutlined \/> \{t\('shell\.fetch'\)\}/);
  assert.match(titleBar, /<SyncOutlined \/> \{t\('shell\.update'\)\}/);
  assert.match(titleBar, /<CloudUploadOutlined \/> \{t\('shell\.push'\)\}/);
  assert.ok(!titleBar.includes('CloudSyncOutlined'), 'the non-directional cloud icon is back on fetch');
});
