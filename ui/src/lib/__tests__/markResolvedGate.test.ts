/**
 * Gate guards for the commit-panel `mark-resolved` entry (2.9.3 置灰并显示原因).
 *
 * The rule, stated once in lib/conflictOps.ts and pinned here three ways:
 * `markResolved` is the engine's `git add -A` lane, which on the DU/UD states
 * SUCCEEDS while silently keeping the surviving version — a keep-direction
 * decision no other conflict entry of this app dares take without asking. So
 * the entry must be disabled exactly for those rows, with a hint naming the
 * entries that DO pick a side.
 *
 * 1. **The predicate as data.** One row per wire state (plus the two
 *    malformed pairings: a non-conflict row wearing the flag, and a conflict
 *    whose state the lane could not name). Any state added on the Rust side
 *    arrives through the union scan, so a new state quietly joining or
 *    leaving the gated set is a red table, not a silent policy change.
 * 2. **The gate agrees with the engine's own table, read from the Rust
 *    source** (the `bootstrapScope.test.ts` readFileSync posture): the arm of
 *    `removal_policy` answering `RemovesWithWorktreeDelete` — the same field
 *    (`ChangeDto.removalAllowed`) the predicate reads — must name exactly the
 *    states this test's table gates. A Rust-side reclassification lands here
 *    as a red cross-language pin rather than a menu disagreeing with the
 *    write. The pin also reads both engine layers: the write adapter's
 *    `mark_resolved` still stages `-A` and refuses nothing — it cannot, because
 *    `save_resolution` (the verb that DOES answer these rows) shares that lane
 *    with the user's merged text in hand — while the session command above it
 *    now refuses through `mark_resolved_allowed`. So the UI gate is
 *    defence-in-depth, not the only fence: it keeps the refusal from ever being
 *    the user's first feedback. If a later round moves the fence into the
 *    adapter, this test is where the UI gate gets revisited.
 * 3. **The wiring and the hint.** The menu entry must actually route through
 *    the predicate (source-level, the `conflictStates.test.ts` surface
 *    posture), and the hint must be the zero-new-copy composition — state
 *    hints plus the entry names that perform the real verbs, joined with
 *    `ROW_HINT_SEPARATOR` like every other two-sentence hint here.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { markResolvedAmbiguousStates, markResolvedGuidance } from '../conflictOps';
import { conflictStateHintKey } from '../conflictStates';
import { ROW_HINT_SEPARATOR } from '../format';
import { context_en, context_zh } from '../../i18n/locales/context';
import { conflict_en, conflict_zh } from '../../i18n/locales/conflict';
import { engineMessages } from '../../i18n/engineMessages';
import type { ChangeDto, ChangeKind, ConflictState } from '../../api/types';

const src = path.resolve(import.meta.dirname, '..', '..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');

/** Identity translator: the hint is pinned as the KEY sequence it composes. */
const t = (key: string): string => key;

/**
 * A conflict row as the engine would emit it: `removalAllowed` is DERIVED from
 * the state, not hand-waved, because that is the DTO contract
 * (`ChangeDto::from` computes it from `removal_policy`) and the predicate is
 * contractually bound to the flag rather than to its own state table.
 */
function row(over: Partial<ChangeDto> & { path: string; kind?: ChangeKind }): ChangeDto {
  return {
    kind: over.kind ?? 'conflict',
    stage: 'unstaged',
    removalAllowed: over.conflict === 'deleted_by_us' || over.conflict === 'deleted_by_them',
    ...over,
  };
}

/** The wire states, lifted out of the mirror union (conflictStates.test.ts posture). */
function wireStates(): ConflictState[] {
  const decl = /export type ConflictState =([^;]*);/.exec(read('api', 'types.ts'));
  assert.ok(decl, 'the ConflictState union must exist in api/types.ts');
  const members = [...decl[1].matchAll(/'([a-z_]+)'/g)].map((m) => m[1]);
  assert.equal(members.length, 7, 'git has exactly seven unmerged states');
  return members as ConflictState[];
}

/** The states the engine answers removable, parsed out of `removal_policy` itself. */
function engineRemovalStates(): string[] {
  const rust = fs.readFileSync(path.resolve(src, '../../core/src/domain/change.rs'), 'utf8');
  const fn = /pub const fn removal_policy\(self\) -> RemoveAction \{([\s\S]*?)\n    \}/.exec(rust);
  assert.ok(fn, 'removal_policy must exist in core/src/domain/change.rs');
  return [...fn[1].matchAll(/Self::(\w+) => RemoveAction::RemovesWithWorktreeDelete/g)].map(
    // CamelRust → snake_wire: the serde rename_all("snake_case") of the same enum.
    (m) => m[1].replace(/([a-z0-9])([A-Z])/g, '$1_$2').toLowerCase(),
  );
}

const STATES = wireStates();

test('the gate selects exactly the DU/UD states and nothing else', () => {
  // One row per state: a state joins or leaves the gated set only by changing
  // this table, and the coverage assertion blocks a new wire state escaping it.
  const gated: Record<ConflictState, boolean> = {
    deleted_by_us: true,
    deleted_by_them: true,
    both_modified: false,
    both_added: false,
    both_deleted: false,
    added_by_us: false,
    added_by_them: false,
  };
  assert.equal(STATES.length, 7);
  for (const state of STATES) {
    const single = markResolvedAmbiguousStates([row({ path: 'a.txt', conflict: state })]);
    assert.deepEqual(single, gated[state] ? [state] : [], state);
  }
  // The malformed pairings the DTO warns about: a non-conflict row is never a
  // mark-resolved target regardless of flags, while a conflict row that the
  // engine itself flags as removable gates even if its named state looks
  // content-ish — the flag IS the engine's DU/UD answer, and a disagreement
  // between flag and state is an engine bug the UI may not resolve by silently
  // keeping a side (disabling is the fail-safe: a hint, never a surprise).
  assert.deepEqual(markResolvedAmbiguousStates([row({ path: 'm.txt', kind: 'modified', conflict: 'deleted_by_us' })]), []);
  assert.deepEqual(markResolvedAmbiguousStates([row({ path: 'n.txt', conflict: 'both_modified', removalAllowed: true })]), ['both_modified']);
  // An unnamed state can never be gated: absent means "not unmerged"/unverified,
  // and inventing a refusal for it would disable mark-resolved on plain rows.
  assert.deepEqual(markResolvedAmbiguousStates([row({ path: 'u.txt', conflict: null })]), []);
  // Multi-selection: deduped, in first-seen order, and any ambiguous row
  // disables the entry for the whole batch it would act on.
  assert.deepEqual(
    markResolvedAmbiguousStates([
      row({ path: 'a', conflict: 'both_modified' }),
      row({ path: 'b', conflict: 'deleted_by_them' }),
      row({ path: 'c', conflict: 'deleted_by_us' }),
      row({ path: 'd', conflict: 'deleted_by_them' }),
    ]),
    ['deleted_by_them', 'deleted_by_us'],
  );
});

test('the gated set is the engine removal_policy arm, read from the Rust source', () => {
  // Cross-language pin: the predicate reads `removalAllowed`, the DTO computes
  // it from `removal_policy`, and this test computes it from the Rust text —
  // three derivations that must name one set. Rust reclassifying an arm turns
  // THIS red first, which is the point: a UI table quietly disagreeing with
  // the write lane is the failure the DTO docs forbid.
  assert.deepEqual(engineRemovalStates().sort(), ['deleted_by_them', 'deleted_by_us']);
  const gated = STATES.filter((state) => markResolvedAmbiguousStates([row({ path: 'x', conflict: state })]).length > 0);
  assert.deepEqual(gated.sort(), engineRemovalStates().sort());
  // The premise of the whole gate, pinned where it lives. Two engine layers,
  // two different jobs: the adapter is a dumb `add -A` spawn (it must stay
  // dumb — `save_resolution` reuses it *after* writing the user's merged text,
  // so a state refusal there would block the one verb that answers these rows),
  // and the session command in front of it refuses on `removal_policy`.
  const adapter = fs.readFileSync(path.resolve(src, '../../core/src/adapters/git2.rs'), 'utf8');
  const markFn = /fn mark_resolved\(&mut self, paths: &\[RepoPath\]\) -> Result<\(\), GitError> \{([\s\S]*?)\n    \}/.exec(adapter);
  assert.ok(markFn, 'mark_resolved must exist in the write adapter');
  assert.match(markFn[1], /"add"\.to_string\(\), "-A"\.to_string\(\)/, 'mark_resolved is the git add -A lane');
  assert.equal(markFn[1].includes('removal_policy'), false, 'the adapter lane stays state-blind for save_resolution');
  const session = fs.readFileSync(path.resolve(src, '../../core/src/app/session.rs'), 'utf8');
  const command = /pub fn mark_resolved\(&mut self, paths: &\[String\]\)([\s\S]*?)\n    \}/.exec(session);
  assert.ok(command, 'the mark_resolved command must exist in the session');
  assert.match(command[1], /self\.mark_resolved_allowed\(&changes, &paths\)\?/, 'the command consults the guard');
  const guard = /fn mark_resolved_allowed\([\s\S]*?\n    \}/.exec(session);
  assert.ok(guard, 'the guard must exist');
  assert.match(guard[0], /removal_policy\(\)/, 'the guard reuses the engine table, not its own');
  assert.match(guard[0], /"conflict\.mark_resolved_side_kept"/, 'and names its refusal with one key');
  // The refusal the user would see must resolve in both locales, or the engine
  // fence prints a raw key.
  for (const name of Object.keys(engineMessages) as (keyof typeof engineMessages)[]) {
    assert.ok(engineMessages[name].conflict.mark_resolved_side_kept, `${name}: conflict.mark_resolved_side_kept missing`);
  }
});

test('the hint is the zero-new-copy composition: state words plus the real verbs', () => {
  // A row gated for one state: its own tooltip words (which side deleted,
  // which version survives), then the entries that perform a direction —
  // theirs=content for DU, ours=content for UD — then the removal verb.
  assert.equal(
    markResolvedGuidance(t, ['deleted_by_us']),
    [conflictStateHintKey('deleted_by_us'), 'context.resolveWithTheirs', 'context.resolveByRemoval'].join(ROW_HINT_SEPARATOR),
  );
  assert.equal(
    markResolvedGuidance(t, ['deleted_by_them']),
    [conflictStateHintKey('deleted_by_them'), 'context.resolveWithOurs', 'context.resolveByRemoval'].join(ROW_HINT_SEPARATOR),
  );
  // Both states in one batch: both hints, union of verbs, each named once.
  assert.equal(
    markResolvedGuidance(t, ['deleted_by_us', 'deleted_by_them']),
    [
      conflictStateHintKey('deleted_by_us'),
      conflictStateHintKey('deleted_by_them'),
      'context.resolveWithTheirs',
      'context.resolveByRemoval',
      'context.resolveWithOurs',
    ].join(ROW_HINT_SEPARATOR),
  );
  // Every key the sentence uses must exist in BOTH locales — the guide names
  // menu entries, so a key that resolves in one locale only would print a
  // raw key inside a disabled-row hint.
  for (const state of ['deleted_by_us', 'deleted_by_them'] as const) {
    const leaf = conflictStateHintKey(state).slice('conflict.'.length);
    for (const [name, catalog] of [['en', conflict_en], ['zh', conflict_zh]] as const) {
      assert.ok((catalog as Record<string, string>)[leaf], `${name}: ${leaf} missing`);
    }
  }
  for (const key of ['resolveWithOurs', 'resolveWithTheirs', 'resolveByRemoval']) {
    for (const [name, catalog] of [['en', context_en], ['zh', context_zh]] as const) {
      assert.ok((catalog as Record<string, string>)[key], `${name}: context.${key} missing`);
    }
  }
});

test('CommitPanel source: the mark-resolved entry routes through the predicate', () => {
  // The house source-level wiring pin (a DOM-free stand-in for rendering the
  // menu): the gate exists in the entry, not merely in the lib export.
  const panel = fs.readFileSync(path.resolve(src, 'components/commit/CommitPanel.tsx'), 'utf8');
  const entry = /id: 'mark-resolved',([\s\S]*?)\}\),/.exec(panel);
  assert.ok(entry, 'the mark-resolved menu entry must exist');
  assert.match(entry[1], /disabled: ambiguousMarkResolved\.length > 0/);
  assert.match(entry[1], /hint: ambiguousMarkResolved\.length > 0 \? markResolvedGuidance\(t, ambiguousMarkResolved\) : undefined/);
  assert.equal(panel.split('markResolvedAmbiguousStates(rows)').length - 1, 1, 'exactly one call site');
  assert.match(panel, /from '\.\.\/\.\.\/lib\/conflictOps'/, 'the gate comes from the shared conflict module');
});
