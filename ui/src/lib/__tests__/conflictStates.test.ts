/**
 * Unit tests for the unmerged-state vocabulary (DESIGN.md 2.2 status column, 2.10.5).
 *
 * The engine names git's seven unmerged index states; this side decides what a user
 * reads. Both halves are contract, so each is pinned against an independent source
 * rather than against itself:
 *
 * - **Coverage is read off the wire type, not off a hand-written list.** The state
 *   list comes from the `ConflictState` union in `api/types.ts` — the same text
 *   `check-bindings.mjs` proves matches the Rust enum. A state added on the Rust side
 *   therefore has to arrive here too, and `satisfies Record<ConflictState, string>` in
 *   `conflictStates.ts` is what turns a missing word into a compile error. This test
 *   covers the other direction, which the compiler cannot see: copy that outlives the
 *   state it described, and a key that resolves in one locale only.
 * - **The seven labels are pinned to git's own words**, as captured in
 *   `.tmp/cstate-1212/words.log`. Friendlier wording is the specific drift this
 *   prevents: a developer who has read `deleted by them` in a terminal, a CI log or a
 *   colleague's screenshot has to meet the same three words in this UI (2.10.4's rule
 *   that the interface speaks git's language where git's language is the industry's).
 * - **The letters never render.** `DU` and `UD` are two letters apart and mean opposite
 *   things, and telling them apart requires knowing which porcelain column is the index
 *   — a fact about git's output format, not about the user's repository. The codes stay
 *   in the engine for diagnostics (`ConflictState::code`); these tests fail if they
 *   leak into user-visible copy or into the module that chooses the words.
 * - **Pass-through and identity** in the tree: the state is display-only, so `key` and
 *   `id` must not vary with it. Otherwise the same conflicted path would become a
 *   different selection the moment a second read lane named its state, dropping it out
 *   of the commit scope mid-edit.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { conflictStateHintKey, conflictStateLabelKey } from '../conflictStates';
import { buildChangeSections, changeKey, type ChangeTreeNode } from '../changeTree';
import { conflict_en, conflict_zh } from '../../i18n/locales/conflict';
import type { ChangeDto, ConflictState } from '../../api/types';

const src = path.resolve(import.meta.dirname, '..', '..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');

/**
 * The wire states, lifted out of the hand-maintained mirror of the Rust enum. Reading
 * the union instead of re-listing it keeps this test off the list-of-seven problem:
 * there is already one list per side, and a third in a test would be a third thing to
 * forget.
 */
function wireStates(): ConflictState[] {
  const decl = /export type ConflictState =([^;]*);/.exec(read('api', 'types.ts'));
  assert.ok(decl, 'the ConflictState union must exist in api/types.ts');
  const members = [...decl[1].matchAll(/'([a-z_]+)'/g)].map((m) => m[1]);
  assert.equal(members.length, 7, 'git has exactly seven unmerged states');
  return members as ConflictState[];
}

/** Strip both comment forms (the `(^|[\s;{])//` guard keeps `https://` intact). */
const strip = (text: string) => text.replace(/\/\*[\s\S]*?\*\//g, '').replace(/(^|[\s;{])\/\/[^\n]*/g, '$1');

/** `both_deleted` → `stateBothDeleted`: the catalog key of one state's label. */
function catalogKey(wire: string): string {
  const camel = wire.replace(/_([a-z])/g, (_, c: string) => c.toUpperCase());
  return `state${camel[0].toUpperCase()}${camel.slice(1)}`;
}

/** The leaf key of a dotted catalog key (`conflict.stateBothAdded` → `stateBothAdded`). */
const leaf = (key: string) => key.slice(key.lastIndexOf('.') + 1);

const STATES = wireStates();
const EN = conflict_en as Record<string, string>;
const ZH = conflict_zh as Record<string, string>;

test('every wire state has a label and a hint, in both locales', () => {
  for (const state of STATES) {
    const labelKey = conflictStateLabelKey(state);
    const hintKey = conflictStateHintKey(state);
    assert.match(labelKey, /^conflict\.state[A-Z]/, 'labels live in the conflict namespace');
    assert.equal(hintKey, `${labelKey}Hint`, 'hints are the <label>Hint sibling');
    // The key must be the state's own name, not an adjacent one: a swapped pair of keys
    // would print "deleted by us" next to a file the user did not delete, which is the
    // exact harm this field exists to prevent.
    assert.equal(labelKey, `conflict.${catalogKey(state)}`, `${state} maps to ${labelKey}`);
    for (const [name, catalog] of [
      ['en', EN],
      ['zh', ZH],
    ] as const) {
      for (const key of [labelKey, hintKey]) {
        const value = catalog[leaf(key)];
        assert.ok(value !== undefined, `${name}: ${key} has no entry`);
        assert.notEqual(value.trim(), '', `${name}: ${key} is blank`);
      }
    }
  }
  // No copy for a state that is not on the wire. A stale entry is not harmless: it is
  // the word a future eighth state would silently inherit.
  const expected = new Set(STATES.flatMap((state) => [catalogKey(state), `${catalogKey(state)}Hint`]));
  for (const [name, catalog] of [
    ['en', EN],
    ['zh', ZH],
  ] as const) {
    for (const key of Object.keys(catalog)) {
      if (!/^state[A-Za-z]+(Hint)?$/.test(key)) continue;
      assert.ok(expected.has(key), `${name}: ${key} has no wire state behind it`);
    }
  }
});

test("the seven English labels are git's own words, not a paraphrase", () => {
  // Verbatim from `.tmp/cstate-1212/words.log`: the `Unmerged paths:` line git prints
  // for each injected stage set. Pinned as data — the point of copying git is that the
  // vocabulary matches the terminal, so a well-meant rewrite here is a defect.
  const GIT_WORDS: Record<string, string> = {
    both_deleted: 'Both deleted',
    added_by_us: 'Added by us',
    added_by_them: 'Added by them',
    deleted_by_them: 'Deleted by them',
    deleted_by_us: 'Deleted by us',
    both_added: 'Both added',
    both_modified: 'Both modified',
  };
  for (const state of STATES) {
    assert.equal(EN[leaf(conflictStateLabelKey(state))], GIT_WORDS[state], state);
  }
});

test('porcelain letters never reach user-visible copy', () => {
  // Any standalone two-letter run of git's column alphabet, in either locale.
  const letters = /\b[DUAXM]{2}\b/;
  for (const state of STATES) {
    for (const [name, catalog] of [
      ['en', EN],
      ['zh', ZH],
    ] as const) {
      for (const key of [conflictStateLabelKey(state), conflictStateHintKey(state)]) {
        const value = catalog[leaf(key)];
        assert.ok(value, `${name}: ${key} missing`);
        assert.equal(letters.test(value), false, `${key} prints porcelain letters`);
      }
    }
  }
  // And the code table stays unreachable from this side: `ConflictState::code` exists
  // for engine diagnostics and log text, so the module that chooses the words must not
  // even mention the letters. Comment-stripped, because the module's prose explains why
  // they are absent.
  const lib = strip(read('lib', 'conflictStates.ts'));
  assert.equal(letters.test(lib), false, 'the state module must not carry codes');
  assert.equal(/from_code|\bcode\(/.test(lib), false, 'this side must not decode letters');
});

test('each hint states the decision and promises no interaction', () => {
  // `both_modified` and `deleted_by_us` share the `!` badge and open the same three-way
  // editor, yet one is a choice between two texts and the other a decision about whether
  // the file exists at all. If a hint stops naming that, the surprise moves back to after
  // the resolution — the reason the hints exist.
  assert.match(EN.stateBothModifiedHint, /both sides/i);
  assert.match(EN.stateBothDeletedHint, /both sides/i);
  assert.match(EN.stateDeletedByUsHint, /delet/i);
  assert.match(EN.stateDeletedByThemHint, /delet/i);
  assert.match(EN.stateAddedByUsHint, /our side/i);
  assert.match(EN.stateAddedByThemHint, /their side/i);
  // The zh hints use the side words the rest of the namespace already uses, so the list,
  // the editor and the resolve buttons cannot disagree about who "we" are.
  for (const state of STATES) {
    assert.match(ZH[leaf(conflictStateHintKey(state))], /我方|对方|双方/, state);
  }
  // Restoring a side or confirming a deletion happens in the editor or through the
  // resolve lane's own buttons, never from this row, so a hint must not name an action
  // this surface does not offer.
  for (const key of Object.keys(EN)) {
    if (!/^state[A-Za-z]+Hint$/.test(key)) continue;
    assert.equal(/\b(click|press|button|tap)\b/i.test(EN[key]), false, `${key} promises an interaction`);
  }
});

const row = (over: Partial<ChangeDto> & { path: string }): ChangeDto => ({
  kind: 'conflict',
  stage: 'unstaged',
  // The engine derives this from `conflict`, so a fixture states it rather than
  // leaving it to a cast: these rows are what the resolve menus actually receive.
  removalAllowed: over.conflict === 'deleted_by_us' || over.conflict === 'deleted_by_them',
  ...over,
});

function findFile(nodes: ChangeTreeNode[], want: string): ChangeTreeNode | null {
  for (const node of nodes) {
    if (!node.isDir && node.path === want) return node;
    const hit = findFile(node.children, want);
    if (hit) return hit;
  }
  return null;
}

test('the tree carries the state as display data and keeps its identity', () => {
  const sections = buildChangeSections(
    [row({ path: 'src/a.rs', conflict: 'deleted_by_us' }), row({ path: 'src/b.rs', conflict: null })],
    'directory',
    [],
  );
  const unstaged = sections.find((section) => section.kind === 'unstaged');
  assert.ok(unstaged, 'conflict rows land in the unstaged section');
  const named = findFile(unstaged!.nodes, 'src/a.rs');
  const bare = findFile(unstaged!.nodes, 'src/b.rs');
  assert.ok(named && bare);
  assert.equal(named!.conflictState, 'deleted_by_us');
  // `null` from the wire stays absent, never an empty-ish state: a row whose state the
  // lane could not name renders exactly as it did before this field existed.
  assert.equal(bare!.conflictState, undefined);

  // Identity is `stage:path` and nothing else, so naming a state cannot move a selection.
  assert.equal(changeKey(row({ path: 'src/a.rs', conflict: 'deleted_by_us' })), 'unstaged:src/a.rs');
  assert.equal(named!.key, 'unstaged:src/a.rs');
  assert.equal(named!.id, 'unstaged:f:unstaged:src/a.rs');
  assert.equal(bare!.id, 'unstaged:f:unstaged:src/b.rs');
  assert.deepEqual(
    unstaged!.keys,
    ['unstaged:src/a.rs', 'unstaged:src/b.rs'],
    'section keys drive Select All and the commit scope; the state must not appear',
  );
});

test('both conflict surfaces gate on the field and share one module', () => {
  const tree = strip(read('components', 'commit', 'ChangeTree.tsx'));
  const panel = strip(read('components', 'commit', 'CommitPanel.tsx'));
  // The dedicated Merge Conflicts group prints the words in the row; the tree answers
  // "which of the seven" in the tooltip. Both import the same two accessors, so the two
  // surfaces cannot drift into two vocabularies for one index state.
  for (const [name, source] of [
    ['ChangeTree.tsx', tree],
    ['CommitPanel.tsx', panel],
  ] as const) {
    assert.match(source, /from '\.\.\/\.\.\/lib\/conflictStates'/, `${name} must use the shared module`);
    assert.match(source, /conflictStateLabelKey\(/, `${name} must label the state`);
    assert.equal(
      /conflict\.state[A-Z]/.test(source),
      false,
      `${name} must not build label keys inline — that is the module's job`,
    );
  }
  // Both gate on the engine's field AND on the conflict kind: a row of another kind that
  // carries a state is a malformed pairing, and printing "both added" next to a plain
  // modification would be a confident wrong word about the user's file.
  assert.match(tree, /node\.kind === 'conflict' && node\.conflictState/);
  assert.match(panel, /change\.kind === 'conflict' \? change\.conflict : undefined/);
  // The tree composes one tooltip from the shared hint separator, qualifier first and
  // the full path last, so a truncated chip is always expanded by the path.
  assert.match(tree, /title=\{titleHints\.join\(ROW_HINT_SEPARATOR\)\}/);
  // `\r?\n` because these sources are CRLF on the platform this project builds on.
  assert.match(tree, /\.\.\.conflictHints,\s*\r?\n\s*node\.path,\s*\r?\n\s*\];/);
  // Only the group has room to show the words, so only it renders a span.
  assert.match(panel, /className="ag-conflict-file-state"/);
  assert.equal(tree.includes('ag-conflict-file-state'), false, 'the tree row stays tooltip-only');
});
