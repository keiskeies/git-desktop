/**
 * The window-role classifier (DESIGN.md 4.7 每窗口 = 独立 webview, 缺口二
 * 「在独立窗口中打开」). `windowRole.ts` promises this file exists — its comment on
 * `DETACH_WINDOW_PREFIX` says the TS/Rust label contract is pinned here because no
 * compile-time link between the two languages is possible. It fails when:
 *
 * - the detach prefix drifts from `cmdline::DETACH_WINDOW_PREFIX`, or the extra
 *   prefix from `cmdline::MAIN_WINDOW_LABEL` + `-`: every detached pane would then be
 *   classified `extra`, gain session ownership, and overwrite the main window's
 *   persisted tabs with a description of a one-pane window — silent data loss whose
 *   only symptom appears on the next launch;
 * - the two prefixes are checked in the other order: `main-d1` starts with `main-`,
 *   so the same data loss returns without touching a single constant;
 * - an unrecognised label starts mapping to `detached`: the startup window carries the
 *   bare label `main`, and a window that believes it owns no persisted document
 *   silently refuses to restore the user's session.
 *
 * Only `roleOfLabel` is under test, and deliberately so: `windowRole()` reads a module
 * constant resolved at import time, which is the design (the gate must answer before
 * the first store effect) but also means a test could not change it. Under
 * `scripts/test-loader.mjs` there is no `window.__TAURI_INTERNALS__`, so the cached
 * role is `primary` — asserted at the bottom so the fallback path is covered too.
 */
import '../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { roleOfLabel, windowRole, isDetachedWindow, type WindowRole } from '../lib/windowRole';

/**
 * The Rust side of the contract, read off disk rather than restated as a literal: the
 * whole point of this file is that the two spellings agree, and a copy of the string
 * here would drift in exactly the same way the constant in `windowRole.ts` can.
 */
const CMDLINE_RS = fs.readFileSync(
  path.resolve(import.meta.dirname, '../../../src-tauri/src/cmdline.rs'),
  'utf8',
);

const rustConst = (name: string): string => {
  const hit = new RegExp(`pub const ${name}: &str = "([^"]+)";`).exec(CMDLINE_RS);
  assert.ok(hit, `cmdline.rs no longer declares pub const ${name}: &str = "…"`);
  return hit[1];
};

test('the label prefixes match the shell that assigns them', () => {
  // The startup window is `main`; an extra window is `main-<n>`; a pane is `main-d<n>`.
  // Asserting against the Rust constants rather than against 'main-d' means a shell
  // change fails this test and forces the TS constant to be considered, instead of
  // silently reclassifying every pane.
  assert.equal(rustConst('MAIN_WINDOW_LABEL'), 'main');
  assert.equal(rustConst('DETACH_WINDOW_PREFIX'), 'main-d');
  assert.equal(roleOfLabel('main-d1'), 'detached', 'a pane must never reach the extra branch');
  assert.equal(roleOfLabel(`${rustConst('MAIN_WINDOW_LABEL')}-1`), 'extra');
});

test('the detach namespace wins over the extra namespace', () => {
  // `main-d1` satisfies both prefixes, so order is the whole answer. Both windows are
  // full-role vs pane-role, and the mistake is one-directional: reading a pane as an
  // extra window hands it the session document (corruption), while reading an extra
  // window as a pane only loses its own geometry (annoyance).
  const cases: readonly (readonly [string, WindowRole])[] = [
    ['main', 'primary'],
    ['main-1', 'extra'],
    ['main-12', 'extra'],
    ['main-d1', 'detached'],
    ['main-d12', 'detached'],
    // The shell compares labels case-insensitively (`is_detach_label` uses
    // eq_ignore_ascii_case, and Windows window labels are not case-secure), so the
    // classifier must too — otherwise `Main-D1` would restore and overwrite a session.
    ['Main-D1', 'detached'],
    ['MAIN-D2', 'detached'],
    ['MAIN-1', 'extra'],
    // Anything else is the startup window's shape. Includes the empty string, which is
    // what a bridge that answers nothing would report. `main-` on its own is the
    // namespace rather than a label the shell ever assigns, and the dash form is the
    // one that matters: it withholds session ownership, which is the safe direction.
    ['main-', 'extra'],
    ['settings', 'primary'],
    ['', 'primary'],
  ];
  for (const [label, expected] of cases) {
    assert.equal(roleOfLabel(label), expected, `label '${label}'`);
  }
});

test('a bare detach prefix is a pane here even though the shell would not name one', () => {
  // `cmdline::is_detach_label` requires a character after `main-d`, so the shell calls
  // `main-d` a non-detach label; `next_detach_label` can never produce it either. The
  // TS classifier is intentionally the wider of the two: when in doubt it withholds
  // persisted-document ownership, which costs an unsaved window size, whereas the
  // narrower answer costs the user their tab strip. Pinned so a future "tighten it to
  // match Rust" edit has to argue with this sentence first.
  assert.equal(roleOfLabel('main-d'), 'detached');
  assert.equal(CMDLINE_RS.includes('label.len() > DETACH_WINDOW_PREFIX.len()'), true);
});

test('outside the desktop bridge this window is the primary one', () => {
  // No `window.__TAURI_INTERNALS__` under the test loader, i.e. the vite browser
  // preview and every unit test. `primary` is the only answer that leaves the app
  // usable there; `detached` would gate off session restore for a demo window.
  assert.equal(windowRole(), 'primary');
  assert.equal(isDetachedWindow(), false);
});
