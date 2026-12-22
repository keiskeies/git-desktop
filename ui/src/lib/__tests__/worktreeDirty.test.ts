/**
 * Unit tests for the worktree panel's dirty column (DESIGN.md 2.9.2
 * 「路径 + 分支 + dirty 标记」, engine side in `core/src/domain/worktree.rs`).
 *
 * The column is not decoration: a badge is a claim about whether the **Remove** button on the
 * same row destroys work, and `clean` is the only state that says it does not. What these
 * tests pin, and the plausible edit each one catches:
 *
 * 1. **Every wire state is answered, and only `not_scanned` renders nothing.** The table is a
 *    `switch` without a `default` arm, so a new engine state is already a compile error here —
 *    but a `default:` added to "fix" it would answer the safety question optimistically, so
 *    the runtime test asserts the no-badge case is exactly one state.
 * 2. **No two states share a tone.** Collapsing `unknown` into `dirty`, or `unavailable` into
 *    `no_working_copy`, is a one-line refactor that reads as tidying; each of those pairs means
 *    something different about the Remove button and must stay visually distinct.
 * 3. **Every key the table returns exists in both locales.** `check-i18n.mjs` proves the
 *    catalog is complete for keys it can resolve; this proves the *table* points at leaves that
 *    are actually there, including the plural stem used with `count`.
 * 4. **Each tone has a rule in `app.css`.** `check-styles.mjs` matches classes that appear in
 *    `className` literals in TSX; the tones live as plain data in this module, so nothing else
 *    in the toolchain connects the string to the stylesheet — an unstyled tone renders as
 *    default text, which is precisely the "clean looks like nothing" failure the table avoids.
 * 5. **The three refusals keep different sentences.** `repo.restricted` is actionable,
 *    `E_NOT_IMPLEMENTED` is a capability fact, and `E_REPO_AUDIT_UNAVAILABLE` is a check this
 *    window could not run; folding the first two together either blames the user for a build
 *    limitation or hides the one thing they can do, and folding in the third tells the user
 *    their repository holds executable config that nobody read.
 * 6. Two source-level guards on the host (same posture as `list-nav-wiring.test.ts`): an
 *    unanswered row defaults to `not_scanned`, never `clean`; and a note that can be answered
 *    opens the settings section that actually holds the trust switch.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import type { WorktreeDirtyState } from '../../api/types';
import {
  worktreeDirtyBadge,
  worktreeDirtyFailure,
  worktreeDirtyRefusal,
  worktreeDirtyRefusalKeys,
  type WorktreeDirtyRefusal,
} from '../worktreeDirty';
import { worktree_en, worktree_zh } from '../../i18n/locales/worktree';

/**
 * Typed as a record rather than an array on purpose: a record over the union is the one shape
 * the compiler checks in *both* directions, so growing `WorktreeDirtyState` in `api/types.ts`
 * fails this file until the table, the copy and the stylesheet grow with it.
 */
const ALL_STATES: Record<WorktreeDirtyState, true> = {
  clean: true,
  dirty: true,
  unknown: true,
  no_working_copy: true,
  unavailable: true,
  not_scanned: true,
};

const STATES = Object.keys(ALL_STATES) as WorktreeDirtyState[];

const APP_CSS = fs.readFileSync(path.resolve(import.meta.dirname, '../../styles/app.css'), 'utf8');
const PANE = fs.readFileSync(
  path.resolve(import.meta.dirname, '../../components/worktree/WorktreePane.tsx'),
  'utf8',
);

/** Block comments only — `//` is not a CSS comment (same rule as check-styles.mjs). */
const stripComments = (text: string) => text.replace(/\/\*[\s\S]*?\*\//g, '');
const CSS = stripComments(APP_CSS);

test('dirty table: every wire state is answered and only not_scanned renders nothing', () => {
  const badges = new Map<WorktreeDirtyState, ReturnType<typeof worktreeDirtyBadge>>();
  for (const state of STATES) badges.set(state, worktreeDirtyBadge(state));

  // The single no-badge state, and nothing else may be silent: absence is how the panel shows
  // "the column did not answer", so a second silent state would hide a real claim.
  assert.deepEqual(
    STATES.filter((state) => badges.get(state) === null),
    ['not_scanned'],
  );

  for (const state of STATES) {
    const badge = badges.get(state);
    if (!badge) continue;
    // Copy keys are namespaced leaves: the panel resolves them through `t`, and an
    // un-namespaced string would render as a raw key while still passing the catalog test.
    assert.match(badge.messageKey, /^worktree\./, `${state} label key`);
    assert.match(badge.hintKey, /^worktree\./, `${state} hint key`);
    assert.notEqual(badge.messageKey, badge.hintKey, `${state} label and hint are the same key`);
    assert.match(badge.tone, /^is-[a-z-]+$/, `${state} tone is not a modifier class`);
  }

  // `clean` must be an affirmative chip, not the default look of an empty cell: the state that
  // authorises Remove has to be as visible as the state that warns against it.
  assert.ok(worktreeDirtyBadge('clean'));
});

test('dirty table: no two states share a tone, and clean stays alone as the safe one', () => {
  const tones = STATES.map((state) => ({ state, badge: worktreeDirtyBadge(state) })).filter(
    (entry) => entry.badge !== null,
  );
  const seen = new Map<string, string>();
  for (const { state, badge } of tones) {
    const previous = seen.get(badge!.tone);
    assert.equal(previous, undefined, `${state} and ${previous} collapse to tone ${badge!.tone}`);
    seen.set(badge!.tone, state);
  }

  // The colour of each state is chosen by consequence, so the two states that must never be
  // confused with each other are pinned by name: `unknown` is as loud as `dirty` (assuming
  // clean there is what destroys work) and is not the same hue as the `added` green of clean.
  assert.notEqual(worktreeDirtyBadge('unknown')!.tone, worktreeDirtyBadge('clean')!.tone);
  assert.notEqual(worktreeDirtyBadge('unknown')!.tone, worktreeDirtyBadge('dirty')!.tone);
  assert.notEqual(worktreeDirtyBadge('no_working_copy')!.tone, worktreeDirtyBadge('clean')!.tone);
});

test('dirty table: every key it returns exists in both locales', () => {
  const hasLeaf = (catalog: Record<string, string>, leaf: string) =>
    leaf in catalog || `${leaf}_one` in catalog || `${leaf}_other` in catalog;

  for (const state of STATES) {
    const badge = worktreeDirtyBadge(state);
    if (!badge) continue;
    for (const key of [badge.messageKey, badge.hintKey]) {
      const leaf = key.split('.')[1];
      assert.ok(hasLeaf(worktree_en, leaf), `${key} missing from en-US`);
      assert.ok(hasLeaf(worktree_zh, leaf), `${key} missing from zh-CN`);
    }
  }

  // The refusal notes are copy too, and they are reached only through the classifier — a
  // catalog hole there would surface as a raw key at the worst possible moment.
  for (const refusal of ['restricted', 'no-lane', 'not_checked'] as const) {
    const keys = worktreeDirtyRefusalKeys(refusal);
    for (const key of [keys.messageKey, keys.hintKey]) {
      const leaf = key.split('.')[1];
      assert.ok(hasLeaf(worktree_en, leaf), `${key} missing from en-US`);
      assert.ok(hasLeaf(worktree_zh, leaf), `${key} missing from zh-CN`);
    }
  }
});

test('dirty table: every tone it returns has a rule in app.css', () => {
  // check-styles.mjs cannot see this: it matches classes in TSX `className` literals, and the
  // tones are data in this module. Without this assertion a renamed tone renders as plain text.
  for (const state of STATES) {
    const badge = worktreeDirtyBadge(state);
    if (!badge) continue;
    const selector = `.ag-worktree-tag.${badge.tone}`;
    assert.ok(
      CSS.includes(`${selector} {`) || CSS.includes(`${selector},`),
      `${selector} has no rule (state ${state})`,
    );
    // The rule must set a colour: a tone that inherits the row's text colour is indistinguishable
    // from the neutral tags, which is the failure the tone exists to prevent.
    const rule = CSS.slice(CSS.indexOf(selector));
    const body = rule.slice(0, rule.indexOf('}') + 1);
    assert.match(body, /color:\s*var\(--ag-/, `${selector} sets no colour token`);
  }
});

test('refusals: the three "no answer" codes stay distinguishable and none is retryable', () => {
  // Every string below is a wire code the engine really mints, and the tables are spelled
  // `{ code: '…' }` because that is the one position `check-i18n` recognises as a diagnostic
  // code rather than a copy key (`CODE_POSITION` in the script). The alternative — inventing a
  // key-shaped fake to dodge the gate — would test a code this lane can never receive.
  const REFUSALS: { code: string; refusal: WorktreeDirtyRefusal }[] = [
    // `api/mod.rs` mints it from `ensure_trusted`; the scan is trust-gated because a status
    // read runs the repository's own filters (`.tmp/m50-wtdirty/probe6.log`).
    { code: 'repo.restricted', refusal: 'restricted' },
    // Only reachable while another lane owns `GitWorktree`; kept live for that day.
    { code: 'E_NOT_IMPLEMENTED', refusal: 'no-lane' },
    // `session.rs` `ensure_trusted` mints it when the audit itself failed to read. It is a
    // refusal rather than a failure because the scan was never started, and separate from
    // `restricted` because the repository was not found to hold anything executable (D105).
    { code: 'E_REPO_AUDIT_UNAVAILABLE', refusal: 'not_checked' },
  ];
  for (const { code, refusal } of REFUSALS) {
    assert.equal(worktreeDirtyRefusal(code), refusal);
    // A refusal is not a failure: the retry button would re-run a scan the engine already
    // declined, and the note would accuse the user's repository of being broken.
    const outcome = worktreeDirtyFailure(code);
    assert.ok(outcome.blocked, `${code} is not classified as a refusal`);
    assert.equal(outcome.failed, false, `${code} offered a retry`);
  }

  // Anything else is a real failure and must reach the retryable arm. The first two are what
  // this lane actually gets back from a status run that started and did not answer.
  const FAILURES: { code: string }[] = [
    { code: 'E_STATUS_FAILED' },
    { code: 'E_GIT_CRASHED' },
    { code: 'repo.not_found' },
    { code: '' },
  ];
  for (const { code } of FAILURES) {
    const outcome = worktreeDirtyFailure(code);
    assert.equal(outcome.blocked, null, `${code} silently treated as a refusal`);
    assert.equal(outcome.failed, true, `${code} offered no retry`);
  }

  // The codes are matched exactly, not by substring: the engine reuses `repo.*` keys for writes
  // and `E_*` codes across lanes, and a loose match would send the wrong sentence with it.
  assert.equal(worktreeDirtyRefusal('E_WORKTREE_UNAVAILABLE'), null);
  // Built rather than written, so the gate does not read a code the engine does not mint as a
  // missing translation while the matcher still sees a longer string starting with its own key.
  assert.equal(worktreeDirtyRefusal('repo.restricted' + 'ness'), null);
});

test('host wiring: an unanswered row defaults to not_scanned and the trust note has its exit', () => {
  // Not `?? 'clean'`: the engine answers every listed row (see `WorktreeDirtiesDto`), so a row
  // with no entry means the panel is looking at a listing the scan never covered. Defaulting to
  // clean would put an authorising chip on a row nobody checked.
  assert.match(PANE, /dirtyByPath\.get\(row\.path\)\s*\?\?\s*'not_scanned'/);
  assert.doesNotMatch(PANE, /dirtyByPath\.get\(row\.path\)\s*\?\?\s*'clean'/);

  // Both trust-shaped refusals point at the settings switch: the checkbox lives in the `git`
  // section, so a section rename silently turns the note into dead copy. Pin the pair the way
  // the store persists it. `not_checked` belongs here too because the switch is an explicit
  // override — it works whether or not the audit managed to read anything.
  assert.match(PANE, /dirtyBlocked === 'restricted' \|\| dirtyBlocked === 'not_checked'/);
  assert.match(PANE, /openDialog\(\{ kind: 'settings', section: 'git' \}\)/);

  // The badge is the only tag with an icon, and the icon comes from an exhaustive record over
  // the wire union — the mechanism that makes a new state a compile error rather than a
  // missing glyph. All six state names must be keys of that record.
  const record = PANE.slice(PANE.indexOf('BADGE_ICONS'), PANE.indexOf('export function WorktreePane'));
  assert.ok(record.includes('Record<WorktreeDirtyState,'));
  for (const state of STATES) {
    assert.match(record, new RegExp(`^\\s*${state}:`, 'm'), `${state} has no badge icon`);
  }
});
