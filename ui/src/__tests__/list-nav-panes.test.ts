/**
 * Contract guards for the list-nav wiring of the panes and record dialogs that
 * the two existing guard files do not cover: the stash / worktree / submodule
 * panes, the reflog viewer and the operation-history dialog. DESIGN.md 2.9.3
 * 「树/列表方向键 + Enter」 is satisfied by these hosts today; what is unpinnable
 * in `lib/__tests__/listNav.test.ts` (which tests the hook, not the spread) is
 * pinned here, because every rule below can be broken by a plausible-looking
 * edit inside a component while the hook's unit tests stay green — the same
 * posture as `list-nav-wiring.test.ts` and `lib/__tests__/listNavRecords.test.ts`:
 *
 * 1. `containerProps` rides the element that actually scrolls (each class named
 *    below is the one `overflow: auto` is declared on), and the ARIA contract is
 *    grid/row/gridcell — `aria-selected`/`aria-activedescendant` are illegal on
 *    list/listitem (ARIA 1.2), so no host may regress to those roles.
 * 2. The hook indexes `container.children` positionally. Where a physical child
 *    is not a record (the reflog's column header) the offset must live in the
 *    named `HEADER_ROWS` constant and `isDestination` must exclude it; where a
 *    notice or loading placeholder replaces or precedes the rows, `count` must be
 *    zero for exactly the states in which no rows are mounted — otherwise the
 *    hook measures the notice's height for its page and points
 *    `aria-activedescendant` at an id that was never rendered.
 * 3. Enter binds only the row's read-only verb (open the entry / the working
 *    copy / the child repo / the commit's diff, undo the newest record). Apply,
 *    Pop, Drop, remove, Update, Sync, reset and stale-row undo are writes behind
 *    confirmations and must never be reachable from `onActivate`; on rows whose
 *    verb is absent the hook must be given no way to swallow Enter (either no
 *    `onActivate` at all — remotes/credentials, guarded elsewhere — or a
 *    `canActivate` gate, as here for bare worktrees and non-newest records).
 *
 * Source assertions rather than renders: no DOM exists in this harness, and
 * every rule above is about which code path the markup opens.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

const src = path.resolve(import.meta.dirname, '..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');

const stash = read('components', 'stash', 'StashPane.tsx');
const worktree = read('components', 'worktree', 'WorktreePane.tsx');
const submodule = read('components', 'submodule', 'SubmodulePane.tsx');
const reflog = read('components', 'log', 'ReflogDialog.tsx');
const opHistory = read('components', 'undo', 'OperationHistoryDialog.tsx');

/**
 * The argument object of the `useListNav({ ... })` call in a host source,
 * comments stripped — the hosts document *why* a verb is or is not bound using
 * those very words, and the guards below test the code, not the prose.
 */
function navOptions(source: string): string {
  const start = source.indexOf('useListNav({');
  assert.ok(start >= 0, 'host never calls useListNav');
  const end = source.indexOf('});', start);
  assert.ok(end > start, 'useListNav options block unterminated');
  return source
    .slice(start, end)
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/\/\/[^\n]*/g, '');
}

for (const [name, host, scrollClass] of [
  ['StashPane', stash, 'ag-stash-scroll'],
  ['WorktreePane', worktree, 'ag-worktree-scroll'],
  ['SubmodulePane', submodule, 'ag-submodule-scroll'],
  ['ReflogDialog', reflog, 'ag-reflog-list'],
  ['OperationHistoryDialog', opHistory, 'ag-ophistory-list'],
] as const) {
  test(`${name}: containerProps rides the scrolling grid container`, () => {
    assert.match(
      host,
      new RegExp(`className="${scrollClass}"[\\s\\S]{0,300}?\\{\\.\\.\\.nav\\.containerProps\\}`),
    );
    assert.match(host, /role="grid"/);
    assert.match(host, /role="row"/);
    // list/listitem would make aria-selected and aria-activedescendant illegal,
    // and list-nav.css deliberately paints no highlight for them.
    assert.ok(!/role="list"/.test(host), 'role="list" makes aria-selected illegal');
    assert.ok(!/role="listitem"/.test(host), 'role="listitem" makes aria-selected illegal');
  });

  test(`${name}: rowProps spreads first and the highlight class follows isActive`, () => {
    assert.match(host, /\{\.\.\.nav\.rowProps\(/);
    // The StashPane row swaps the whole className on the ternary; the others
    // append ` is-active`. Both forms must keep the highlight driven by
    // isActive, not by a second class.
    assert.match(host, /nav\.isActive\([^)]*\)[^\n]*is-active/);
    // One tab stop, on the container (from containerProps); a row tabIndex would
    // turn the list back into one tab press per row.
    assert.ok(!/tabIndex/.test(host), 'rows must not become tab stops');
  });
}

test('StashPane: the error state zeroes the count, Enter opens the viewer only', () => {
  const options = navOptions(stash);
  // The error notice replaces the rows in the ternary; keys over unmounted rows
  // would point aria-activedescendant at a missing id.
  assert.match(options, /count: error \? 0 : entries\.length/);
  assert.match(options, /onActivate: \(index\) => \{[\s\S]*openDialog\(\{ kind: 'stashEntry'/);
  // Apply / Pop / Drop / export / create-branch are writes (or dialogs of their
  // own) behind buttons and confirmations; none may ride Enter.
  assert.ok(
    !/runStashApply|apply\(|\bpop\b|stashDrop|drop\(|exportPatch|createBranch/.test(options),
    'Enter must never reach a stash write lane',
  );
});

test('WorktreePane: failure zeroes the count; Enter opens and is gated off bare rows', () => {
  const options = navOptions(worktree);
  assert.match(options, /count: panelState === 'failed' \|\| cliMissing \? 0 : rows\.length/);
  // `open` returns early for a bare registration, so Enter on that row must
  // bubble rather than be swallowed — the gate mirrors the button's `disabled`.
  assert.match(options, /canActivate: \(index\) => rows\[index\]\?\.bare !== true/);
  assert.match(options, /onActivate: \(index\) => \{[\s\S]*void open\(row\)/);
  assert.ok(
    !/worktreeRemove|removePlain|confirmRemove|offerForce|prune|mutate/.test(options),
    'Enter must never reach a worktree removal',
  );
});

test('SubmodulePane: notices stay outside the grid; Enter opens the child only', () => {
  const options = navOptions(submodule);
  assert.match(options, /count: rows\.length/);
  assert.match(options, /onActivate: \(index\) => \{[\s\S]*void openChild\(row\)/);
  assert.ok(
    !/runUpdate|runSync|onUpdate|onSync|submoduleUpdate|submoduleSync/.test(options),
    'Enter must never reach a submodule write',
  );
  // Container contract: the scroller's children are only the row ternary — the
  // failed / truncated / unavailable / credential notices sit above the
  // container in the source, or every positional index would be shifted.
  assert.ok(
    submodule.indexOf('ag-submodule-notice') < submodule.indexOf('ag-submodule-scroll'),
    'a notice inside the grid would desync the hook children from the row count',
  );
  assert.match(submodule, /className="ag-submodule-scroll"[\s\S]{0,200}\{loading && rows\.length === 0 \?/);
  // Selection (checkbox) and highlight are different truths: the host's
  // aria-selected must be written AFTER the rowProps spread or it is silently
  // overwritten by the hook's default.
  assert.ok(
    submodule.indexOf('{...nav.rowProps(index)}') < submodule.indexOf('aria-selected={checked}'),
    'aria-selected={checked} must come after the rowProps spread',
  );
});

test('ReflogDialog: the header is a named non-destination and Enter opens the diff', () => {
  assert.match(reflog, /const HEADER_ROWS = 1;/);
  const options = navOptions(reflog);
  assert.match(options, /count: entries\.length \+ HEADER_ROWS/);
  assert.match(options, /isDestination: \(index\) => index >= HEADER_ROWS/);
  assert.match(options, /entries\[index - HEADER_ROWS\][\s\S]*showEntryDiff\(entry\)/);
  // Every mutating reflog action is a reset (soft/mixed/hard/keep); a reset from
  // Enter would let a keystroke that reads like "open" rewrite the branch.
  assert.ok(!/resetTo|resetTo\(|ResetMode/.test(options), 'Enter must never reach a reset');
  // The header is markup, not a navigation row: columnheaders, no rowProps.
  const head = reflog.match(/className="ag-reflog-head"[\s\S]*?<\/div>/);
  assert.ok(head, 'header row not found');
  assert.equal(head[0].match(/role="columnheader"/g)?.length, 5);
  assert.ok(!/nav\.rowProps/.test(head[0]), 'the header row must not be a navigation row');
  // Data rows address themselves from HEADER_ROWS onwards.
  assert.match(reflog, /const index = position \+ HEADER_ROWS;/);
});

test('OperationHistoryDialog: only the newest record has an Enter verb', () => {
  const options = navOptions(opHistory);
  assert.match(options, /count: records\.length/);
  // `undoLast` consumes the newest record only; Enter on any older row must
  // bubble so the key still closes the dialog, mirroring the row button's
  // `disabled` predicate (including the busy gate).
  assert.match(options, /canActivate: \(index\) => index === 0 && latestAllowed && !busy/);
  assert.match(options, /onActivate: \(\) => void undoLatest\(\)/);
  // Older rows stay steppable — reading them is why the history is open.
  assert.ok(!/isDestination/.test(options), 'every record row is a destination');
});
