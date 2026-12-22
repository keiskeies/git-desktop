/**
 * Contract guards for the two DESIGN.md 2.12.3 menus wired this round
 * (「状态栏 Git 状态」 in shell/StatusBar, 「↑/↓ 计数」 in shell/TitleBar).
 *
 * Source assertions rather than renders: the behaviours that matter here are
 * structural and were the ways an implementation could technically "finish the
 * task" while breaking the product rules —
 *
 * 1. Pull/Push rows must open the dialogs (`openDialog({ kind: ... })`). The
 *    dialogs carry the strategy choice and the credential lane (D36/D48); a bare
 *    `type: 'pull'`/`type: 'push'` dispatch in a menu file is exactly the
 *    bypass this pins out.
 * 2. Both menus must reach fetch through ONE exported implementation
 *    (lib/gitMenuOps), the D48 ① "two entry points, one behaviour" rule.
 * 3. Upstream gating may only distinguish states from the in-memory branch tree
 *    and may never disable on them — every honest path (measured: `git fetch`
 *    exits 0 without an upstream; the Update dialog offers no-upstream pulls via
 *    `sync.noUpstreamHint`) says disabled would be a false reason (D32).
 */
import '../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

const src = path.resolve(import.meta.dirname, '..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');

const statusBar = read('components', 'shell', 'StatusBar.tsx');
const titleBar = read('components', 'shell', 'TitleBar.tsx');
const gitMenuOps = read('lib', 'gitMenuOps.ts');

test('status-bar and divergence menus open the dialogs instead of dispatching pull/push', () => {
  // The pull/push rows live in the shared builder; that is where the dialog calls
  // must be, and it must not dispatch them either.
  assert.match(gitMenuOps, /openDialog\(\{ kind: 'update' \}\)/);
  assert.match(gitMenuOps, /openDialog\(\{ kind: 'push' \}\)/);
  for (const [name, source] of [
    ['gitMenuOps.ts', gitMenuOps],
    ['StatusBar.tsx', statusBar],
    ['TitleBar.tsx', titleBar],
  ] as const) {
    // The only menu-side dispatch allowed anywhere is fetch (read-only, no
    // strategy, no credential dialog to route around).
    const dispatches = source.match(/type: '(pull|push)'/g) ?? [];
    assert.deepEqual(dispatches, [], `${name} bypasses the Update/Push dialogs with a bare dispatch`);
  }
});

test('the status-bar menu and the branch menu run the one fetch implementation', () => {
  // StatusBar reaches fetch only through the shared builder; TitleBar keeps its
  // toolbar button on the same exported function. Neither may inline the
  // pipeline again — `reportFetch` is imported exactly once in the lib copy.
  assert.match(statusBar, /syncMenuEntries/);
  assert.ok(!statusBar.includes('reportFetch'), 'StatusBar re-implements the fetch report path');
  assert.match(titleBar, /runSharedFetch\(repoId/);
  assert.ok(!titleBar.includes('reportFetch'), 'TitleBar kept a second fetch pipeline');
  assert.match(gitMenuOps, /export function runSharedFetch/);
  // The report call lives only in the lib copy (twice there is fine: the login
  // and recovery dialogs replay the whole run, report included).
  assert.ok(gitMenuOps.includes('reportFetch(result'), 'the shared fetch lost its engine-sentence report');
});

test('upstream gating distinguishes unknown from none and never disables on either', () => {
  // Three states, because `branchTree === null` (Log never opened) is not
  // evidence of "no upstream"; collapsing them greyed Pull for a false reason.
  assert.match(gitMenuOps, /'unknown' \| 'none' \| 'known'/);
  assert.match(gitMenuOps, /branchTree === null/);
  // Pull's only disabled input is the snapshot; the upstream states only pick a
  // hint string (D32: no fake reasons on disabled rows — here, no disabled row).
  const pullRow = gitMenuOps.slice(gitMenuOps.indexOf("id: 'pull'"));
  assert.match(pullRow.slice(0, 200), /disabled: !snapshotReady/);
  // The unknown/none hints reuse the catalog, not invented copy: `sync.noUpstreamHint`
  // is the Update dialog's own visible line, quoted verbatim (one sentence, two places).
  assert.match(gitMenuOps, /'status\.upstreamLoading'/);
  assert.match(gitMenuOps, /'sync\.noUpstreamHint'/);
});

test('both menu anchors are keyboard-reachable buttons with labels', () => {
  // Real <button> elements give Enter/Space and focus for free (the brief's
  // accessibility line); a div with role/tabIndex hand-rolled would be the
  // fragile shape. aria-labels reuse the new status.ts keys.
  for (const [name, source, label] of [
    ['StatusBar.tsx', statusBar, "aria-label={t('status.menuGitStatus')}"],
    ['TitleBar.tsx', titleBar, "aria-label={t('status.menuSync')}"],
  ] as const) {
    assert.ok(source.includes(label), `${name} anchor lacks its aria-label`);
    assert.match(source, /<button[\s\S]{0,400}?type="button"/);
    // Right click opens the same menu the click does (2.12.3 is the context-menu
    // table; 2.12.1's cursor+2px placement comes from openMenuForEvent).
    assert.ok(source.includes('openMenuForEvent'), `${name} lacks the right-click entry`);
  }
});

test('Copy Branch Name and Open Log reuse the title-bar criterion and event', () => {
  // DESIGN.md 2.12.3 rows 4-5 (状态栏 Git 状态) must be the SAME behaviour as the
  // finished 2.12.3 当前分支名 menu, not a lookalike: same disable criterion,
  // same `ag:show-log` handoff.
  assert.match(statusBar, /disabled: !headBranch/);
  assert.match(statusBar, /copyTextSafe\(headBranch\)/);
  assert.match(statusBar, /setLogTab\('log'\)/);
  assert.match(statusBar, /new CustomEvent\('ag:show-log'\)/);
  assert.match(statusBar, /'context\.copyBranchName'/);
  assert.match(statusBar, /'context\.openInLog'/);
});
