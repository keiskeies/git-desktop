/**
 * Unit guards for the console's ↑/↓ recall walk (`lib/consoleRecall.ts`).
 *
 * The behaviour under test is the one a user feels but a screenshot never shows:
 * whether ↓ from a recalled line gives back the command they were typing. The
 * previous inline implementation special-cased the draft position into "go to the
 * newest entry", so ↓ walked *older* and ↑ at the newest entry re-stamped the
 * typed line away. Both are arithmetic mistakes on a state with three meaningful
 * values (`-1`, `0`, `length-1`), which is exactly what a pure walker tests cheaply.
 *
 * Assertions are on the trio the caller needs — displayed `command`, next `index`,
 * preserved `draft` — never on internals, so the component can hold the state in
 * any shape it likes.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import {
  DRAFT_INDEX,
  INITIAL_RECALL,
  recallAfterRun,
  recallSequence,
  recallStep,
  type RecallState,
} from '../consoleRecall';

/** Press `older`/`newer` N times from `state`, returning the final outcome. */
function walk(
  state: RecallState,
  sequence: readonly string[],
  steps: ReadonlyArray<'older' | 'newer'>,
  typed: string,
) {
  let current: RecallState = state;
  let typedNow = typed;
  let last = recallStep(current, 'newer', sequence, typedNow);
  for (const step of steps) {
    last = recallStep(current, step, sequence, typedNow);
    current = { index: last.index, draft: last.draft };
    typedNow = last.command;
  }
  return { ...last, typedNow };
}

test('an empty console has nothing to recall and rewrites nothing', () => {
  for (const step of ['older', 'newer'] as const) {
    const outcome = recallStep(INITIAL_RECALL, step, [], 'git status');
    assert.equal(outcome.moved, false, `${step} on empty history must not claim a step`);
    assert.equal(outcome.command, 'git status', 'the typed line must survive untouched');
    assert.equal(outcome.index, DRAFT_INDEX);
  }
});

test('the first ↑ shows the newest run and captures the typed line', () => {
  const outcome = recallStep(INITIAL_RECALL, 'older', ['git log', 'git status'], 'git di');
  assert.deepEqual(
    { command: outcome.command, index: outcome.index, draft: outcome.draft, moved: outcome.moved },
    { command: 'git log', index: 0, draft: 'git di', moved: true },
  );
});

test('↓ from a recalled line cancels back to the draft, not to another entry', () => {
  // The regression this module exists for: ↓ used to land on the *newest* entry,
  // i.e. further back in time, so the half-typed command was simply lost.
  const recalled = recallStep(INITIAL_RECALL, 'older', ['git log', 'git status'], 'git di');
  const back = recallStep(
    { index: recalled.index, draft: recalled.draft },
    'newer',
    ['git log', 'git status'],
    recalled.command,
  );
  assert.equal(back.index, DRAFT_INDEX);
  assert.equal(back.command, 'git di', 'the abandoned text must come back verbatim');
  assert.equal(back.draft, 'git di', 'the draft survives so a second ↓ is a no-op');
  // At the bottom, ↓ stops instead of wrapping to the oldest run.
  const again = recallStep({ index: back.index, draft: back.draft }, 'newer', ['git log', 'git status'], back.command);
  assert.equal(again.moved, false);
  assert.equal(again.command, 'git di');
});

test('↑ walks to the oldest run and stops there', () => {
  const sequence = ['git push', 'git commit', 'git status'];
  const result = walk(INITIAL_RECALL, sequence, ['older', 'older', 'older', 'older'], 'typed');
  assert.equal(result.command, 'git status', 'the oldest of three is the third press');
  assert.equal(result.index, sequence.length - 1);
  // The fourth press must not clamp-and-repaint the same line: `moved: false` is
  // how the caller knows to leave the caret and selection alone.
  assert.equal(result.moved, false);
  assert.equal(result.typedNow, 'git status', 'a stopped walk keeps showing the oldest run');
});

test('a full round trip returns to the exact starting line', () => {
  const sequence = ['git push', 'git commit', 'git status'];
  const result = walk(
    INITIAL_RECALL,
    sequence,
    ['older', 'older', 'older', 'newer', 'newer', 'newer'],
    'git diff --staged',
  );
  assert.equal(result.command, 'git diff --staged');
  assert.equal(result.index, DRAFT_INDEX);
  assert.equal(result.draft, 'git diff --staged');
});

test('edits made during a walk follow the shell: the next recall replaces them', () => {
  // Documented trade-off (see module header): readline drops an in-flight edit
  // when the next history line loads. Pinning it here means a future "improvement"
  // has to be a deliberate decision with a replacement for the draft, not an accident.
  const sequence = ['git log', 'git status'];
  const recalled = recallStep(INITIAL_RECALL, 'older', sequence, 'gi');
  const edited = 'git log --oneline';
  const next = recallStep({ index: recalled.index, draft: recalled.draft }, 'older', sequence, edited);
  assert.equal(next.command, 'git status');
  assert.equal(next.draft, 'gi', 'the captured draft is the pre-walk line, not the in-walk edit');
  // ↓ steps one entry at a time, so from the second-oldest it returns to the
  // newest — the draft is only one press away from entry 0, never a jump.
  const back = recallStep({ index: next.index, draft: next.draft }, 'newer', sequence, next.command);
  assert.equal(back.command, 'git log');
  const bottom = recallStep({ index: back.index, draft: back.draft }, 'newer', sequence, back.command);
  assert.equal(bottom.command, 'gi', 'the pre-walk line is what survives the round trip');
});

test('after a run the walk restarts at the draft so ↑ repeats it', () => {
  const state = recallAfterRun('git status --short');
  assert.equal(state.index, DRAFT_INDEX);
  assert.equal(state.draft, 'git status --short');
  // The just-run command is the newest sequence entry, so one ↑ reproduces it and
  // a second ↑ reaches the run before it — the sequence a user expects from Enter.
  const outcome = recallStep(state, 'older', ['git status --short', 'git log'], 'git status --short');
  assert.equal(outcome.command, 'git status --short');
  assert.equal(outcome.moved, true, 'the step must report movement even when the text matches');
});

test('consecutive repeats cost one press while non-adjacent repeats stay', () => {
  // Newest-first input, matching the dialog's `history` order.
  assert.deepEqual(
    recallSequence(['git status', 'git status', 'git status', 'git log', 'git status']),
    ['git status', 'git log', 'git status'],
    'only adjacent repeats collapse; a re-used command stays reachable',
  );
  assert.deepEqual(recallSequence([]), []);
  assert.deepEqual(recallSequence(['a']), ['a']);
  // One ↑ crosses the collapsed block: reaching `git log` behind three identical
  // `git status` runs costs a single press instead of four.
  const sequence = recallSequence(['git status', 'git status', 'git status', 'git log']);
  assert.deepEqual(sequence, ['git status', 'git log']);
  const result = walk(INITIAL_RECALL, sequence, ['older', 'older'], '');
  assert.equal(result.command, 'git log');
  assert.equal(result.index, 1, 'two distinct commands, so the oldest sits at index 1');
});
