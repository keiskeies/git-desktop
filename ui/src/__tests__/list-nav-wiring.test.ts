/**
 * Contract guards for the list-nav wiring of the two Group A dialogs
 * (stash viewer, file history). The hook itself is pinned by
 * lib/__tests__/listNav.test.ts; what is unpinnable there and lives here is
 * *how a host spreads it*, because every one of these rules can be broken by a
 * plausible-looking edit inside the component while the hook's unit tests stay
 * green:
 *
 * 1. `containerProps` must land on the element that actually scrolls (the
 *    hook measures the page length off that element's `clientHeight` and reads
 *    the row height off its direct children), and the ARIA contract is
 *    grid/row/gridcell — `aria-selected` and `aria-activedescendant` are not
 *    legal on list/listitem.
 * 2. Selection ≠ highlight: both hosts have a user selection of their own
 *    (the file driving the footer button / the compare pair), so the explicit
 *    `aria-selected` must come AFTER the `rowProps` spread (a later spread
 *    wins) or the hook's default silently re-labels the keyboard ring as the
 *    user's selection.
 * 3. The file-history header row is a physical child of the list, so the
 *    index offset lives in one named constant and `isDestination` must exclude
 *    it — otherwise arrow keys can park on a column header.
 * 4. Enter is the row's read-only verb only (open a diff). The file history's
 *    write lanes (`restoreFromCommit`, compare) must stay out of `onActivate`;
 *    an Enter on a row may never open the "take this version" confirmation.
 *
 * Source assertions rather than renders (same posture as module-menu-scope):
 * no DOM exists in this harness, and every rule above is about which code
 * path the markup opens.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

const src = path.resolve(import.meta.dirname, '..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');

const stash = read('components', 'stash', 'StashEntryDialog.tsx');
const fileHistory = read('components', 'log', 'FileHistoryDialog.tsx');

/** The argument object of the `useListNav({ ... })` call in a host source. */
function navOptions(source: string): string {
  const start = source.indexOf('useListNav({');
  assert.ok(start >= 0, 'host never calls useListNav');
  const end = source.indexOf('});', start);
  assert.ok(end > start, 'useListNav options block unterminated');
  return source.slice(start, end);
}

for (const [name, host, listClass] of [
  ['StashEntryDialog', stash, 'ag-stashview-list'],
  ['FileHistoryDialog', fileHistory, 'ag-filehistory-list'],
] as const) {
  test(`${name}: containerProps rides the scrolling grid container`, () => {
    // The class named here is the one `overflow: auto` is declared on
    // (app.css / stash.css); anything else measures a non-scrolling box.
    assert.match(
      host,
      new RegExp(`className="${listClass}"[\\s\\S]{0,300}?role="grid"[\\s\\S]{0,300}?\\{\\.\\.\\.nav\\.containerProps\\}`),
    );
    // list/listitem would make aria-selected illegal for AT.
    assert.ok(!/role="list"/.test(host), 'role="list" makes aria-selected illegal');
    assert.ok(!/role="listitem"/.test(host), 'role="listitem" makes aria-selected illegal');
  });

  test(`${name}: the host's own aria-selected overwrites rowProps' default`, () => {
    // Order is the contract: rowProps spreads first, the real selection wins
    // afterwards. A pre-spread aria-selected compiles fine and lies silently.
    assert.match(host, /\{\.\.\.nav\.rowProps\(/);
    const explicit = host.search(/aria-selected=\{(?!index ===)/);
    assert.ok(explicit > 0, 'no host-owned aria-selected');
    assert.ok(host.indexOf('{...nav.rowProps(') < explicit, 'aria-selected sits before the rowProps spread');
    assert.match(host, /nav\.isActive\(index\) \? ' is-active'/);
    // One tab stop, on the container (from containerProps); a row tabIndex
    // would turn a 300-row list back into 300 tab presses.
    assert.ok(!/tabIndex/.test(host), 'rows must not become tab stops');
  });

  test(`${name}: the pointer moves the highlight alongside the selection`, () => {
    assert.match(host, /nav\.setActive\(index\)/);
  });

  test(`${name}: Enter fires a read-only verb and nothing else`, () => {
    const options = navOptions(host);
    assert.match(options, /onActivate: \(index\) => \{/);
    assert.ok(
      !/restoreFromCommit|takeVersion|compare\(/.test(options),
      'Enter must never reach a write lane',
    );
  });
}

test('StashEntryDialog: Enter opens the highlighted file\'s diff', () => {
  assert.match(navOptions(stash), /onActivate: \(index\) => \{[\s\S]*openFile\(file\)/);
  // No header row exists here, so the list counts files directly.
  assert.match(navOptions(stash), /count: files\.length/);
});

test('FileHistoryDialog: the header row is a named non-destination', () => {
  assert.match(fileHistory, /const HEADER_ROWS = 1;/);
  const options = navOptions(fileHistory);
  assert.match(options, /count: commits\.length \+ HEADER_ROWS/);
  assert.match(options, /isDestination: \(index\) => index >= HEADER_ROWS/);
  // Enter maps the physical index back onto the commit list.
  assert.match(options, /commits\[index - HEADER_ROWS\][\s\S]*openCommit\(commit\)/);
  // The header is markup, not a navigation row: columnheaders, no rowProps.
  const head = fileHistory.match(/role="row"\>([\s\S]*?)<\/div>/);
  assert.ok(head, 'header row not found');
  assert.equal(head[1].match(/role="columnheader"/g)?.length, 4);
  assert.ok(!/nav\.rowProps/.test(head[1]), 'the header row must not be a navigation row');
  // Data rows address themselves from HEADER_ROWS onwards.
  assert.match(fileHistory, /const index = position \+ HEADER_ROWS;/);
});
