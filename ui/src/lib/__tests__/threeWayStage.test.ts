/**
 * Unit tests for the 3-way staging decision model (DESIGN.md 2.11.2, 2.9.1 进阶).
 *
 * These assert against the failures that would silently write the wrong index — not
 * against layout. The dialog itself cannot be checked here (no DOM tooling in this
 * project), which is exactly why the mapping from "what the middle column shows" to
 * "what Stage sends" lives in a pure module:
 * - a pane renderer and a payload builder that could each derive the side from the
 *   region shape independently, and drift (the `both_changed` case is the trap: its
 *   middle pane shows the *staged* text, not "both");
 * - a positional choice vector built from the override map's insertion order instead of
 *   the region order, which is the one corruption the engine's region-count check cannot
 *   see — it stages lines the user never looked at;
 * - a "N regions will be staged" count that disagrees with what the click writes;
 * - a `null` ending (side has no lines) conflated with "no trailing newline".
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import {
  buildDraft,
  choiceOf,
  contributes,
  defaultChoice,
  endingState,
  isDirty,
  isEditable,
  middleText,
  overrideFor,
  overridesOf,
  pristineEdits,
  sameLines,
  textareaValue,
  visibleRegions,
  withChoice,
  withDraft,
  withReset,
} from '../threeWayStage';
import type {
  ThreeWayAlignmentDto,
  ThreeWayChoiceDto,
  ThreeWayRegionDto,
} from '../../api/types';

/**
 * One region, spelled the way the wire spells it. `initialMiddle` mirrors the engine's
 * `initial_middle` arms (`threeway.rs`) so a fixture cannot state a pairing the engine
 * would never send.
 */
function region(
  index: number,
  kind: ThreeWayRegionDto['kind'],
  sides: { base?: string[]; staged?: string[]; local?: string[] } = {},
): ThreeWayRegionDto {
  const staged = sides.staged ?? [];
  const initialMiddle =
    kind === 'changed_local'
      ? { type: 'take_local' }
      : kind === 'both_changed'
        ? { type: 'provide', version: 'staged', lines: staged }
        : { type: 'keep_staged' };
  return {
    index,
    kind,
    base: sides.base ?? [],
    staged,
    local: sides.local ?? [],
    initialMiddle: initialMiddle as ThreeWayRegionDto['initialMiddle'],
  };
}

function alignment(...regions: ThreeWayRegionDto[]): ThreeWayAlignmentDto {
  return {
    regions,
    endings: { base: true, staged: true, local: true },
    actionable: regions.filter((r) => r.kind !== 'stable').length,
  };
}

/** An override map that cannot collide with region order: keys inserted last-to-first. */
function overrides(entries: [number, ThreeWayChoiceDto][]): Map<number, ThreeWayChoiceDto> {
  return new Map(entries);
}

test('an untouched region defaults to the side the engine starts the middle column on', () => {
  // Read off `initialMiddle`, so the fixture's own statement of the start is what is
  // honoured. A `kind` switch in the module would pass these and still drift the day the
  // engine initialises a kind from something else.
  assert.deepEqual(defaultChoice(region(0, 'changed_local', { staged: ['a'], local: ['b'] })), { type: 'take_local' });
  for (const kind of ['stable', 'changed_staged', 'both_same'] as const) {
    assert.deepEqual(defaultChoice(region(0, kind, { staged: ['a'], local: ['b'] })), { type: 'keep_staged' }, kind);
  }
});

test('a provided start degrades to the side reference it names', () => {
  const stagedStart = region(0, 'both_changed', { base: ['x'], staged: ['ours'], local: ['theirs'] });
  // `Provide { version: staged }` is a side reference in disguise: naming `keep_staged`
  // keeps it a reference, so the write reads the index again rather than shipping bytes
  // this dialog captured on open.
  assert.deepEqual(defaultChoice(stagedStart), { type: 'keep_staged' });
  assert.deepEqual(
    defaultChoice({
      ...stagedStart,
      initialMiddle: { type: 'provide', version: 'base', lines: ['ancestor'] },
    }),
    { type: 'edit', text: ['ancestor'] },
    'the ancestor has no side reference to point at, so its text must go back as an edit',
  );
});

test('both_changed shows the staged text, never a merge of both', () => {
  const both = region(0, 'both_changed', { base: ['x'], staged: ['ours'], local: ['theirs'] });
  assert.deepEqual(middleText(both, new Map()), ['ours']);
  // If the pane showed "ours + theirs" while the write sent only ours, the user would
  // stage half of what they read. Both answers come from `choiceOf`, so they cannot.
  // An untouched `both_changed` is already staged, so on its own it is nothing to write:
  // the second region exists to make this one's wire shape observable.
  const draft = buildDraft(alignment(both, region(1, 'changed_local', { staged: ['a'], local: ['b'] })), new Map());
  assert.equal(draft.pending, 1);
  assert.deepEqual(draft.choices?.[0], { type: 'keep_staged' });
});

test('the pane renders exactly the decision the payload carries', () => {
  const a = alignment(region(0, 'both_changed', { base: ['x'], staged: ['ours'], local: ['theirs'] }));
  const r = a.regions[0];
  const cases: [ThreeWayChoiceDto, string[]][] = [
    [{ type: 'keep_staged' }, ['ours']],
    [{ type: 'take_local' }, ['theirs']],
    [{ type: 'edit', text: ['ours', 'theirs'] }, ['ours', 'theirs']],
  ];
  for (const [choice, expected] of cases) {
    const map = overrides([[0, choice]]);
    assert.deepEqual(choiceOf(r, map), choice);
    assert.deepEqual(middleText(r, map), expected, `pane text must equal the ${choice.type} decision's bytes`);
  }
});

test('stable and both_same are not editable, the rest are', () => {
  assert.equal(isEditable(region(0, 'stable')), false);
  // `both_same` changed on both sides to the same thing: a text box there implies a
  // choice that does not exist.
  assert.equal(isEditable(region(0, 'both_same', { staged: ['s'], local: ['s'] })), false);
  assert.equal(isEditable(region(0, 'changed_staged', { staged: ['s'], local: ['s'] })), true);
  assert.equal(isEditable(region(0, 'changed_local', { staged: ['s'], local: ['l'] })), true);
  assert.equal(isEditable(region(0, 'both_changed', { staged: ['s'], local: ['l'] })), true);
});

test('only a decision that moves the index is counted', () => {
  const localChanged = region(0, 'changed_local', { staged: [], local: ['l'] });
  assert.equal(contributes(localChanged, { type: 'keep_staged' }), false, 'keep_staged never moves the index');
  assert.equal(contributes(localChanged, { type: 'take_local' }), true);
  const already = region(0, 'changed_staged', { staged: ['s'], local: ['s'] });
  assert.equal(
    contributes(already, { type: 'take_local' }),
    false,
    'taking a side the index already holds decided something that changed nothing',
  );
  assert.equal(contributes(already, { type: 'edit', text: ['s'] }), false, 'typing back the staged text is not a change');
  assert.equal(contributes(already, { type: 'edit', text: ['s', 'x'] }), true);
});

test('an untouched draft sends the defaults in region order', () => {
  const a = alignment(
    region(0, 'stable', { staged: ['a'], local: ['a'] }),
    region(1, 'changed_staged', { staged: ['ours'], local: ['ours'] }),
    region(2, 'changed_local', { staged: [], local: ['local'] }),
  );
  const draft = buildDraft(a, new Map());
  assert.deepEqual(draft.choices, [{ type: 'keep_staged' }, { type: 'keep_staged' }, { type: 'take_local' }]);
  assert.equal(draft.pending, 1, 'only the region that switches to the worktree text moves the index');
});

test('the vector follows region order, not the order the user clicked', () => {
  const a = alignment(
    region(0, 'changed_staged', { staged: ['a'], local: ['a'] }),
    region(1, 'changed_local', { staged: ['b'], local: ['B'] }),
    region(2, 'both_changed', { staged: ['c'], local: ['C'] }),
  );
  // Insertion order 2 → 0 → 1: a vector built from `overrides.entries()` would put the
  // region-2 decision first. The engine indexes positionally and the length matches, so
  // nothing downstream could catch it.
  const draft = buildDraft(
    a,
    overrides([
      [2, { type: 'take_local' }],
      [0, { type: 'edit', text: ['A'] }],
      [1, { type: 'keep_staged' }],
    ]),
  );
  assert.deepEqual(draft.choices, [
    { type: 'edit', text: ['A'] },
    { type: 'keep_staged' },
    { type: 'take_local' },
  ]);
});

test('nothing pending means no write, not a no-op write', () => {
  const a = alignment(
    region(0, 'stable', { staged: ['a'], local: ['a'] }),
    region(1, 'both_same', { staged: ['s'], local: ['s'] }),
  );
  const draft = buildDraft(a, new Map());
  assert.equal(draft.choices, null);
  assert.equal(draft.pending, 0);
});

test('an edit is sent verbatim and counted once', () => {
  const a = alignment(region(0, 'both_changed', { base: ['x'], staged: ['ours'], local: ['theirs'] }));
  const draft = buildDraft(a, overrides([[0, { type: 'edit', text: ['ours', 'theirs'] }]]));
  assert.deepEqual(draft.choices, [{ type: 'edit', text: ['ours', 'theirs'] }]);
  assert.equal(draft.pending, 1);
});

test('an emptied region is a real edit, not an absent one', () => {
  const a = alignment(region(0, 'changed_staged', { staged: ['a', 'b'], local: ['a'] }));
  const draft = buildDraft(a, overrides([[0, { type: 'edit', text: [] }]]));
  assert.deepEqual(draft.choices, [{ type: 'edit', text: [] }]);
  assert.equal(draft.pending, 1, 'deleting the last line of a region is the point of the tool');
});

test('an override map keyed past the partition cannot address a region', () => {
  const a = alignment(region(0, 'stable'), region(1, 'changed_local', { staged: ['s'], local: ['l'] }));
  const draft = buildDraft(a, overrides([[9, { type: 'edit', text: ['ignored'] }]]));
  assert.equal(draft.choices?.length, 2, 'the vector is as long as the partition, whatever the map claims');
  assert.deepEqual(draft.choices?.[1], { type: 'take_local' });
});

test('the trailing-newline fact has three answers', () => {
  assert.equal(endingState(true), 'present');
  assert.equal(endingState(false), 'missing');
  // `null` is "this side has no lines", which is not the same claim as "no newline".
  assert.equal(endingState(null), 'absent');
});

test('unchanged regions are hidden by default and match the engine count', () => {
  const a = alignment(
    region(0, 'stable', { staged: ['a'], local: ['a'] }),
    region(1, 'both_changed', { staged: ['s'], local: ['l'] }),
    region(2, 'stable', { staged: ['b'], local: ['b'] }),
    region(3, 'changed_local', { staged: [], local: ['c'] }),
  );
  assert.deepEqual(
    visibleRegions(a, false).map((r) => r.index),
    [1, 3],
  );
  assert.equal(visibleRegions(a, false).length, a.actionable, 'the toolbar count must match both modes');
  assert.equal(visibleRegions(a, true).length, a.regions.length);
});

test('line comparison is by content, never by identity', () => {
  assert.ok(sameLines(['a', 'b'], ['a', 'b']));
  assert.ok(!sameLines(['a'], ['a', '']));
  assert.ok(!sameLines(['a', 'b'], ['b', 'a']));
});

/* ---------------------------------------------------------------------------
 * The gesture reducers: the dialog's whole state machine is these five calls, so
 * the precedence they encode is asserted here rather than trusted to a click.
 * ------------------------------------------------------------------------- */

test('the last gesture wins, by construction rather than by a rule', () => {
  const both = region(0, 'both_changed', { base: ['x'], staged: ['ours'], local: ['theirs'] });
  let edits = withDraft(both, pristineEdits, 'typed');
  assert.equal(textareaValue(both, edits), 'typed');
  // Pressing a side button after typing replaces the buffer: the click is the newer
  // intention, and leaving the buffer in place would render text the user just rejected.
  edits = withChoice(both, edits, { type: 'take_local' });
  assert.equal(textareaValue(both, edits), 'theirs');
  assert.equal(edits.drafts.size, 0, 'a retired buffer must not resurface on the next keystroke');
  // And the other way round: typing after a press keeps the caret stable.
  edits = withDraft(both, edits, 'theirs+');
  assert.equal(textareaValue(both, edits), 'theirs+');
  assert.equal(edits.choices.size, 0);
});

test('a press that matches the engine start is not a change', () => {
  const local = region(0, 'changed_local', { staged: ['a'], local: ['b'] });
  // `changed_local` already starts on the local side, so clicking 采用本地 decided
  // nothing. Recording it would make an untouched file look dirty and ask a discard
  // question about work the user did not do.
  const edits = withChoice(local, pristineEdits, { type: 'take_local' });
  assert.equal(isDirty(edits), false);
  assert.equal(overridesOf(alignment(local), edits).size, 0);
  const other = withChoice(local, pristineEdits, { type: 'keep_staged' });
  assert.equal(isDirty(other), true);
});

test('retyping the starting text clears the override, not just the difference', () => {
  const local = region(0, 'changed_local', { staged: ['a'], local: ['b'] });
  let edits = withDraft(local, pristineEdits, 'changed');
  assert.equal(isDirty(edits), true);
  edits = withDraft(local, edits, 'b');
  // Same bytes on the wire either way, but keeping the override would send an `edit`
  // where the engine's own `take_local` side reference is the honest answer: the write
  // then stages what the worktree holds *now*, not what it held when this opened.
  assert.equal(overrideFor(local, edits), undefined);
  // Not an `edit` of the text that happened to be typed at that moment: the untouched
  // default is the `take_local` *side reference*, so the write stages what the worktree
  // holds when the write runs. (`pending` is 1 here and not 0 because a `changed_local`
  // region really does move the index — the engine's `applied` counter says the same.)
  const draft = buildDraft(alignment(local), overridesOf(alignment(local), edits));
  assert.deepEqual(draft.choices, [{ type: 'take_local' }]);
  assert.equal(textareaValue(local, edits), 'b', 'the typed buffer still drives the pane');
});

test('reset returns one region to exactly what the engine handed over', () => {
  const a = region(0, 'both_changed', { staged: ['ours'], local: ['theirs'] });
  const b = region(1, 'both_changed', { staged: ['ours2'], local: ['theirs2'] });
  let edits = withChoice(a, pristineEdits, { type: 'take_local' });
  edits = withDraft(b, edits, 'typed');
  edits = withReset(a, edits);
  assert.equal(textareaValue(a, edits), 'ours');
  assert.equal(isDirty(edits), true, 'the other region keeps its gesture');
  assert.equal(buildDraft(alignment(a, b), overridesOf(alignment(a, b), edits)).pending, 1);
});

test('the draft walks regions, so a map keyed by click order cannot mis-address', () => {
  const a = alignment(
    region(0, 'changed_local', { staged: ['a0'], local: ['b0'] }),
    region(1, 'changed_local', { staged: ['a1'], local: ['b1'] }),
  );
  // The user touched the second region first: the map's own order is [1], and a draft
  // built from that order would send one choice at position 0, i.e. stage the wrong
  // region while still matching the engine's length check.
  const edits = withChoice(a.regions[1], pristineEdits, { type: 'keep_staged' });
  const draft = buildDraft(a, overridesOf(a, edits));
  assert.deepEqual(draft.choices, [{ type: 'take_local' }, { type: 'keep_staged' }]);
  assert.equal(draft.pending, 1);
});
