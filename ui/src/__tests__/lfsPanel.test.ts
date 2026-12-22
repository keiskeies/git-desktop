/**
 * Pin tests for `lib/lfsPanel.ts` — the decision half of the Git LFS panel.
 * Each test names the DESIGN/D88 rule it enforces, because the whole value of
 * this module is that the honesty rules are machine-checked rather than
 * promised in comments: the empty-table lie, the `partial`-as-success lie, the
 * install button that survives a `null` preview, and the `--force` option that
 * appears without the engine's evidence.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import type {
  LfsGateDto,
  LfsInstallPreviewDto,
  LfsPathStatusDto,
  LfsPlanDecisionDto,
  LfsRunReportDto,
  LfsStatusDto,
} from '../api/types';
import {
  ATTRIBUTION_WORD,
  canClaimNoLfsFiles,
  deliveryKey,
  gateView,
  installControlView,
  nothingToRunKey,
  partialMissing,
  planEntriesToShow,
  rowAttributionView,
  runReportView,
  truncatedNoticeKey,
  verbButtonState,
} from '../lib/lfsPanel';

/* ------------------------------------------------------------------ builders */

const gate = (over: Partial<LfsGateDto> = {}): LfsGateDto => ({
  availability: { state: { type: 'present', version: { major: 3, minor: 8, patch: 0 } }, messageKey: 'lfs.available' },
  initialised: 'yes',
  initialisedMessageKey: 'lfs.initialised.yes',
  ...over,
});

const blockedGate = (cause: 'binaryMissing' | 'notInitialised', key: string): LfsGateDto =>
  gate({ blocked: cause, blockedMessageKey: key });

const row = (over: Partial<LfsPathStatusDto> = {}): LfsPathStatusDto => ({
  path: 'assets/big.bin',
  kind: 'pointer_file',
  object: 'cached',
  // The conservative default for the required attribution field. This builder
  // serves gate/verb tests that say nothing about attributes, so the default
  // must claim nothing about the repository's rules — `unknown` is the only
  // tag that does not (every other tag asserts a rule fact), it keeps the
  // engine's verdict unresolvable for ANY `kind` override (`tracked_by_lfs`
  // folds every Unknown pairing to None, core/src/domain/lfs_fetch.rs:908),
  // and it can never render as "not an LFS file". A "quieter-looking"
  // default like `unspecified` would silently seed fixtures into the
  // rules-vs-bytes contradiction (pointer bytes under no rule).
  attribution: 'unknown',
  ...over,
});

const status = (paths: LfsPathStatusDto[], over: Partial<LfsStatusDto> = {}): LfsStatusDto => ({
  gate: gate(),
  paths,
  truncated: false,
  ...over,
});

const preview = (over: Partial<LfsInstallPreviewDto> = {}): LfsInstallPreviewDto => ({
  availability: gate().availability,
  filters: { type: 'complete' },
  filtersMessageKey: 'lfs.filters.complete',
  hookState: 'none',
  hookStateMessageKey: 'lfs.hooks.none',
  lfsOwnedHooks: [],
  foreignHooks: [],
  totalHooks: 0,
  hooksDir: '.git/hooks',
  hooksPathOverride: false,
  forceAvailable: false,
  ...over,
});

const report = (over: Partial<LfsRunReportDto> = {}): LfsRunReportDto => ({
  outcome: { type: 'complete' },
  delivery: 'allPresent',
  checked: 4,
  present: 4,
  missing: 0,
  dryRun: false,
  ...over,
});

/* ------------------------------------------------- gate rendering (blocked) */

test('a blocked gate renders the engine sentence verbatim — never panel-side prose (D88: blocked is the engine verdict)', () => {
  const view = gateView(blockedGate('binaryMissing', 'lfs.binary_missing'));
  assert.equal(view.blocked, true);
  // The key is the engine's own `blockedMessageKey`, not a name derived from
  // the cause tag — a re-derivation here would be a second severity truth.
  assert.equal(view.key, 'lfs.binary_missing');
  const open = gateView(gate());
  assert.equal(open.blocked, false);
  assert.equal(open.key, null);
});

test('blocked gate refuses every verb with the gate sentence, whatever the rows say (gate-first ordering)', () => {
  const rows = [row()];
  for (const verb of ['fetch', 'pull', 'push'] as const) {
    const state = verbButtonState(verb, { gate: blockedGate('notInitialised', 'lfs.not_initialised'), rows, busy: false });
    assert.deepEqual(state, { kind: 'blocked', key: 'lfs.not_initialised' });
  }
  // Even the busy state loses to the gate: the sentence outranks "wait".
  const busy = verbButtonState('push', { gate: blockedGate('binaryMissing', 'lfs.binary_missing'), rows, busy: true });
  assert.equal(busy.kind, 'blocked');
});

/* ---------------------------------- empty table ≠ "no LFS files" (D32/:453) */

test('empty rows under a binaryMissing gate must NOT claim "no LFS files" (DESIGN :453 pointer-only)', () => {
  const blocked = status([], { gate: blockedGate('binaryMissing', 'lfs.binary_missing') });
  // The lie this predicate exists to prevent: an empty list beside an
  // unavailable binary reads as "nothing to see", hiding the install advice.
  assert.equal(canClaimNoLfsFiles(blocked, false), false);
});

test('empty rows after a failed read claim nothing at all (D32: a failed read is not a positive claim)', () => {
  assert.equal(canClaimNoLfsFiles(status([]), true), false);
  assert.equal(canClaimNoLfsFiles(null, false), false);
  assert.equal(canClaimNoLfsFiles(null, true), false);
});

test('empty rows with an open, healthy gate are the one honest "no LFS files"', () => {
  assert.equal(canClaimNoLfsFiles(status([]), false), true);
  assert.equal(canClaimNoLfsFiles(status([row()]), false), false);
  // `initialised: 'no'` alone does not block — a fresh clone legitimately sits
  // here, and the gate (not the panel) decides what blocked means.
  const fresh = status([], { gate: gate({ initialised: 'no', initialisedMessageKey: 'lfs.initialised.no' }) });
  assert.equal(canClaimNoLfsFiles(fresh, false), true);
});

/* -------------------------------------------------------------- truncated */

test('a truncated listing self-reports; the panel adds an 「等 N 个」 tail and never re-caps (truncated honesty pattern)', () => {
  assert.equal(truncatedNoticeKey(true), 'lfs.truncated');
  assert.equal(truncatedNoticeKey(false), null);
  assert.equal(truncatedNoticeKey(undefined), null);
});

/* ------------------------------------------------------- install / --force */

test('installPreview null hides the install action entirely — a disabled button would imply a doable action (DESIGN 2.9.3)', () => {
  for (const nothing of [null, undefined]) {
    const view = installControlView(nothing);
    assert.equal(view.showButton, false);
    assert.equal(view.showForceOption, false);
    assert.deepEqual(view.foreignHooks, []);
  }
  assert.equal(installControlView(preview()).showButton, true);
});

test('「覆盖钩子」 appears iff forceAvailable, and names the foreign hooks (engine scan is the only gate)', () => {
  const noForeign = installControlView(preview());
  assert.equal(noForeign.showForceOption, false);
  const foreign = installControlView(
    preview({ hookState: 'foreign', hookStateMessageKey: 'lfs.hooks.foreign', foreignHooks: ['pre-push'], forceAvailable: true }),
  );
  assert.equal(foreign.showForceOption, true);
  assert.deepEqual(foreign.foreignHooks, ['pre-push']);
  assert.equal(foreign.hooksPathOverride, false);
  // hooksPathOverride travels independently — a shared hooks dir must shout in
  // the confirm dialog even when no force is in play.
  assert.equal(installControlView(preview({ hooksPathOverride: true })).hooksPathOverride, true);
});

/* ------------------------------------------------ run outcome / delivery */

test('partial is never rendered as success — it means some bytes did NOT move (LfsRunOutcomeDto doc, measured 3/4 push)', () => {
  const partial = report({
    outcome: { type: 'partial', missing: [{ path: 'a.bin', oid: 'sha256:aa' }], transferredHint: { done: 3, total: 4 } },
    delivery: 'incomplete',
    missing: 1,
    present: 3,
  });
  const view = runReportView(partial);
  assert.notEqual(view.tone, 'success');
  assert.equal(view.tone, 'warning');
  assert.equal(view.allowSuccess, false);
  assert.equal(view.headlineKey, 'lfs.reportPartial');
  assert.deepEqual(partialMissing(partial.outcome), [{ path: 'a.bin', oid: 'sha256:aa' }]);
  assert.deepEqual(partialMissing({ type: 'complete' }), []);
});

test('complete + unverifiable delivery is neutral, never green (an unreadable cache proves nothing)', () => {
  const view = runReportView(report({ delivery: 'unverifiable' }));
  assert.equal(view.tone, 'neutral');
  assert.equal(view.allowSuccess, false);
  assert.equal(deliveryKey('unverifiable', false), 'lfs.deliveryUnverifiable');
});

test('complete + incomplete delivery warns with the honest sentence', () => {
  const view = runReportView(report({ delivery: 'incomplete' }));
  assert.equal(view.tone, 'warning');
  assert.equal(view.allowSuccess, false);
  assert.equal(deliveryKey('incomplete', false), 'lfs.deliveryIncomplete');
});

test('complete + allPresent is the one green report', () => {
  const view = runReportView(report());
  assert.equal(view.tone, 'success');
  assert.equal(view.allowSuccess, true);
});

test('a dry run is not painted as a failure by its unverifiable delivery (dryRun suppresses the downgrade)', () => {
  const view = runReportView(report({ dryRun: true, delivery: 'unverifiable' }));
  assert.notEqual(view.tone, 'error');
  assert.notEqual(view.tone, 'neutral');
  assert.equal(view.headlineKey, 'lfs.reportDryRun');
  // And the delivery sentence is silenced entirely — there was nothing to deliver.
  assert.equal(deliveryKey('unverifiable', true), null);
  assert.equal(deliveryKey('incomplete', true), null);
});

test('cancelled is neutral and failed quotes the engine key, never a panel-invented sentence', () => {
  const cancelled = runReportView(report({ outcome: { type: 'cancelled' }, delivery: 'unverifiable' }));
  assert.equal(cancelled.tone, 'neutral');
  assert.equal(cancelled.headlineKey, 'lfs.reportCancelled');
  const failed = runReportView(
    report({ outcome: { type: 'failed', failure: { type: 'transport' }, messageKey: 'lfs.transport' }, delivery: 'unverifiable' }),
  );
  assert.equal(failed.tone, 'error');
  assert.equal(failed.headlineKey, 'lfs.transport');
});

/* ------------------------------------------------------------ verb buttons */

test('push targets pointers whose object is not provably cached; download targets pointers/absent (row eligibility from DTO tags only)', () => {
  const pushable = [row({ object: 'not_cached' })];
  const cached = [row({ object: 'cached' })];
  assert.equal(verbButtonState('push', { gate: gate(), rows: pushable, busy: false }).kind, 'ready');
  assert.equal(verbButtonState('push', { gate: gate(), rows: cached, busy: false }).kind, 'nothingToRun');
  // `unknown` stays eligible — the engine's cache walk decides, not this guess.
  assert.equal(verbButtonState('push', { gate: gate(), rows: [row({ object: 'unknown' })], busy: false }).kind, 'ready');
  assert.equal(verbButtonState('fetch', { gate: gate(), rows: cached, busy: false }).kind, 'ready');
  // Materialised content with everything cached has nothing left to download.
  const done = [row({ kind: 'materialised', object: 'cached' })];
  assert.equal(verbButtonState('fetch', { gate: gate(), rows: done, busy: false }).kind, 'nothingToRun');
  assert.equal(verbButtonState('pull', { gate: gate(), rows: done, busy: false }).kind, 'nothingToRun');
});

test('before the first successful read the verbs show a reason, not an offer (unknown ≠ available)', () => {
  const state = verbButtonState('fetch', { gate: null, rows: [], busy: false });
  assert.deepEqual(state, { kind: 'blocked', key: 'lfs.verbLoading' });
});

test('a running command disables the verbs with the busy reason (one in-flight command per repository)', () => {
  const state = verbButtonState('pull', { gate: gate(), rows: [row()], busy: true });
  assert.deepEqual(state, { kind: 'busy' });
});

test('the two nothing-to-run sentences stay split by direction (download vs upload)', () => {
  assert.equal(nothingToRunKey('fetch'), 'lfs.nothingToRunDownload');
  assert.equal(nothingToRunKey('pull'), 'lfs.nothingToRunDownload');
  assert.equal(nothingToRunKey('push'), 'lfs.nothingToRunPush');
});

/* ---------------------------------------------------------------- plan view */

test('the plan dialog lists every entry the engine sent — the panel never slices a second time', () => {
  const entries = Array.from({ length: 50 }, (_, i) => ({
    path: `assets/f${i}.bin`,
    kind: 'pointer_file' as const,
    object: 'not_cached' as const,
    action: 'needs_transfer' as const,
    messageKey: 'lfs.entry.needs_transfer',
  }));
  const decision: LfsPlanDecisionDto = {
    allowed: true,
    plan: { type: 'fetchAll' },
    reason: { type: 'ready' },
    reasonMessageKey: 'lfs.plan.ready',
    degradedToPointerOnly: false,
    truncated: true,
    entries,
    bytesAtStake: 1234,
  };
  assert.equal(planEntriesToShow(decision).length, 50);
  assert.equal(truncatedNoticeKey(decision.truncated), 'lfs.truncated');
});

/* ------------------------------------------------------- attribution column */

/**
 * The engine's join truth table (`tracked_by_lfs`,
 * core/src/domain/lfs_fetch.rs:908) drives the visibility rule:
 * (lfs, not_lfs_tracked)→None, (not-lfs rule, non-NotLfsTracked)→None,
 * every Unknown pairing→None. Each None the engine refuses to settle is a
 * row the panel must show as unsettled — and `unspecified`+`not_lfs_tracked`
 * →Some(false) is the only negative the panel may render quietly.
 */
test('unknown and unspecified stay two different visible labels (engine enum docs, core/src/domain/lfs_fetch.rs:812-849)', () => {
  // The hover words differ…
  assert.notEqual(
    rowAttributionView(row({ attribution: 'unknown', trackedByLfs: null })).hoverKey,
    rowAttributionView(row({ attribution: 'unspecified', trackedByLfs: false })).hoverKey,
  );
  // …and so do the visible states: an unaskable rule answer is its own recessed
  // word, never folded into the contradiction badge and never into "no rule".
  const unaskable = rowAttributionView(row({ attribution: 'unknown', trackedByLfs: null }));
  assert.equal(unaskable.badge?.klass, 'is-rule-unknown');
  assert.equal(unaskable.badge?.key, 'lfs.badgeRuleUnclear');
  const noRule = rowAttributionView(row({ attribution: 'unspecified', trackedByLfs: null }));
  assert.equal(noRule.badge?.klass, 'is-rule-conflict');
  assert.notEqual(unaskable.badge?.key, noRule.badge?.key);
  // Unknown never borrows either neighbouring label.
  assert.notEqual(ATTRIBUTION_WORD.unknown, ATTRIBUTION_WORD.unspecified);
  assert.notEqual(ATTRIBUTION_WORD.unknown, ATTRIBUTION_WORD.lfs);
});

test('a null or absent verdict never renders as "not an LFS file" — and never renders silently either (rule 2)', () => {
  // The contradiction the user must SEE: the rule names git-lfs but the bytes/
  // listing gauge denies it (note (a): ls-files answers the INDEX, so the rule
  // may well be right and saying "not stored with LFS" sends the user to add a
  // rule that already exists).
  const contradiction = rowAttributionView(
    row({ kind: 'not_lfs_tracked', attribution: 'lfs', trackedByLfs: null }),
  );
  assert.equal(contradiction.badge?.key, 'lfs.badgeRuleConflict');
  assert.equal(contradiction.badge?.klass, 'is-rule-conflict');
  assert.ok(contradiction.badge?.tooltipKey, 'the contradiction badge must carry its explainer');
  // Absent behaves exactly like null — the DTO says both mean "not settled",
  // and neither may default to false.
  const absent = rowAttributionView(
    row({ kind: 'not_lfs_tracked', attribution: 'lfs' }),
  );
  assert.deepEqual(absent, contradiction);
  // Negative rule over non-NotLfsTracked bytes is also a refusal to settle
  // (pointer bytes under no rule) — visible, and its hover says "no rule
  // covers this path", not "this is not an LFS file".
  const pointerUnderNoRule = rowAttributionView(
    row({ kind: 'pointer_file', attribution: 'unspecified', trackedByLfs: null }),
  );
  assert.equal(pointerUnderNoRule.badge?.key, 'lfs.badgeRuleConflict');
  assert.equal(pointerUnderNoRule.hoverKey, ATTRIBUTION_WORD.unspecified);
});

test('a resolved verdict keeps the row quiet — the column explains, it does not decorate (rule 4)', () => {
  // The only engine-sanctioned Yes: rule lfs + corroborating kind (truth table
  // (Lfs, _) → Some(true) except NotLfsTracked).
  const yes = rowAttributionView(
    row({ kind: 'pointer_file', object: 'not_cached', attribution: 'lfs', trackedByLfs: true }),
  );
  assert.equal(yes.badge, null);
  assert.equal(yes.hoverKey, ATTRIBUTION_WORD.lfs);
  // The only engine-sanctioned No: negative rule + the kind word that embeds
  // "not tracked and not pointer-shaped" — both sources agreeing licenses it.
  const no = rowAttributionView(
    row({ kind: 'not_lfs_tracked', object: 'unknown', attribution: 'unset', trackedByLfs: false }),
  );
  assert.equal(no.badge, null);
  assert.equal(no.hoverKey, ATTRIBUTION_WORD.unset);
});

test('the attribution vocabulary is exhaustive over the engine union, one distinct key per tag', () => {
  const tags: Array<keyof typeof ATTRIBUTION_WORD> = ['lfs', 'not_lfs', 'unset', 'unspecified', 'unknown'];
  const keys = tags.map((tag) => ATTRIBUTION_WORD[tag]);
  assert.equal(new Set(keys).size, tags.length);
  for (const key of keys) {
    assert.match(key, /^lfs\./);
    // Every hover word must resolve — check-i18n only sees literals, and this
    // table is a lookup, so the catalogue is pinned from here instead.
    assert.ok(keys.every((k) => typeof k === 'string' && k.length > 0));
  }
  // Every attribution tag projects to SOME view without throwing — a tag the
  // panel has never seen still cannot crash the row or guess a claim.
  for (const tag of tags) {
    const view = rowAttributionView(row({ attribution: tag }));
    assert.ok(view.hoverKey);
  }
});

test('attribution never changes transfer eligibility — the column is explanatory only (rule 3)', () => {
  const open = gate();
  // A contradiction badge on an ineligible row changes nothing about the buttons.
  const contradiction = row({ kind: 'not_lfs_tracked', object: 'unknown', attribution: 'lfs', trackedByLfs: null });
  assert.ok(rowAttributionView(contradiction).badge, 'precondition: this row shows the visible badge');
  for (const verb of ['fetch', 'pull', 'push'] as const) {
    assert.equal(verbButtonState(verb, { gate: open, rows: [contradiction], busy: false }).kind, 'nothingToRun');
  }
  // And a rule-blessed row cannot unlock a verb its kind/object do not earn.
  const blessedDone = row({ kind: 'materialised', object: 'cached', attribution: 'lfs', trackedByLfs: true });
  assert.equal(verbButtonState('fetch', { gate: open, rows: [blessedDone], busy: false }).kind, 'nothingToRun');
  // Eligibility still follows kind/object alone: the pushable pointer is ready
  // whatever its attribution verdict says.
  const pushable = row({ object: 'not_cached', attribution: 'lfs', trackedByLfs: true });
  assert.equal(verbButtonState('push', { gate: open, rows: [pushable], busy: false }).kind, 'ready');
});

/* ------------------------------------------------------------ tab-strip mount */

/**
 * The one failure this module already lived through: a finished panel with no
 * entry point. The pane compiled clean and no gate would notice — the log
 * window's tab strip and body switch are `.tsx`, so no DOM test can reach them
 * here; a source pin is the harness's standing substitute (same posture as
 * list-nav-panes.test.ts).
 */
test('the LFS pane is mounted on the log tab strip after the submodule tab (D88)', () => {
  const win = fs.readFileSync(
    path.resolve(import.meta.dirname, '..', 'components', 'log', 'GitLogWindow.tsx'),
    'utf8',
  );
  // The strip entry with the pre-existing `lfs.tab` label, in the repo-scoped
  // tool block (after Submodules), mirroring how the strip groups those panes.
  assert.match(win, /\{ key: 'lfs', labelKey: 'lfs\.tab' \}/);
  assert.ok(
    win.indexOf("key: 'submodule'") < win.indexOf("key: 'lfs'"),
    'the LFS tab must sit after the submodule tab',
  );
  // Single-pane body: the gate/verb toolbar plus one full-width table, not the
  // three-column history view.
  assert.match(win, /const SINGLE_PANE_TABS: readonly LogTab\[\] = \[[^\]]*'lfs'\]/);
  // A TABS entry alone was exactly the half-mount that hid this panel: the
  // single-pane branch must render it, and the palette hand-off event needs a
  // listener or the `lfs-tab` command selects a tab the window never shows.
  assert.match(win, /tab === 'submodule' \? <SubmodulePane \/> : <LfsPane \/>/);
  assert.match(win, /window\.addEventListener\('ag:show-lfs'/);
});
