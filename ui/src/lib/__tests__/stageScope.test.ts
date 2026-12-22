/**
 * Unit tests for the diff-scope capability table (lib/stageScope.ts,
 * DESIGN.md 2.9.1) and the copy it points at.
 *
 * What each assertion falsifies:
 * - the per-scope tables fail if a capability flips without the engine change
 *   that would justify it (e.g. `hunkWritable` on a commit tab would offer a hunk
 *   write whose projection is not the pair on screen);
 * - the invariant tests fail if a scope ever claims a line gutter it cannot
 *   write, or an include column feeding a hunk write it does not offer;
 * - the label tests fail if a read-only scope's menu item starts reading
 *   "Stage Lines" — the exact bug lineActionLabel's fallback exists to stop;
 * - the catalog tests fail if STAGE_DIRECTION_COPY points at a key that was
 *   renamed in code but not in one locale: a literal-key scan (check-i18n)
 *   cannot see through `COPY[direction].toolbarKey`, so these tests close the
 *   hole the indirection opens, in BOTH locales.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import type { DiffBaseline } from '../../api/types';
import {
  HUNK_WRITE_UNSUPPORTED_SCOPE,
  LINE_ACTION_UNAVAILABLE_KEY,
  STAGE_DIRECTION_COPY,
  lineActionLabel,
  revertHunkHintKey,
  revertHunkHintKeyForNonText,
  stageScope,
  type StageScope,
} from '../stageScope';
import { diff_en, diff_zh } from '../../i18n/locales/diff';
import { context_en, context_zh } from '../../i18n/locales/context';

const scopeAxes = (scope: StageScope) => ({
  direction: scope.direction,
  lineWritable: scope.lineWritable,
  includable: scope.includable,
  blameable: scope.blameable,
  // Both hunk axes: `hunkWritable` is the scope fact (the pair on screen is the
  // pair a hunk write projects) and `hunkStagable` is that AND a direction. The
  // staged tab is where they were meant to differ in intent and today coincide in
  // value — pinned per-arm below so a change to either is a deliberate edit.
  hunkWritable: scope.hunkWritable,
  hunkStagable: scope.hunkStagable,
  // D101's other half: a hunk-granular write against the WORKING FILE. True only
  // where the pair on screen is HEAD↔worktree, so it is pinned beside
  // `hunkStagable` rather than in its own helper — the two are the axes a reader
  // must compare to see that 「还原此 Hunk」 and 「暂存这些块」 are different questions.
  hunkRevertable: scope.hunkRevertable,
  threeWayStagable: scope.threeWayStagable,
  editable: scope.editable,
});

test('worktree scope: the full staging surface (direction stage, everything on)', () => {
  assert.deepEqual(scopeAxes(stageScope('worktree')), {
    direction: 'stage',
    lineWritable: true,
    includable: true,
    blameable: true,
    hunkWritable: true,
    hunkStagable: true,
    // HEAD↔worktree is exactly the pair the revert rediffs, so this is the one
    // scope where the row is live (DESIGN.md D101).
    hunkRevertable: true,
    threeWayStagable: true,
    editable: true,
  });
});

test('staged scope: unstage writes at both grains, no blame, not editable in place', () => {
  assert.deepEqual(scopeAxes(stageScope('staged')), {
    direction: 'unstage',
    lineWritable: true,
    // The include column returns with the staged-side hunk command: exclusions
    // are `unstageHunks`' operand, so a checkbox column beside a write that
    // ignores it is exactly what is now gone.
    includable: true,
    blameable: false,
    // The staged diff IS the HEAD-vs-index pair `unstageHunks` projects — the
    // mirror of the worktree arm in the opposite direction.
    hunkWritable: true,
    hunkStagable: true,
    // False while hunkStagable is true: the numbers on screen are HEAD↔index, and
    // a revert writes into the working file. That mismatch is why the row is
    // disabled here with its own exit sentence rather than dispatched.
    hunkRevertable: false,
    threeWayStagable: true,
    // False while lineWritable is true — the axis pair that proves they are not
    // the same question: an index selection is a legitimate write operand, but
    // its bytes are the index's, and writing them over the worktree file would
    // overwrite newer content with older.
    editable: false,
  });
});

test('commit scope: read-only viewer, but blame and include-as-reading-aid stay', () => {
  assert.deepEqual(scopeAxes(stageScope('commit')), {
    direction: null,
    lineWritable: false,
    includable: true,
    blameable: true,
    hunkWritable: false,
    hunkStagable: false,
    // A commit tab compares two commits: no working-tree bytes on either side, so
    // there is nothing for a revert to write back.
    hunkRevertable: false,
    threeWayStagable: false,
    editable: false,
  });
});

test('stash scope: read-only, no blame (stash authorship would answer for other content)', () => {
  assert.deepEqual(scopeAxes(stageScope('stash')), {
    direction: null,
    lineWritable: false,
    includable: true,
    blameable: false,
    hunkWritable: false,
    hunkStagable: false,
    hunkRevertable: false,
    threeWayStagable: false,
    editable: false,
  });
});

test('the baseline argument only re-aims the worktree scope; every other kind is its kind', () => {
  // A baseline passed to 'staged'/'commit'/'stash' must change nothing — those
  // variants name their own comparison, and a caller that believed otherwise
  // would think it had re-aimed a tab the store will not re-aim.
  const baselines: DiffBaseline[] = [
    { type: 'head' },
    { type: 'index' },
    { type: 'revspec', spec: 'refs/tags/v1' },
  ];
  for (const kind of ['worktree', 'staged', 'commit', 'stash'] as const) {
    for (const baseline of baselines) {
      if (kind === 'worktree' && baseline.type !== 'head') continue;
      assert.deepEqual(scopeAxes(stageScope(kind, baseline)), scopeAxes(stageScope(kind)), `${kind} + ${baseline.type}`);
    }
  }
});

test('a HEAD baseline is the no-baseline worktree scope, not a new scope', () => {
  // {type:'head'} is what DEFAULT_BASELINE requests and what the engine reports
  // back for an un-aimed read: it must keep the full staging surface, or the
  // first refresh of every new tab would hide the controls it just showed.
  assert.deepEqual(scopeAxes(stageScope('worktree', { type: 'head' })), scopeAxes(stageScope('worktree')));
});

test('worktree at the index baseline: read-only viewer asserted against a literal', () => {
  // Deliberately a literal rather than a comparison with stageScope('stash'):
  // the two scopes are independent facts that coincide today, and equating them
  // here would silently move this scope the day the stash arm changes.
  assert.deepEqual(scopeAxes(stageScope('worktree', { type: 'index' })), {
    direction: null,
    lineWritable: false,
    includable: true,
    blameable: true,
    hunkWritable: false,
    hunkStagable: false,
    // Re-aiming the LEFT column kills the revert even though the RIGHT column is
    // still the working file: the engine's line ranges are HEAD-side, and the
    // numbers the user pointed at are tag↔worktree. `offBaseline` is what turns
    // that into the one-sentence fix on this tab's own header.
    hunkRevertable: false,
    threeWayStagable: false,
    // true while direction is null: the tab stages nothing yet its right column is
    // the working-tree file, so 「顺手改掉这一行」 stays available. This is the whole
    // reason `editable` is its own axis instead of `direction !== null`.
    editable: true,
  });
});

test('worktree at a revspec baseline: read-only viewer asserted against a literal', () => {
  assert.deepEqual(scopeAxes(stageScope('worktree', { type: 'revspec', spec: 'refs/tags/v1' })), {
    direction: null,
    lineWritable: false,
    includable: true,
    blameable: true,
    hunkWritable: false,
    hunkStagable: false,
    hunkRevertable: false,
    threeWayStagable: false,
    editable: true,
  });
});

test('index and revspec baselines agree with each other on every write axis', () => {
  // Both non-HEAD arms are "the engine's staging walk does not see this
  // comparison", so their write axes must move together; one drifting alone
  // means someone offered a write on a baseline that cannot carry it.
  const index = stageScope('worktree', { type: 'index' });
  const revspec = stageScope('worktree', { type: 'revspec', spec: 'v2.9.0' });
  for (const axis of [
    'direction',
    'lineWritable',
    'hunkWritable',
    'hunkStagable',
    'hunkRevertable',
    'threeWayStagable',
  ] as const) {
    assert.deepEqual(revspec[axis], index[axis], axis);
  }
});

test('offBaseline names exactly the re-aimed worktree tab', () => {
  // `scopeAxes` deliberately omits this axis (it exists to compare the six shared
  // capabilities), so the field needs its own assertions. Absent rather than
  // false everywhere else is the contract: a component that reads it to choose
  // between two explanations must not have to distinguish "false" from "not this
  // kind of tab", and a `false` on the commit arm would claim the commit tab is a
  // worktree tab that happens to be aimed somewhere else — which is exactly the
  // wrong explanation the two sentences exist to keep apart.
  assert.equal(stageScope('worktree').offBaseline, undefined);
  assert.equal(stageScope('worktree', { type: 'head' }).offBaseline, undefined);
  assert.equal(stageScope('worktree', { type: 'index' }).offBaseline, true);
  assert.equal(stageScope('worktree', { type: 'revspec', spec: 'refs/tags/v1' }).offBaseline, true);
  for (const kind of ['staged', 'commit', 'stash'] as const) {
    assert.equal(stageScope(kind).offBaseline, undefined, kind);
    // Including the call a store-shaped caller might make by accident.
    assert.equal(stageScope(kind, { type: 'revspec', spec: 'v1' }).offBaseline, undefined, `${kind} + revspec`);
  }
});

test('every non-HEAD worktree baseline shares ONE frozen scope object', () => {
  // Identity, not equality: `stageScope` is called from render bodies and memo
  // deps, so a fresh literal per call would make every downstream comparison fail
  // on each keystroke elsewhere in the shell.
  const index = stageScope('worktree', { type: 'index' });
  assert.equal(stageScope('worktree', { type: 'index' }), index);
  assert.equal(stageScope('worktree', { type: 'revspec', spec: 'refs/tags/v1' }), index);
  assert.equal(Object.isFrozen(index), true);
  // And the HEAD arms keep a scope of their own: freezing the off-baseline object
  // must not accidentally make the writable scope a shared constant someone could
  // mutate for every tab.
  assert.notEqual(stageScope('worktree'), index);
});

test('blame stays true on the worktree scope at every baseline', () => {
  // The engine answers EVERY baseline with to = None — the right column is the
  // worktree file whichever baseline is on the left, and blame cells are keyed
  // by worktree line number (lib/blame.ts) — so a future caller that expects
  // this to flip on a re-aim would be wrong, and this is where that says so.
  for (const baseline of [
    undefined,
    { type: 'head' },
    { type: 'index' },
    { type: 'revspec', spec: 'refs/tags/v1' },
  ] satisfies (DiffBaseline | undefined)[]) {
    assert.equal(
      stageScope('worktree', baseline).blameable,
      true,
      `right column is the worktree file at baseline ${baseline?.type ?? 'default'} — blame annotates that side`,
    );
  }
});

test('the file is editable exactly when the tab shows the working-tree file', () => {
  // The rule the axis encodes: the save lane writes the working-tree file by path
  // (ports::GitWrite::save_worktree_file_body), so an edit is offered on a tab
  // whose right column IS that file — which is every worktree tab, at any
  // baseline, and no other tab. Pinned as a rule over all four kinds rather than
  // per-arm literals because the per-arm literals above can each be flipped alone;
  // this catches a new scope that forgets the field's basis.
  for (const kind of ['worktree', 'staged', 'commit', 'stash'] as const) {
    assert.equal(stageScope(kind).editable, kind === 'worktree', kind);
  }
  // And the baseline must not change it: the re-aim moves the LEFT column, while
  // blame's own test proves the right column stays the worktree file.
  for (const baseline of [
    { type: 'head' },
    { type: 'index' },
    { type: 'revspec', spec: 'refs/tags/v1' },
  ] satisfies DiffBaseline[]) {
    assert.equal(
      stageScope('worktree', baseline).editable,
      true,
      `right column is the worktree file at baseline ${baseline.type}`,
    );
  }
});

test('the 3-way editor is offered exactly on the scopes that write the index', () => {
  // Both axes agree today, and pinning the agreement is what catches the day one
  // of them moves alone: a scope that writes the index but hides the editor is a
  // missing entry point, and one that hides the write while offering an editable
  // middle column is a lie.
  for (const kind of ['worktree', 'staged', 'commit', 'stash'] as const) {
    const scope = stageScope(kind);
    assert.equal(scope.threeWayStagable, scope.direction !== null, kind);
  }
});

test('no scope offers a line gutter it cannot write', () => {
  for (const kind of ['worktree', 'staged', 'commit', 'stash'] as const) {
    const scope = stageScope(kind);
    assert.equal(scope.lineWritable, scope.direction !== null, kind);
  }
});

test('no scope renders exclusions for a hunk write it does not offer', () => {
  for (const kind of ['worktree', 'staged', 'commit', 'stash'] as const) {
    const scope = stageScope(kind);
    // The one hard rule: exclusions are the hunk write's operand, so a scope that
    // offers the write must render the column. The converse is deliberately NOT
    // pinned — a read-only scope may keep it as a reading aid (nothing can be
    // misled by it) or drop it, which is why `includable` is its own axis and not
    // `hunkWritable`.
    if (scope.hunkStagable) assert.equal(scope.includable, true, kind);
    // Both writable scopes are true here, which is the change that made the older
    // assertion (`direction !== null && !hunkStagable ⇒ includable false`) dead: it
    // existed to hide a column nobody consumed on the staged tab, and now someone
    // consumes it.
    if (scope.hunkWritable) assert.equal(scope.includable, true, kind);
  }
});

test('hunkStagable is exactly hunkWritable AND a direction', () => {
  // The derived axis is what stops a future read-only-over-HEAD scope (the
  // obvious candidate: 2.9.5 adopting a commit tab's hunks into the index) from
  // presenting 「暂存这些块」 with no command to dispatch. Pinning the formula over
  // every arm is cheaper than trusting the helper's comment.
  for (const scope of [
    stageScope('worktree'),
    stageScope('worktree', { type: 'index' }),
    stageScope('staged'),
    stageScope('commit'),
    stageScope('stash'),
  ]) {
    assert.equal(scope.hunkStagable, scope.hunkWritable && scope.direction !== null);
  }
  // And the two writable scopes differ in direction, which is what makes them two
  // commands rather than one command with a checkbox.
  assert.equal(stageScope('worktree').direction, 'stage');
  assert.equal(stageScope('staged').direction, 'unstage');
});

test('both index-writing scopes offer hunks, in opposite directions', () => {
  // Replaces the older 「only the worktree scope stages hunks」: the engine grew
  // `unstageHunks` (core/src/app/session.rs), so the claim was false on disk and
  // the code it pinned was dispatching a hardcoded stage command off a staged
  // tab's HEAD-vs-index indices. Both scopes are now true, each with its own
  // direction — which is the whole reason the toolbar, palette row and split
  // menu read STAGE_DIRECTION_COPY instead of a single key.
  for (const kind of ['worktree', 'staged'] as const) {
    assert.equal(stageScope(kind).hunkStagable, true, kind);
  }
  for (const kind of ['commit', 'stash'] as const) {
    assert.equal(stageScope(kind).hunkStagable, false, kind);
  }
  // The re-aimed worktree tab is the third answer: it shows the working tree, but
  // against a left column neither hunk write projects.
  assert.equal(stageScope('worktree', { type: 'revspec', spec: 'v1' }).hunkStagable, false);
});

test('lineActionLabel names the direction when there is one', () => {
  const label = (key: string) => `‹${key}›`;
  assert.equal(lineActionLabel(stageScope('worktree'), label), '‹diff.stageLines›');
  assert.equal(lineActionLabel(stageScope('staged'), label), '‹context.lineMenuUnstageLines›');
});

test('lineActionLabel falls back to the reason when the scope writes nothing', () => {
  const label = (key: string) => `‹${key}›`;
  for (const kind of ['commit', 'stash'] as const) {
    assert.equal(lineActionLabel(stageScope(kind), label), '‹context.lineMenuWorktreeOnly›', kind);
  }
  // The constant and the resolved copy must be the same key (check-i18n
  // resolves the literal inside stageScope.ts, not this test's string).
  assert.equal(LINE_ACTION_UNAVAILABLE_KEY, 'context.lineMenuWorktreeOnly');
});

test('revertHunkHintKey is silent exactly where the row is live', () => {
  // D101 made the row real, so the hint table shrank to the refusals: a scope that
  // CAN revert answers `undefined` (a hint beside a live row would be a lie about
  // the row), and each remaining arm gets its own sentence because the exit differs.
  // The worktree-at-HEAD arm is the one that used to carry a two-step hint
  // (「先暂存再回滚」) while the row was disabled everywhere; keeping that string
  // would now grey out a row that runs, which is design-log round-34 ③ in the
  // opposite direction. `revertHunkExitStage` was deleted with it, so pinning
  // `undefined` here is also what stops a rename from resurrecting it.
  assert.equal(revertHunkHintKey(stageScope('worktree')), undefined);
  assert.equal(revertHunkHintKey(stageScope('worktree', { type: 'head' })), undefined);
  assert.equal(revertHunkHintKey(stageScope('staged')), 'context.revertHunkExitUnstage');
  assert.equal(revertHunkHintKey(stageScope('worktree', { type: 'index' })), 'context.revertHunkExitBaseline');
  assert.equal(revertHunkHintKey(stageScope('worktree', { type: 'revspec', spec: 'v1' })), 'context.revertHunkExitBaseline');
  assert.equal(revertHunkHintKey(stageScope('commit')), 'context.revertHunkHint');
  assert.equal(revertHunkHintKey(stageScope('stash')), 'context.revertHunkHint');
  // The one invariant the arms are built from: a hint exists exactly when the row
  // cannot run. A scope that grew `hunkRevertable` without this being updated would
  // show a disabled-looking explanation beside a clickable row.
  for (const scope of [
    stageScope('worktree'),
    stageScope('worktree', { type: 'index' }),
    stageScope('staged'),
    stageScope('commit'),
    stageScope('stash'),
  ]) {
    assert.equal(revertHunkHintKey(scope) === undefined, scope.hunkRevertable);
  }
});

test('revertHunkHintKeyForNonText keeps only the advice a binary can follow', () => {
  // The file-level menu (diffMenus.ts) renders this row on image / binary /
  // oversized / absent tabs, where there are no change blocks at all. The scope arm
  // that survives the content type is the commit/stash one, because its exit is
  // File History 「取得此版本」 — a whole-file restore, identical work on a binary. The
  // other two arms both end in "…and revert this change block", which a non-text tab
  // cannot do, so repeating them would send the user one click into a dead end;
  // `undefined` lets the caller quote the engine's own refusal instead.
  assert.equal(revertHunkHintKeyForNonText(stageScope('commit')), 'context.revertHunkHint');
  assert.equal(revertHunkHintKeyForNonText(stageScope('stash')), 'context.revertHunkHint');
  // A live-revert scope has no scope-side reason to begin with — the content type is
  // the whole story there, which is the caller's `revert.binary` /
  // `revert.worktree_missing` fallback.
  assert.equal(revertHunkHintKeyForNonText(stageScope('worktree')), undefined);
  // The two arms whose sentences end in an un-followable instruction.
  assert.equal(revertHunkHintKeyForNonText(stageScope('staged')), undefined);
  assert.equal(revertHunkHintKeyForNonText(stageScope('worktree', { type: 'index' })), undefined);
  // And the invariant: whatever this returns is a strict subset of what the text menu
  // would say, never a different sentence for the same scope.
  for (const scope of [
    stageScope('worktree'),
    stageScope('worktree', { type: 'index' }),
    stageScope('staged'),
    stageScope('commit'),
    stageScope('stash'),
  ]) {
    const forText = revertHunkHintKey(scope);
    const forNonText = revertHunkHintKeyForNonText(scope);
    if (forNonText !== undefined) assert.equal(forNonText, forText);
  }
});

test('every STAGE_DIRECTION_COPY key exists in both locales and both namespaces resolve', () => {
  // Lookup is a switch, not a namespace-dot-locale keyed record: check-i18n
  // scans quoted key-shaped literals, and such dict keys would read as
  // missing translations.
  const catalogFor = (ns: string, locale: 'en' | 'zh'): Record<string, string> => {
    if (ns === 'diff') return locale === 'en' ? diff_en : diff_zh;
    if (ns === 'context') return locale === 'en' ? context_en : context_zh;
    throw new Error(`unknown namespace ${ns}`);
  };
  const resolve = (key: string) => {
    const [ns, leaf] = key.split('.');
    for (const locale of ['en', 'zh'] as const) {
      const catalog = catalogFor(ns, locale);
      // DoneKey renders through i18next plurals, so the stem's suffixed forms
      // are what the catalog actually stores.
      const present =
        leaf in catalog || `${leaf}_one` in catalog || `${leaf}_other` in catalog;
      assert.ok(present, `${key} missing from ${ns} ${locale}`);
    }
  };
  for (const direction of ['stage', 'unstage'] as const) {
    for (const key of Object.values(STAGE_DIRECTION_COPY[direction])) resolve(key);
  }
  resolve(LINE_ACTION_UNAVAILABLE_KEY);
  // The scope-level hunk refusal is a bare exported constant rather than a table
  // value, so the loop above cannot reach it and check-i18n only sees the literal
  // inside stageScope.ts where it is *used* — a rename there would pass both.
  resolve(HUNK_WRITE_UNSUPPORTED_SCOPE);
  assert.equal(HUNK_WRITE_UNSUPPORTED_SCOPE, 'diff.hunkWriteUnsupportedScope');
});

test('done keys interpolate {{count}} on the base key (no _one/_other forms)', () => {
  // The staging copy counts with `{{count}} line(s)` inside ONE form — the
  // same shape stageHunksDone uses — so i18next resolves the plain stem even
  // though a count is passed. If anyone pluralises these keys for real, the
  // base-key assertion here fails first and forces a catalog review.
  for (const direction of ['stage', 'unstage'] as const) {
    const stem = STAGE_DIRECTION_COPY[direction].doneKey.split('.')[1];
    for (const source of [diff_en, diff_zh] as Record<string, string>[]) {
      assert.ok(stem in source, `${stem} base form missing`);
      assert.match(source[stem], /\{\{count\}\}/, `${stem} must interpolate the count`);
    }
  }
});
