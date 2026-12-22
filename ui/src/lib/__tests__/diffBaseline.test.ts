/**
 * Unit tests for the baseline picker's decision layer (lib/diffBaseline.ts,
 * DESIGN.md 2.3 「右侧 `Current version` 决定对比基」).
 *
 * What each assertion falsifies:
 * - `sameBaseline` fails if a tab re-opened at an equal baseline starts
 *   pretending it is a different comparison (the store uses it to no-op a
 *   no-change re-aim, which would then drop the user's exclusions);
 * - the validators fail if a hand-edited or downgraded localStorage entry can
 *   talk the store into rendering a comparison it cannot label;
 * - `normalizeBaseline` fails if a second spelling of one baseline reaches the
 *   header (the DESIGN.md 4.12 claim-vs-content bug class);
 * - the option-group tests fail if a name collision lets a label and a spec
 *   disagree — a tag named like a branch would silently diff the branch;
 * - the `baselineHeading` tests fail if the bar claims a baseline other than the
 *   one the engine answered against, invents a hash for an index, or prints a
 *   second sentence for a failure the content area already describes.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import type { BranchDto, BranchTreeDto, DiffBaseline, RemoteGroupDto, TagDto } from '../../api/types';
import {
  DEFAULT_BASELINE,
  baselineGroupHeading,
  baselineHeading,
  baselineOptionGroups,
  isStructuralBaseline,
  isStoredBaseline,
  isStoredBaselineLabel,
  normalizeBaseline,
  revisionOptionToBaseline,
  sameBaseline,
} from '../diffBaseline';

const branch = (name: string): BranchDto => ({ name, id: `oid-of-${name}`, isHead: false });
const remoteGroup = (remote: string, ...bareNames: string[]): RemoteGroupDto => ({
  remote,
  // A remote branch's `name` arrives WITHOUT the remote prefix: the engine strips
  // `refs/remotes/` and then splits the remote name off at the first slash
  // (`core/src/app/branchtree.rs`), so `origin/release/2.0` reaches this module as
  // `{remote:'origin', name:'release/2.0'}`. A fixture that invents qualified names
  // would hide the one reconstruction this module has to get right.
  branches: bareNames.map(branch),
});
const tag = (name: string): TagDto => ({ name, id: `oid-of-${name}` });

test('DEFAULT_BASELINE is the engine default (head), not an invented value', () => {
  // If this drifts from `DiffBaselineDto::default()`, a freshly opened tab
  // shows a different comparison than the change-list row it was opened from.
  assert.deepEqual(DEFAULT_BASELINE, { type: 'head' });
  assert.equal(isStructuralBaseline(DEFAULT_BASELINE), true);
});

test('sameBaseline separates types and compares revspec specs', () => {
  assert.equal(sameBaseline({ type: 'head' }, { type: 'head' }), true);
  assert.equal(sameBaseline({ type: 'index' }, { type: 'index' }), true);
  assert.equal(sameBaseline({ type: 'head' }, { type: 'index' }), false);
  // head vs a revspec pointing AT head is still "not the same request": the
  // engine resolves one and fixes the other, and the store no-ops on identity.
  assert.equal(sameBaseline({ type: 'head' }, { type: 'revspec', spec: 'HEAD' }), false);
  assert.equal(sameBaseline({ type: 'revspec', spec: 'v1' }, { type: 'revspec', spec: 'v1' }), true);
  assert.equal(sameBaseline({ type: 'revspec', spec: 'v1' }, { type: 'revspec', spec: 'v2' }), false);
  // 'HEAD' and 'head' address the same object but are different requests: the
  // header must show what was asked, and a case-insensitive fold here would
  // no-op a visible re-aim.
  assert.equal(sameBaseline({ type: 'revspec', spec: 'HEAD' }, { type: 'revspec', spec: 'head' }), false);
});

test('sameBaseline ignores key order — a restored value equals a built one', () => {
  // JSON.stringify comparison would fail across the storage round-trip; the
  // store uses sameBaseline to drop a no-change re-aim, and a false negative
  // there silently discards the tab's exclusions.
  const built: DiffBaseline = { type: 'revspec', spec: 'v1' };
  const restored = JSON.parse('{"spec":"v1","type":"revspec"}') as DiffBaseline;
  assert.equal(sameBaseline(built, restored), true);
  assert.equal(sameBaseline(restored, built), true);
});

test('isStructuralBaseline: head and index are structure, revspec is a choice', () => {
  assert.equal(isStructuralBaseline({ type: 'head' }), true);
  assert.equal(isStructuralBaseline({ type: 'index' }), true);
  assert.equal(isStructuralBaseline({ type: 'revspec', spec: 'v1' }), false);
});

test('isStoredBaseline accepts exactly the wire shapes', () => {
  assert.equal(isStoredBaseline({ type: 'head' }), true);
  assert.equal(isStoredBaseline({ type: 'index' }), true);
  assert.equal(isStoredBaseline({ type: 'revspec', spec: 'v1' }), true);
});

test('isStoredBaseline rejects everything that cannot name a comparison', () => {
  // Storage outlives downgrades and is hand-editable: each rejection is a
  // hand-edited value that would otherwise resolve to "whatever git likes"
  // under a label claiming the user's choice.
  assert.equal(isStoredBaseline({ type: 'revspec', spec: '' }), false);
  assert.equal(isStoredBaseline({ type: 'revspec', spec: '   ' }), false);
  assert.equal(isStoredBaseline({ type: 'revspec' }), false);
  assert.equal(isStoredBaseline({ type: 'revspec', spec: 42 }), false);
  assert.equal(isStoredBaseline({ type: 'commit' }), false);
  assert.equal(isStoredBaseline({}), false);
  assert.equal(isStoredBaseline(null), false);
  assert.equal(isStoredBaseline('head'), false);
  assert.equal(isStoredBaseline(undefined), false);
});

test('isStoredBaselineLabel: absent is normal, blank is not displayable', () => {
  // HEAD and the index need no label (their names are locale copy), so
  // undefined is the common case; whitespace-only would render as an empty
  // header chip beside the tag.
  assert.equal(isStoredBaselineLabel(undefined), true);
  assert.equal(isStoredBaselineLabel('v1.2'), true);
  assert.equal(isStoredBaselineLabel(''), false);
  assert.equal(isStoredBaselineLabel('  '), false);
  assert.equal(isStoredBaselineLabel(null), false);
  assert.equal(isStoredBaselineLabel(42), false);
});

test('normalizeBaseline drops the label for the structural baselines', () => {
  // Both names already live in the locale catalog; a stored copy is a second
  // spelling that goes stale the day the copy is reworded (DESIGN.md 4.12).
  assert.deepEqual(normalizeBaseline({ type: 'head' }, 'HEAD'), { baseline: { type: 'head' } });
  assert.deepEqual(normalizeBaseline({ type: 'index' }, 'Index'), { baseline: { type: 'index' } });
});

test('normalizeBaseline keeps a revspec label unless it repeats the spec', () => {
  // The label is the one thing the tag cannot say (which ref was picked)...
  assert.deepEqual(normalizeBaseline({ type: 'revspec', spec: 'refs/tags/v1.2' }, 'v1.2'), {
    baseline: { type: 'revspec', spec: 'refs/tags/v1.2' },
    baselineLabel: 'v1.2',
  });
  // ...but a free-text pick labels itself with its own spec, and storing that
  // twice lets the two halves drift apart.
  assert.deepEqual(normalizeBaseline({ type: 'revspec', spec: 'v1' }, 'v1'), {
    baseline: { type: 'revspec', spec: 'v1' },
  });
  assert.deepEqual(normalizeBaseline({ type: 'revspec', spec: 'v1' }, undefined), {
    baseline: { type: 'revspec', spec: 'v1' },
  });
  assert.deepEqual(normalizeBaseline({ type: 'revspec', spec: 'v1' }, null), {
    baseline: { type: 'revspec', spec: 'v1' },
  });
});

test('normalizeBaseline trims the label it keeps', () => {
  // The picker passes display text that may carry layout whitespace; the
  // untrimmed form would round-trip through storage into the header.
  assert.deepEqual(normalizeBaseline({ type: 'revspec', spec: 'refs/remotes/origin/main' }, ' origin/main '), {
    baseline: { type: 'revspec', spec: 'refs/remotes/origin/main' },
    baselineLabel: 'origin/main',
  });
  // Trimming happens before the equal-to-spec test: ' v1 ' is a repeat of the
  // spec, not a label.
  assert.deepEqual(normalizeBaseline({ type: 'revspec', spec: 'v1' }, ' v1 '), {
    baseline: { type: 'revspec', spec: 'v1' },
  });
});

test('baselineOptionGroups: no tree yet means no convenience list', () => {
  // A still-loading tree must still leave HEAD, the index and the free-text
  // field working — the menu loses the list, nothing else.
  assert.deepEqual(baselineOptionGroups(null), []);
});

test('baselineOptionGroups qualifies every section the way its name resolves', () => {
  const tree: BranchTreeDto = {
    local: [branch('main'), branch('dev')],
    remotes: [remoteGroup('origin', 'main', 'dev')],
    tags: [tag('v1.0'), tag('v1.1')],
  };
  assert.deepEqual(baselineOptionGroups(tree), [
    {
      labelKey: 'log.local',
      // Local branches keep the bare name AND the bare spec: that is how users
      // say them, and a local branch wins a name collision anyway.
      options: [
        { name: 'main', spec: 'main' },
        { name: 'dev', spec: 'dev' },
      ],
    },
    {
      labelKey: 'log.remote',
      labelValue: 'origin',
      options: [
        // Qualified label AND rebuilt spec. The bare name fails twice over: as a
        // spec it would resolve to the LOCAL branch (`refs/remotes/main` resolves
        // to nothing), and as a label it would print `main` for a comparison
        // against a remote branch — indistinguishable from the local branch of the
        // same name in the header button. The Log's branch menu qualifies the same
        // rows for the same reason.
        { name: 'origin/main', spec: 'refs/remotes/origin/main' },
        { name: 'origin/dev', spec: 'refs/remotes/origin/dev' },
      ],
    },
    {
      labelKey: 'log.tags',
      options: [
        { name: 'v1.0', spec: 'refs/tags/v1.0' },
        { name: 'v1.1', spec: 'refs/tags/v1.1' },
      ],
    },
  ]);
});

test('a remote branch name containing a slash re-qualifies exactly', () => {
  // The engine split at the FIRST slash, so everything after it belongs to the
  // branch. A naive `refs/remotes/${name}` or a prefix-stripping replace would
  // mangle `release/2.0` — the case real repositories with a `release/*`
  // convention hit on the first use.
  const tree: BranchTreeDto = {
    local: [],
    remotes: [remoteGroup('origin', 'release/2.0'), remoteGroup('upstream', 'main')],
    tags: [],
  };
  const groups = baselineOptionGroups(tree);
  assert.deepEqual(groups.map((group) => group.labelValue), ['origin', 'upstream']);
  assert.deepEqual(groups[0].options, [
    { name: 'origin/release/2.0', spec: 'refs/remotes/origin/release/2.0' },
  ]);
  assert.deepEqual(groups[1].options, [
    { name: 'upstream/main', spec: 'refs/remotes/upstream/main' },
  ]);
  // The reconstruction is exact rather than merely stable: `git rev-parse` on the
  // spec resolves to the branch the label names, which is what the engine-side
  // stripping (`refs/remotes/` then up to the first `/`) makes possible.
  for (const group of groups) {
    for (const option of group.options) {
      assert.equal(option.spec.replace('refs/remotes/', ''), option.name);
    }
  }
});

test('baselineGroupHeading matches the Log menu\'s section headings', () => {
  // Same three sections, same wording: the Log's branch menu renders these as
  // `log.local`, `${log.remote}: origin`, `log.tags` (CommitListPane), so the two
  // menus that list the same refs read identically.
  const translate = (key: string) => ({ 'log.local': 'Local', 'log.remote': 'Remote', 'log.tags': 'Tags' })[key] ?? key;
  const [local, remote, tags] = baselineOptionGroups({
    local: [branch('main')],
    remotes: [remoteGroup('origin', 'main')],
    tags: [tag('v1')],
  });
  assert.equal(baselineGroupHeading(local, translate), 'Local');
  assert.equal(baselineGroupHeading(remote, translate), 'Remote: origin');
  assert.equal(baselineGroupHeading(tags, translate), 'Tags');
});

test('baselineOptionGroups drops empty groups instead of empty headings', () => {
  const tree: BranchTreeDto = { local: [], remotes: [remoteGroup('origin')], tags: [] };
  assert.deepEqual(baselineOptionGroups(tree), []);
  // Only the tags section survives a tree whose branches are all absent.
  const onlyTags: BranchTreeDto = { local: [], remotes: [], tags: [tag('v1')] };
  assert.deepEqual(baselineOptionGroups(onlyTags), [
    { labelKey: 'log.tags', options: [{ name: 'v1', spec: 'refs/tags/v1' }] },
  ]);
});

test('a tag and a local branch sharing a name produce options with different specs', () => {
  // THE collision bug the qualification prevents: rev-parse resolves a bare
  // name to the local branch, so if the tag option carried `release` as its
  // spec the label would name the tag while the content came from the branch.
  const tree: BranchTreeDto = { local: [branch('release')], remotes: [], tags: [tag('release')] };
  const groups = baselineOptionGroups(tree);
  assert.deepEqual(
    [groups[0].options[0], groups[1].options[0]],
    [
      { name: 'release', spec: 'release' },
      { name: 'release', spec: 'refs/tags/release' },
    ],
    'same display name, different specs',
  );
});

test('revisionOptionToBaseline carries the spec verbatim', () => {
  // The spec's qualification IS the meaning; any mapping here could undo it.
  assert.deepEqual(revisionOptionToBaseline({ name: 'main', spec: 'refs/remotes/origin/main' }), {
    type: 'revspec',
    spec: 'refs/remotes/origin/main',
  });
});

test('baselineHeading: the default pair prints a name and says nothing else', () => {
  // The bar's subject is the path; 「HEAD」 plus the engine's short hash is the whole
  // story, so the note key must be absent rather than a sentence explaining the
  // comparison every other surface of this app also shows.
  const head = 'a'.repeat(40);
  assert.deepEqual(baselineHeading({ stored: DEFAULT_BASELINE, reported: { baseline: { type: 'head' }, resolvedOid: head }, headOid: head }), {
    labelKey: 'commit.head',
    hash: 'aaaaaaaa',
  });
});

test('baselineHeading: an unborn HEAD is a state with its own sentence', () => {
  // The engine answers no id because there is no commit to name, and the diff
  // still renders — so no hash may be invented, and the note is the fact itself.
  assert.deepEqual(baselineHeading({ stored: DEFAULT_BASELINE, reported: { baseline: { type: 'head' } }, headOid: null }), {
    labelKey: 'commit.head',
    noteKey: 'diff.baselineUnborn',
  });
});

test('baselineHeading: a moved HEAD is named by the hash the ANSWER carries', () => {
  // The content on screen is the old comparison, so printing `headOid` would name
  // a commit whose bytes are not shown. The note is what tells the two apart.
  const read = 'b'.repeat(40);
  const now = 'c'.repeat(40);
  assert.deepEqual(baselineHeading({ stored: DEFAULT_BASELINE, reported: { baseline: { type: 'head' }, resolvedOid: read }, headOid: now }), {
    labelKey: 'commit.head',
    hash: 'bbbbbbbb',
    noteKey: 'diff.baselineMoved',
  });
  // No current HEAD to compare against (snapshot still loading) is NOT evidence of
  // a move, so the quiet form must survive: a note that appears while the app is
  // still reading would train the user to ignore it.
  assert.equal(
    baselineHeading({ stored: DEFAULT_BASELINE, reported: { baseline: { type: 'head' }, resolvedOid: read }, headOid: null }).noteKey,
    undefined,
  );
});

test('baselineHeading: an index baseline gets a noun, a note and no hash', () => {
  // `baseline_pair` answers `None` for the index because an index is not an object
  // with an id, so any hash here would be fabricated. The note is mandatory: the
  // index sits on the LEFT, i.e. the unstaged half, which is the opposite of what a
  // reader who has only seen the Staged tab expects.
  assert.deepEqual(baselineHeading({ stored: { type: 'index' }, reported: { baseline: { type: 'index' } }, headOid: 'd'.repeat(40) }), {
    labelKey: 'diff.baselineIndex',
    noteKey: 'diff.baselineIndexNote',
  });
});

test('baselineHeading: the reported answer wins over the stored request', () => {
  const read = 'e'.repeat(40);
  // A re-aim is in flight: the freshly requested revspec has no bytes on screen
  // yet, so the bar keeps naming the HEAD pair the visible content came from.
  // Printing `refs/tags/v9` here is the claim-before-content bug DESIGN.md 4.12
  // exists to stop.
  assert.deepEqual(
    baselineHeading({
      stored: { type: 'revspec', spec: 'refs/tags/v9' },
      label: 'v9',
      reported: { baseline: { type: 'head' }, resolvedOid: read },
      headOid: read,
    }),
    { labelKey: 'commit.head', hash: 'eeeeeeee' },
  );
  // The mirror case: the tab was stored at HEAD but the answer came from a
  // revision (a restored tab whose stored baseline is newer than its cached read).
  assert.deepEqual(
    baselineHeading({
      stored: DEFAULT_BASELINE,
      reported: { baseline: { type: 'revspec', spec: 'refs/tags/v9' }, resolvedOid: read },
      headOid: read,
    }),
    { text: 'refs/tags/v9', hash: 'eeeeeeee', noteKey: 'diff.baselineRevisionNote' },
  );
});

test('baselineHeading: a revision prints the picked label, else the spec', () => {
  const oid = 'f'.repeat(40);
  assert.deepEqual(
    baselineHeading({
      stored: { type: 'revspec', spec: 'refs/remotes/origin/main' },
      label: 'origin/main',
      reported: { baseline: { type: 'revspec', spec: 'refs/remotes/origin/main' }, resolvedOid: oid },
    }),
    { text: 'origin/main', hash: 'ffffffff', noteKey: 'diff.baselineRevisionNote' },
  );
  // A typed revspec has no label, and padding must not reach the bar.
  assert.deepEqual(
    baselineHeading({
      stored: { type: 'revspec', spec: 'HEAD~3' },
      label: '   ',
      reported: { baseline: { type: 'revspec', spec: 'HEAD~3' }, resolvedOid: oid },
    }),
    { text: 'HEAD~3', hash: 'ffffffff', noteKey: 'diff.baselineRevisionNote' },
  );
});

test('baselineHeading: an unresolved revision names the aim without a note', () => {
  // The read fails and the content area prints the engine's own sentence
  // (`compare.unknown_revision`); a second, weaker copy in the bar would be two
  // wordings of one failure. And with no resolved object there is no pair to
  // describe, so the note key must stay absent rather than claim one.
  assert.deepEqual(baselineHeading({ stored: { type: 'revspec', spec: 'refs/tags/gone' }, label: 'gone' }), {
    text: 'gone',
  });
  // Same while the first read is in flight: the spec is what the tab is aimed at,
  // which is honest; the pair is not yet.
  assert.deepEqual(
    baselineHeading({ stored: { type: 'revspec', spec: 'refs/tags/v1' }, reported: null }),
    { text: 'refs/tags/v1' },
  );
});

