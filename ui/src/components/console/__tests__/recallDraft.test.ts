/**
 * D77 regression pack for the Git console's ↑/↓ recall: the draft line survives
 * the walk, and the dialog keeps routing both arrow keys through the pure walker
 * in `lib/consoleRecall.ts` (DESIGN.md 2.12.7 「Git 控制台」).
 *
 * Two postures in one file, same split as `lib/__tests__/worktreeDirty.test.ts`:
 *
 * 1. Behaviour tests for the two cases `lib/__tests__/consoleRecall.test.ts`
 *    does not pin: a round trip whose draft is the **empty string** (proves `''`
 *    is a real draft, not the absence of one — a `draft || fallback` refactor
 *    would silently resurrect the bug), and the exact Up,Up,Down,Down sequence
 *    the ledger names as the round-trip contract.
 * 2. Source guards on `GitConsoleDialog.tsx`. The component is not mounted
 *    anywhere in this phase's test set — no DOM harness renders it — so the only
 *    way to pin *which code the arrow keys actually run* is to read the source.
 *    A pure walker is worthless if a future keydown edit re-clamps its result:
 *    the original D77 defect was exactly a `Math.max(0, …)` swallowing the draft
 *    sentinel `-1` out of the state space (ledger lesson: encoding the draft as
 *    -1 on the index axis requires *both* directions' clamps to stay open at
 *    -1; a one-way clamp deletes half the state space). The guards therefore
 *    assert both directions reach `stepRecall`/`recallStep`, the walker's
 *    `moved` verdict passes through unrevised, and no non-negative clamp
 *    reappears anywhere in the dialog.
 */
import '../../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import {
  DRAFT_INDEX,
  INITIAL_RECALL,
  recallStep,
  type RecallState,
  type RecallStep,
} from '../../../lib/consoleRecall';

const dialog = fs.readFileSync(
  path.resolve(import.meta.dirname, '../GitConsoleDialog.tsx'),
  'utf8',
);

/**
 * Press the steps in order, threading the displayed text the way the dialog does:
 * each step's `command` becomes the next step's `typed`, and the carried state is
 * exactly the pair the dialog persists (`index`, `draft`).
 */
function walk(
  state: RecallState,
  sequence: readonly string[],
  steps: readonly RecallStep[],
  typed: string,
) {
  let current = state;
  let typedNow = typed;
  let last = recallStep(current, 'newer', sequence, typedNow);
  for (const step of steps) {
    last = recallStep(current, step, sequence, typedNow);
    current = { index: last.index, draft: last.draft };
    typedNow = last.command;
  }
  return { ...last, typedNow };
}

test('↓ from the newest entry with an EMPTY draft yields an empty input, not the newest command', () => {
  // Headline half of D77: the bug replaced a not-yet-written draft with the most
  // recent command. `''` must travel through the walk as a value, so an empty
  // draft returning `''` — never `sequence[0]` — is what separates "empty draft"
  // from "no draft" at the clamp.
  const sequence = ['git log', 'git status'];
  const recalled = recallStep(INITIAL_RECALL, 'older', sequence, '');
  assert.equal(recalled.command, 'git log', '↑ from an empty draft still enters history');
  const back = recallStep(
    { index: recalled.index, draft: recalled.draft },
    'newer',
    sequence,
    recalled.command,
  );
  assert.equal(back.index, DRAFT_INDEX);
  assert.equal(back.command, '', 'the empty draft comes back as the empty string');
  const again = recallStep({ index: back.index, draft: back.draft }, 'newer', sequence, back.command);
  assert.equal(again.moved, false, 'the empty draft is a terminal position, not a hole');
});

test('Up, Up, Down, Down is a round trip that ends exactly where it started', () => {
  // The ledger's named sequence, pressed literally (two entries, two presses each
  // way): four presses, back at the draft, text byte-for-byte the starting line.
  const sequence = ['git push', 'git commit'];
  const result = walk(
    INITIAL_RECALL,
    sequence,
    ['older', 'older', 'newer', 'newer'],
    'git diff --staged',
  );
  assert.equal(result.typedNow, 'git diff --staged');
  assert.equal(result.index, DRAFT_INDEX);
  assert.equal(result.draft, 'git diff --staged', 're-entry after the round trip sees the same draft');
});

test('typing during a browse keeps the walk position, so ↓ never skips an entry', () => {
  // The requirement-4 decision (documented in lib/consoleRecall.ts): an edit made
  // mid-walk does not end browsing — the walk steps one entry per press all the
  // way down to the pre-walk draft, which is the property that makes a stale
  // index impossible ("Down jumps" requires a skip, and a skip requires a reset
  // that loses the walk position the other way). The drop of the in-walk edit at
  // the bottom is the readline behaviour pinned by lib/__tests__/consoleRecall.test.ts.
  const sequence = ['git push', 'git commit', 'git status'];
  let current: RecallState = INITIAL_RECALL;
  let typed = 'gi';
  for (const step of ['older', 'older', 'older'] as const) {
    const outcome = recallStep(current, step, sequence, typed);
    current = { index: outcome.index, draft: outcome.draft };
    typed = outcome.command;
  }
  assert.equal(current.index, 2);
  const edited = 'git status --short';
  const seen: string[] = [];
  for (const step of ['newer', 'newer', 'newer'] as const) {
    const outcome = recallStep(current, step, sequence, step === 'newer' ? edited : typed);
    assert.ok(outcome.moved, 'three entries above the draft means three real steps remain');
    current = { index: outcome.index, draft: outcome.draft };
    typed = outcome.command;
    seen.push(outcome.command);
  }
  assert.deepEqual(seen, ['git commit', 'git push', 'gi'], 'one entry per press, ending on the pre-walk draft');
  assert.equal(current.index, DRAFT_INDEX);
});

test('dialog keydown: both arrows run the pure walker and nothing re-clamps its index', () => {
  // Source guard, not a render — see the file header for why the harness cannot
  // mount this component this phase. Every assertion below fails the moment the
  // keydown handler starts owning the clamp again.
  assert.match(
    dialog,
    /event\.key === 'ArrowUp'[\s\S]{0,150}?stepRecall\('older'\)/,
    'ArrowUp no longer routes through the walker',
  );
  assert.match(
    dialog,
    /event\.key === 'ArrowDown'[\s\S]{0,150}?stepRecall\('newer'\)/,
    'ArrowDown no longer routes through the walker',
  );
  // stepRecall is a thin shell over recallStep: the walker's verdict is applied
  // verbatim (guard on `moved`, then persist `index`/`draft` untouched), so no
  // arithmetic can re-enter the index between the walker and React state.
  assert.match(dialog, /const outcome = recallStep\(recall, step, sequence, command\)/);
  assert.match(dialog, /if \(!outcome\.moved\) return;/);
  assert.match(dialog, /setRecall\(\{ index: outcome\.index, draft: outcome\.draft \}\)/);
  // D77 itself, one-way: any `Math.max(0, …)` on the history index deletes the
  // draft half of the number line. The dialog contains no such clamp at all.
  assert.doesNotMatch(dialog, /Math\.max\(0,/, 'a non-negative clamp reappeared in the dialog');
  // The sentinel is addressed by its name. A bare `-1`/`< 0` comparison in the
  // dialog would re-hide the draft state behind arithmetic the next clamp can eat.
  assert.match(dialog, /recall\.index !== DRAFT_INDEX/);
  assert.doesNotMatch(dialog, /index === -1|index < 0/, 'the draft sentinel is being re-spelled as a literal');
});
