/**
 * Contract guards for the list-nav wiring of the remotes manager and the
 * credentials panel (the two record lists converted after the Group A dialogs).
 * `lib/__tests__/listNav.test.ts` pins the hook; these two hosts differ from
 * the stash/file-history hosts in exactly the ways a future edit could silently
 * undo, and each rule below is a mistake that would compile, keep the hook's
 * unit tests green, and ship a keyboard trap:
 *
 * 1. `containerProps` must ride the element that scrolls and whose children are
 *    only rows — both hosts moved their non-row content (hints, warnings, the
 *    error line, the empty message) outside the grid, because the hook indexes
 *    `container.children` positionally for `scrollIntoView` and the page probe.
 * 2. Neither list has a read-only verb: the remotes rows write (rename, set-URL)
 *    or destroy (remove), and a credential row's only verb is Forget, which
 *    erases without confirming. So `onActivate`/`canActivate` must stay absent —
 *    Enter has nothing to do, and the hook must not swallow the keystroke.
 * 3. In the remotes dialog, a bubbled Enter reaches `DialogBody`'s submit and
 *    would fire the add-remote validation on every arrow-walk; the subtree opts
 *    out via `data-enter-skip`, and it must sit on the nav container (the event
 *    passes through it on the way up).
 * 4. `aria-selected`/`aria-activedescendant` are illegal on list/listitem
 *    (ARIA 1.2), so neither host may regress to those roles.
 *
 * Source assertions rather than renders (same posture as list-nav-wiring): no
 * DOM exists in this harness, and every rule is about which code path the
 * markup opens.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

const src = path.resolve(import.meta.dirname, '..', '..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');

const remotes = read('components', 'remote', 'RemotesManagerDialog.tsx');
const credentials = read('components', 'settings', 'CredentialsPanel.tsx');

/**
 * The argument object of the `useListNav({ ... })` call in a host source,
 * comments stripped — the hosts document *why* `onActivate` is absent using
 * that very word, and the guards below test the code, not the prose.
 */
function navOptions(source: string): string {
  const start = source.indexOf('useListNav({');
  assert.ok(start >= 0, 'host never calls useListNav');
  const end = source.indexOf('});', start);
  assert.ok(end > start, 'useListNav options block unterminated');
  return source.slice(start, end).replace(/\/\*[\s\S]*?\*\//g, '');
}

for (const [name, host] of [
  ['RemotesManagerDialog', remotes],
  ['CredentialsPanel', credentials],
] as const) {
  test(`${name}: rows are a grid of direct children, never a list`, () => {
    assert.match(host, /role="grid"/);
    assert.match(host, /\{\.\.\.nav\.containerProps\}/);
    assert.match(host, /role="row"/);
    assert.match(host, /role="gridcell"/);
    // list/listitem would make aria-selected and aria-activedescendant illegal,
    // and list-nav.css deliberately paints no highlight for them.
    assert.ok(!/role="list"/.test(host), 'role="list" makes aria-selected illegal');
    assert.ok(!/role="listitem"/.test(host), 'role="listitem" makes aria-selected illegal');
  });

  test(`${name}: rowProps spreads first and the highlight class follows isActive`, () => {
    assert.match(host, /\{\.\.\.nav\.rowProps\(/);
    assert.match(host, /nav\.isActive\(index\) \? ' is-active'/);
    // One tab stop, on the container (from containerProps); a row tabIndex
    // would turn the list back into one tab press per row.
    assert.ok(!/tabIndex/.test(host), 'rows must not become tab stops');
  });

  test(`${name}: Enter has no verb — its rows' only actions write or destroy`, () => {
    const options = navOptions(host);
    // No onActivate at all: the hook leaves Enter to bubble rather than
    // swallowing a keystroke the list cannot honor. If a read-only verb is ever
    // added (open the remote in a browser, inspect the credential target), it
    // must arrive as an explicit onActivate, and this guard must be rewritten
    // to demand that only that verb lives there.
    assert.ok(!/onActivate/.test(options), 'a destructive-only list must not bind Enter');
    assert.ok(!/canActivate/.test(options), 'canActivate without onActivate does nothing');
    // Belt and braces: none of the mutating handlers may appear in the options.
    assert.ok(
      !/renameRemote|saveRemoteUrl|removeRemote|forget\(/.test(options),
      'Enter must never reach a write or delete lane',
    );
  });

  test(`${name}: loading disables the keys without moving the tab stop`, () => {
    assert.match(navOptions(host), /disabled: loading/);
  });
}

test('RemotesManagerDialog: the empty hint replaces the grid instead of joining it', () => {
  // The hook's index is `remotes.length`-based; a hint rendered as a grid child
  // would shift every physical index and make children[active] point at prose.
  assert.match(remotes, /count: remotes\.length/);
  const grid = remotes.slice(remotes.indexOf('role="grid"'), remotes.indexOf('</DialogBody>'));
  assert.ok(!/remotes\.empty/.test(grid), 'the empty hint must live outside the nav grid');
});

test('RemotesManagerDialog: a bubbled Enter cannot submit the add-remote form', () => {
  // DialogBody submits on any Enter that bubbles to it from outside a
  // TEXTAREA/BUTTON and outside [data-enter-skip]; the nav container is the
  // first element the bubbled keystroke passes, so the opt-out lives there.
  assert.match(
    remotes,
    /data-enter-skip[\s\S]{0,80}\{\.\.\.nav\.containerProps\}/,
    'data-enter-skip must ride the nav container',
  );
});

test('CredentialsPanel: the nav grid contains only remote rows', () => {
  // The session block and DialogError live outside the grid: the hook counts
  // `targets.remotes`, and any non-row child would desync that count from the
  // container's real children.
  assert.match(credentials, /count: \(targets\?\.remotes \?\? \[\]\)\.length/);
  const gridStart = credentials.indexOf('{...nav.containerProps}');
  const afterGrid = credentials.slice(gridStart, credentials.indexOf('{(targets?.sessionTargets'));
  assert.ok(gridStart > 0, 'containerProps not found');
  assert.ok(!/DialogError/.test(afterGrid), 'the error line must live outside the nav grid');
  assert.ok(!/sessionTitle/.test(afterGrid), 'the session block must live outside the nav grid');
});
