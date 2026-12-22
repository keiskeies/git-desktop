/**
 * Contract guards for DESIGN.md 2.10.1 「更新后在 Log 顶部显示 incoming 摘要」 — the
 * Log-top record of an inbound run.
 *
 * The strip itself needs a DOM this harness does not have, so this file follows
 * acceptFileSideConfirm.test.ts: every decision that can be expressed as a pure
 * function is called directly, and the parts that only exist as JSX or as a call
 * site are asserted against the source text. Copy is pinned by KEY, never by
 * restating a sentence — check-i18n proves the keys exist in both locales.
 *
 * What each test defends:
 * 1. the label is the ref the engine integrated, shortened the way the engine's own
 *    branch-tree rows shorten it, and left verbatim when it is not a remote-tracking
 *    ref (the UI does not know what such a ref is);
 * 2. an unnamed source renders a different *stem*, not a filler — the absence is a
 *    fact about the run (DESIGN.md 4.12), so 「Brought in 3 commits」 must be reachable
 *    and 「…from unknown source」 must not be;
 * 3. 「查看」 is hidden unless the compare dialog could actually answer, and is wired to
 *    TWO-DOT mode over the strip's own endpoints, because three-dot runs `merge-base`
 *    and would list a different set beside the counted number;
 * 4. the summary belongs to the repository that produced it and to no other;
 * 5. `null` clears rather than leaving the previous run's line, and a repository
 *    switch clears it too;
 * 6. every inbound run's three dispatch sites report it, so no route into a pull can
 *    land commits without saying so.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { incomingIsCurrent, useLogStore, type IncomingSummary } from '../logStore';
import { incomingSourceLabel, incomingViewable } from '../../components/log/IncomingSummaryStrip';
import type { IncomingRangeDto } from '../../api/types';

const STRIP = fs.readFileSync(
  path.resolve(import.meta.dirname, '../../components/log/IncomingSummaryStrip.tsx'),
  'utf8',
);
const PANE = fs.readFileSync(
  path.resolve(import.meta.dirname, '../../components/log/CommitListPane.tsx'),
  'utf8',
);
const DIALOG = fs.readFileSync(
  path.resolve(import.meta.dirname, '../../components/log/CompareDialog.tsx'),
  'utf8',
);
const UI_STORE = fs.readFileSync(path.resolve(import.meta.dirname, '../uiStore.ts'), 'utf8');
const LOCALES = fs.readFileSync(
  path.resolve(import.meta.dirname, '../../i18n/locales/log.ts'),
  'utf8',
);
const APP_CSS = fs.readFileSync(
  path.resolve(import.meta.dirname, '../../styles/app.css'),
  'utf8',
);
const PUSH_DIALOG = fs.readFileSync(
  path.resolve(import.meta.dirname, '../../components/sync/PushDialog.tsx'),
  'utf8',
);
const UPDATE_DIALOG = fs.readFileSync(
  path.resolve(import.meta.dirname, '../../components/sync/UpdateProjectDialog.tsx'),
  'utf8',
);
const RECOVERY = fs.readFileSync(path.resolve(import.meta.dirname, '../../lib/recoveryOps.ts'), 'utf8');

function range(overrides: Partial<IncomingRangeDto> = {}): IncomingRangeDto {
  return {
    base: 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
    tip: 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
    count: 3,
    sourceRef: 'refs/remotes/origin/main',
    ...overrides,
  };
}

test('incomingSourceLabel: a remote-tracking ref is shortened to what the user types', () => {
  assert.equal(incomingSourceLabel('refs/remotes/origin/main'), 'origin/main');
  assert.equal(incomingSourceLabel('refs/remotes/origin/feature/x'), 'origin/feature/x');
});

test('incomingSourceLabel: a ref outside that namespace is shown verbatim', () => {
  // Renaming it would be a guess about the user's repository: `refs/heads/topic` and a
  // tag name are both things a sync lane can legitimately report, and neither is a
  // remote-tracking ref the UI may rewrite.
  assert.equal(incomingSourceLabel('refs/heads/topic'), 'refs/heads/topic');
  assert.equal(incomingSourceLabel('v1.2.0'), 'v1.2.0');
});

test('incomingSourceLabel: the absences render no name', () => {
  assert.equal(incomingSourceLabel(null), null);
  // The prefix alone is a ref that names nothing; printing 「来自 」 with a trailing
  // space is a sentence with a hole, which is the same claim-before-content error as
  // printing a filler.
  assert.equal(incomingSourceLabel(''), null);
  assert.equal(incomingSourceLabel('refs/remotes/'), null);
});

test('incomingViewable: both endpoints and a non-zero count are required', () => {
  assert.equal(incomingViewable(range()), true);
  assert.equal(incomingViewable(range({ base: '' })), false);
  assert.equal(incomingViewable(range({ tip: '' })), false);
  // The engine withholds a zero-count range, so this arm is a wire-truth guard rather
  // than a rendering choice: with a zero on the wire, 「查看」 would open an empty
  // compare dialog under a sentence that counted nothing.
  assert.equal(incomingViewable(range({ count: 0 })), false);
});

test('incomingIsCurrent: only the repository that ran the update may draw the strip', () => {
  const summary: IncomingSummary = { repoId: 'repo-a', range: range() };
  assert.equal(incomingIsCurrent(summary, 'repo-a'), true);
  // A perfectly good range about another project must not follow the user into this
  // one: the sentence would be about commits these rows do not contain.
  assert.equal(incomingIsCurrent(summary, 'repo-b'), false);
  assert.equal(incomingIsCurrent(summary, null), false);
  assert.equal(incomingIsCurrent(null, 'repo-a'), false);
});

test('setIncoming binds the run to its repository and null clears it', () => {
  const store = useLogStore.getState();
  store.setIncoming('repo-a', range());
  assert.deepEqual(useLogStore.getState().incoming, { repoId: 'repo-a', range: range() });
  // `null` is every absence the engine reports (unnameable ref, unresolvable ref,
  // unborn HEAD, zero commits), and the correct rendering of each is no strip — which
  // only holds if a later `null` also removes the *previous* run's line.
  store.setIncoming('repo-a', null);
  assert.equal(useLogStore.getState().incoming, null);
  store.setIncoming('repo-a', range());
  store.clearIncoming();
  assert.equal(useLogStore.getState().incoming, null);
});

test('resetForRepo drops the previous repository’s summary', () => {
  const store = useLogStore.getState();
  store.setIncoming('repo-a', range());
  store.resetForRepo('repo-b');
  assert.equal(useLogStore.getState().incoming, null);
});

test('the sentence has a named-source stem and a source-less one', () => {
  // Two stems rather than one padded sentence: an unnamed source is a fact about the
  // run, so 「Brought in 3 commits」 has to be reachable. A filler inside the count
  // sentence would credit an origin the engine could not name.
  // `_other` carries in every locale; `_one` only where the language has a
  // one/other split (en, zh, de, fr, es, ru). zh-TW, ja and ko have a single
  // plural form, so the `_other` row alone is canonical there — 9 vs 6 is a
  // CLDR fact, not a missing translation.
  for (const [key, expected] of [
    ['incomingCount_one', 6], ['incomingCountFrom_one', 6],
    ['incomingCount_other', 9], ['incomingCountFrom_other', 9],
  ] as const) {
    const occurrences = LOCALES.match(new RegExp(`^\\s+${key}:`, 'gm'))?.length ?? 0;
    assert.equal(occurrences, expected, `${key} must exist once in every locale whose plural categories need it`);
  }
  assert.match(STRIP, /t\('log\.incomingCountFrom'/);
  assert.match(STRIP, /t\('log\.incomingCount'/);
  // The fallback keys exist for the compare title, which interpolates both labels and
  // therefore cannot render the arm with no name label-less.
  for (const key of ['incomingBeforeRun', 'incomingSourceUnknown', 'incomingView']) {
    const occurrences = LOCALES.match(new RegExp(`^\\s+${key}:`, 'gm'))?.length ?? 0;
    assert.equal(occurrences, 9, `${key} must exist once in every locale`);
  }
  assert.doesNotMatch(
    STRIP,
    /t\('log\.incomingCount',\s*\{[^}]*\bsource\b/,
    'the source-less stem must not be handed a source interpolation',
  );
});

test('「查看」 opens the strip’s own endpoints in two-dot mode', () => {
  // The count is `base..tip`; three-dot would resolve `merge-base(base, tip)` and can
  // list fewer commits than the sentence counted, splitting one report in two.
  assert.match(STRIP, /left:\s*range\.base/);
  assert.match(STRIP, /right:\s*range\.tip/);
  assert.match(STRIP, /mode:\s*'twoDots'/);
  // The mode is a field of the `compare` dialog arm, and the dialog honours it on every
  // open — the hook outlives `destroyOnHidden`, so a toggle left by a previous open
  // would otherwise leak into the next request.
  assert.match(UI_STORE, /kind:\s*'compare'[\s\S]{0,900}mode\?:\s*CompareMode/);
  assert.match(DIALOG, /dialog\.mode\s*\?\?\s*'threeDots'/);
  assert.match(DIALOG, /setMode\(initialMode\)/);
});

test('the strip is mounted above the rows it qualifies and is not dismissable', () => {
  assert.match(PANE, /<IncomingSummaryStrip\s*\/>/);
  // It sits in the notice stack, outside the scroll container, so the sentence stays
  // attached to the list while the rows scroll — the rule the three notices above it
  // follow.
  const mountedAt = PANE.indexOf('<IncomingSummaryStrip');
  const scrollAt = PANE.indexOf('className="ag-log-scroll"');
  assert.ok(mountedAt > 0 && scrollAt > mountedAt, 'the strip must precede the scroll container');
  // Only the toast acknowledges the run; a close button here would let the user hide
  // the evidence that commits arrived.
  assert.doesNotMatch(STRIP, /clearIncoming|onClose|aria-label=\{t\('common\.close'\)/);
});

test('the strip has its own class and no inline style', () => {
  assert.match(STRIP, /className="ag-log-incoming-summary"/);
  assert.match(APP_CSS, /^\.ag-log-incoming-summary\s*\{/m);
  assert.doesNotMatch(STRIP, /style=\{\{/);
});

test('every inbound run reports its summary', () => {
  // Three routes land commits: 「更新并推送」, Update Project, and the failure dialog's
  // 「拉取后重试」. A route that updates without recording it is the defect :387 exists
  // to fix, so each dispatch site is pinned to the store call.
  assert.equal((PUSH_DIALOG.match(/setIncoming\(repoId, pull\.incoming\)/g) ?? []).length, 1);
  assert.equal((UPDATE_DIALOG.match(/setIncoming\(repoId, result\.incoming\)/g) ?? []).length, 1);
  assert.equal((RECOVERY.match(/setIncoming\(repoId, result\.incoming\)/g) ?? []).length, 1);
});

test('no site recomputes the count the engine measured', () => {
  // The engine counts while the refs it names are still live; Update Project’s cleanup
  // prunes and deletes refs afterwards, so a UI-side recount would page a range whose
  // tip no longer resolves.
  for (const source of [PUSH_DIALOG, UPDATE_DIALOG, RECOVERY, STRIP]) {
    assert.doesNotMatch(source, /incoming\.count\s*\+\s*|\.length\s*===\s*incoming/);
  }
});
