import assert from 'node:assert/strict';
import test from 'node:test';
import { resources } from '../../i18n/resources';
import {
  BRANCH_RAIL_EXCLUDED,
  BRANCH_RAIL_ITEM_IDS,
  BRANCH_RAIL_TAIL_IDS,
  buildBranchRail,
  collapseAction,
} from '../branchRail';

/** A pane with a checked-out branch, several siblings, a real repo, in the desktop shell. */
const healthy = {
  headBranch: 'main',
  otherLocalCount: 2,
  hasWorkingTree: true,
  isDesktop: true,
};

const byId = (id: string) => {
  const item = buildBranchRail(healthy, 'collapse').find((entry) => entry.id === id);
  assert.ok(item, `rail has no ${id}`);
  return item;
};

test('rail publishes a fixed strip order so muscle memory survives refactors', () => {
  assert.deepEqual(
    buildBranchRail(healthy, 'collapse').map((item) => item.id),
    [...BRANCH_RAIL_ITEM_IDS],
  );
});

test('the tail renders after the work verbs in DOM order', () => {
  // The component renders the tail as a second flex child *after* the main one
  // (that is what pins it to the bottom edge), and its keyboard handler focuses
  // by index into a flat DOM query — so a tail id sorting before a main id would
  // silently point every arrow key at the wrong button.
  const main = BRANCH_RAIL_ITEM_IDS.filter((id) => !BRANCH_RAIL_TAIL_IDS.includes(id));
  assert.deepEqual([...main, ...BRANCH_RAIL_TAIL_IDS], [...BRANCH_RAIL_ITEM_IDS]);
});

test('every rail id has copy and none duplicates an excluded row verb', () => {
  const rail = buildBranchRail(healthy, 'collapse');
  for (const item of rail) {
    assert.match(item.labelKey, /^[a-z][a-zA-Z]*\.[a-zA-Z]+$/, `${item.id} needs an i18n key, not prose`);
    assert.equal(rail.filter((entry) => entry.id === item.id).length, 1, `${item.id} rendered twice`);
  }
  // The excluded verbs are named by the design (`:134`), so the table must still
  // cover them: dropping a row here silently re-opens a settled decision.
  const covered = new Set(BRANCH_RAIL_EXCLUDED.map((entry) => entry.verb));
  for (const verb of ['checkout', 'delete', 'merge/rebase', 'favorite', 'search', 'refresh']) {
    assert.ok(covered.has(verb), `${verb} is no longer accounted for`);
  }
  for (const entry of BRANCH_RAIL_EXCLUDED) {
    assert.ok(entry.reason.length > 10, `${entry.verb} needs a reason, not a shrug`);
    assert.ok(!BRANCH_RAIL_ITEM_IDS.includes(entry.verb as (typeof BRANCH_RAIL_ITEM_IDS)[number]));
  }
});

test('constructive and utility verbs never refuse', () => {
  // Create-branch, create-tag, collapse and the options menu are ungated: the
  // options icon opens its own pane menu (spec 4.4 · DESIGN.md D187), never a
  // disabled state, so it must join the ungated set.
  for (const id of ['newBranch', 'newTag', 'collapse', 'options']) {
    const empty = buildBranchRail(
      { headBranch: null, otherLocalCount: 0, hasWorkingTree: false, isDesktop: false },
      'expand',
    ).find((item) => item.id === id);
    assert.ok(empty && !empty.disabled, `${id} refuses on an empty pane`);
  }
});

test('compare refuses detached HEAD and an only-branch repository with distinct reasons', () => {
  const detached = buildBranchRail({ ...healthy, headBranch: null }, 'collapse').find((i) => i.id === 'compare');
  assert.ok(detached?.disabled);
  assert.equal(detached.hintKey, 'compare.menuDetachedHint');

  const alone = buildBranchRail({ ...healthy, otherLocalCount: 0 }, 'collapse').find((i) => i.id === 'compare');
  assert.ok(alone?.disabled);
  assert.equal(alone.hintKey, 'compare.menuNoOtherHint');

  assert.ok(!byId('compare').disabled && byId('compare').hintKey === undefined);
});

test('reveal states the environment refusal before the repository refusal', () => {
  const web = buildBranchRail({ ...healthy, isDesktop: false }, 'collapse').find((i) => i.id === 'reveal');
  assert.ok(web?.disabled);
  assert.equal(web.hintKey, 'app.tauriOnlyAction');

  const noRoot = buildBranchRail({ ...healthy, hasWorkingTree: false }, 'collapse').find((i) => i.id === 'reveal');
  assert.ok(noRoot?.disabled);
  assert.equal(noRoot.hintKey, 'branch.railRevealNoRepo');

  // Both refusals at once must still name the environment: the user in a browser
  // build would otherwise be told to open a repository they already have open.
  const both = buildBranchRail({ ...healthy, isDesktop: false, hasWorkingTree: false }, 'collapse').find(
    (i) => i.id === 'reveal',
  );
  assert.equal(both?.hintKey, 'app.tauriOnlyAction');

  assert.ok(!byId('reveal').disabled);
});

test('every disabled item carries exactly one reason and no enabled item carries one', () => {
  const states = [
    healthy,
    { headBranch: null, otherLocalCount: 2, hasWorkingTree: true, isDesktop: true },
    { headBranch: 'main', otherLocalCount: 0, hasWorkingTree: true, isDesktop: true },
    { headBranch: 'main', otherLocalCount: 2, hasWorkingTree: false, isDesktop: true },
    { headBranch: null, otherLocalCount: 0, hasWorkingTree: false, isDesktop: false },
  ];
  for (const state of states) {
    for (const item of buildBranchRail(state, 'collapse')) {
      if (item.disabled) assert.ok(item.hintKey, `${item.id} is greyed with no stated reason`);
      else assert.equal(item.hintKey, undefined, `${item.id} explains a refusal it does not make`);
    }
  }
});

test('collapse flips to expand only once every section is already folded', () => {
  assert.equal(collapseAction({ local: true, remotes: true, tags: true }), 'collapse');
  assert.equal(collapseAction({ local: false, remotes: true, tags: true }), 'collapse');
  assert.equal(collapseAction({ local: true, remotes: false, tags: false }), 'collapse');
  assert.equal(collapseAction({ local: false, remotes: false, tags: false }), 'expand');

  const collapsed = buildBranchRail(healthy, 'expand').find((i) => i.id === 'collapse');
  assert.equal(collapsed?.labelKey, 'log.expandAll');
  assert.equal(byId('collapse').labelKey, 'log.collapseAll');
});

test('every copy key resolves in both shipped locales', () => {
  // `scripts/check-i18n.mjs` scans literal t('…') calls (see its header) and is
  // structurally blind to keys living in a data table like this one, so a typo
  // here would render a raw key on screen and pass every gate. Resolving against
  // the real resources catalog is the only thing that catches it.
  const states = [
    healthy,
    { headBranch: null, otherLocalCount: 2, hasWorkingTree: true, isDesktop: true },
    { headBranch: 'main', otherLocalCount: 0, hasWorkingTree: true, isDesktop: true },
    { headBranch: 'main', otherLocalCount: 2, hasWorkingTree: false, isDesktop: true },
    { headBranch: 'main', otherLocalCount: 2, hasWorkingTree: true, isDesktop: false },
  ];
  const keys = new Set<string>();
  for (const state of states) {
    for (const mode of ['collapse', 'expand'] as const) {
      for (const item of buildBranchRail(state, mode)) {
        keys.add(item.labelKey);
        if (item.hintKey) keys.add(item.hintKey);
      }
    }
  }
  // The aria name lives in the component, not the table, so it must be listed
  // here or a rename would ship an untranslated toolbar label to screen readers.
  keys.add('branch.railAria');
  for (const [locale, bundle] of Object.entries(resources)) {
    const catalog = bundle.translation as unknown as Record<string, Record<string, string>>;
    for (const key of keys) {
      const [ns, leaf] = key.split('.');
      const value = catalog[ns]?.[leaf];
      assert.equal(typeof value, 'string', `${key} is missing from ${locale}`);
      assert.ok(value.length > 0, `${key} is blank in ${locale}`);
      assert.notEqual(value, key, `${key} would render its own key in ${locale}`);
    }
  }
});
