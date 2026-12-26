/**
 * DESIGN.md 5.3 BranchPane direct commands. The pure plans pin the two facts the
 * UI could get subtly wrong: which OID `startRebase.upstream` must carry, and
 * that a missing local branch for a remote row is an explicit create-tracking plan.
 * The wiring assertions keep the two entries attached to those plans and pin that
 * Show Diff with Working Tree stays read-only/ungated while the composite row
 * returns before any dispatch when its gate is closed.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import {
  checkoutRebaseGate,
  planCheckoutAndRebase,
  planRemoteCheckoutAndRebase,
  REMOTE_CREATE_CONFIRM_KEYS,
} from '../branchRebase';
import {
  branch_en, branch_zh, branch_zhTW, branch_jaJP, branch_koKR,
  branch_deDE, branch_frFR, branch_esES, branch_ruRU,
} from '../../i18n/locales/branch';

// Minimal DAG:      a1            (common root, on both branches)
//                  /  \
//      C (HEAD): c1    B (selected): b1 -> b2 -> b3
// current branch C is at c1; B's tip is b3.
const a1 = 'a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1';
const c1 = 'c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1';
const b3 = 'b3b3b3b3b3b3b3b3b3b3b3b3b3b3b3b3b3b3b3b3';
void a1;

test('current C, selected B: startRebase replays B onto C\'s frozen tip OID', () => {
  const plan = planCheckoutAndRebase({
    currentHead: 'C',
    currentHeadId: c1,
    targetName: 'B',
    targetOid: b3,
  });
  assert.equal(plan.kind, 'ready');
  if (plan.kind !== 'ready') return;
  assert.equal(plan.checkoutName, 'B');
  // git rebase <upstream> replays HEAD commits not reachable from upstream onto
  // upstream's tip: upstream = C's tip c1, newBase (--onto) = null, todo = null.
  // B commits b1..b3 are not reachable from c1, so they land on c1; nothing
  // reachable from c1 is replayed. Using B's tip or the name 'C' would be wrong.
  assert.equal(plan.rebase.upstream, c1);
  assert.equal(plan.rebase.newBase, null);
  assert.equal(plan.rebase.todo, null);
  assert.notEqual(plan.rebase.upstream, b3);
});

test('gate precedence: opsBlocked answers before anything else and never dispatches', () => {
  const g = checkoutRebaseGate({
    opsBlocked: true,
    currentHead: 'C',
    currentHeadId: c1,
    targetName: 'B',
    targetOid: b3,
    headProtected: false,
    targetProtected: false,
  });
  assert.equal(g.blocked, 'opsBlocked');
  assert.equal(g.hintKey, 'conflict.blocksCommit');
});

test('gate: detached, protected HEAD, protected target and self all stay disabled with a hint', () => {
  const base = {
    opsBlocked: false,
    currentHead: 'C',
    currentHeadId: c1,
    targetName: 'B',
    targetOid: b3,
    headProtected: false,
    targetProtected: false,
  };
  assert.equal(checkoutRebaseGate({ ...base, currentHead: null, currentHeadId: null }).blocked, 'detached');
  assert.equal(checkoutRebaseGate({ ...base, headProtected: true }).blocked, 'headProtected');
  // B becomes HEAD after the checkout; start_rebase refuses protected HEAD.
  assert.equal(checkoutRebaseGate({ ...base, targetProtected: true }).hintKey, 'branch.checkoutAndRebaseTargetProtected');
  assert.equal(checkoutRebaseGate({ ...base, targetName: 'C' }).blocked, 'self');
  assert.equal(checkoutRebaseGate({ ...base, targetOid: c1 }).blocked, 'self');
  assert.equal(checkoutRebaseGate(base).blocked, null);
});

test('remote branch with no local namesake: an explicit confirmation-gated create-tracking plan, not a silent checkout', () => {
  const plan = planRemoteCheckoutAndRebase({
    remote: 'origin',
    branchName: 'feature',
    remoteTipOid: b3,
    localNames: ['main', 'C'],
    currentHead: 'C',
    currentHeadId: c1,
  });
  assert.equal(plan.kind, 'create-local-tracking');
  if (plan.kind !== 'create-local-tracking') return;
  assert.equal(plan.requiresConfirmation, true);
  assert.equal(plan.localName, 'feature');
  assert.equal(plan.at, b3);
  assert.equal(plan.checkout, true);
  assert.equal(plan.upstreamTracking, 'origin/feature');
  assert.equal(plan.rebase.upstream, c1);
  assert.equal(plan.rebase.newBase, null);
  assert.equal(plan.rebase.todo, null);
  assert.equal(REMOTE_CREATE_CONFIRM_KEYS.title, 'branch.checkoutAndRebaseCreateTitle');
  assert.equal(REMOTE_CREATE_CONFIRM_KEYS.body, 'branch.checkoutAndRebaseCreateBody');
});

test('remote branch whose local namesake exists must reuse it, never create another', () => {
  const plan = planRemoteCheckoutAndRebase({
    remote: 'origin',
    branchName: 'feature',
    remoteTipOid: b3,
    localNames: ['feature'],
    currentHead: 'C',
    currentHeadId: c1,
  });
  assert.equal(plan.kind, 'existing-local');
  if (plan.kind !== 'existing-local') return;
  assert.equal(plan.localName, 'feature');
  assert.equal(plan.rebase.upstream, c1);
});

test('detached HEAD has no frozen current branch to rebase onto', () => {
  assert.deepEqual(
    planCheckoutAndRebase({ currentHead: null, currentHeadId: null, targetName: 'B', targetOid: b3 }),
    { kind: 'blocked', reason: 'detached' },
  );
  assert.deepEqual(
    planRemoteCheckoutAndRebase({
      remote: 'origin',
      branchName: 'feature',
      remoteTipOid: b3,
      localNames: [],
      currentHead: null,
      currentHeadId: null,
    }),
    { kind: 'blocked', reason: 'detached' },
  );
});

test('self target is blocked: selecting the branch already at HEAD\'s tip is meaningless', () => {
  const plan = planCheckoutAndRebase({ currentHead: 'C', currentHeadId: c1, targetName: 'C', targetOid: c1 });
  assert.deepEqual(plan, { kind: 'blocked', reason: 'self' });
  const sameTip = planCheckoutAndRebase({ currentHead: 'C', currentHeadId: c1, targetName: 'alias', targetOid: c1 });
  assert.deepEqual(sameTip, { kind: 'blocked', reason: 'self' });
});

const paneSource = fs.readFileSync(
  path.resolve(import.meta.dirname, '../../components/log/BranchPane.tsx'),
  'utf8',
);

test('Show Diff with Working Tree opens compareLocal with the row\'s rev id (local and remote rows)', () => {
  assert.match(paneSource, /const showWorkingTreeDiff = \(branch: BranchDto\) => \{\s*openDialog\(\{ kind: 'compareLocal', rev: branch\.id \}\);/);
  // Two menu builders carry the entry: localMenu and remoteBranchMenu.
  assert.equal((paneSource.match(/id: 'show-diff-with-working-tree'/g) ?? []).length, 2);
  // Read-only row: the item literal must not gain disabled/hint gates.
  const at = paneSource.indexOf("id: 'show-diff-with-working-tree'");
  const rowLiteral = paneSource.slice(at, paneSource.indexOf('})', at));
  assert.doesNotMatch(rowLiteral, /disabled|hint|opsBlocked|protected/);
});

test('Checkout and Rebase onto <current>: the plan feeds the shared rebase helper', () => {
  assert.match(paneSource, /planCheckoutAndRebase\(\{/);
  assert.match(paneSource, /void checkoutLocalThenRebase\(repoId, plan\.checkoutName, plan\.rebase, startedAtMs\)/);
  assert.match(paneSource, /type: 'startRebase', repoId, \.\.\.rebase/);
});

test('Checkout and Rebase onto <current>: the gate returns before any mutation', () => {
  assert.match(paneSource, /const gate = checkoutRebaseGate\(\{/);
  assert.match(paneSource, /if \(gate\.blocked\) return;/);
  const at = paneSource.indexOf('const checkoutAndRebase = (branch: BranchDto) => {');
  assert.ok(at > -1);
  const body = paneSource.slice(at, at + 1800);
  const gateAt = body.indexOf('checkoutRebaseGate({');
  assert.ok(gateAt > -1);
  assert.ok(body.indexOf('if (gate.blocked) return;') > gateAt);
  assert.ok(body.indexOf('if (gate.blocked) return;') < body.indexOf('checkoutLocalThenRebase('));
  assert.ok(gateAt < body.indexOf('Date.now()'));
});

test('remote missing local namesake: explicit confirm gates createBranch + setUpstream; existing local takes smart checkout', () => {
  assert.match(paneSource, /planRemoteCheckoutAndRebase\(\{/);
  const at = paneSource.indexOf('const checkoutAndRebaseRemote = (remote: string, branch: BranchDto) => {');
  assert.ok(at > -1);
  const body = paneSource.slice(at, at + 5000);
  const confirmAt = body.indexOf('modal.confirm({');
  const dispatchAt = body.indexOf("type: 'createBranch'");
  assert.ok(confirmAt > -1 && dispatchAt > confirmAt, 'createBranch must sit inside the confirm');
  assert.ok(dispatchAt > body.indexOf('onOk: async () => {'));
  assert.match(body, /at: plan\.at,/);
  assert.match(body, /upstream: plan\.upstreamTracking,/);
  assert.ok(body.indexOf("if (plan.kind === 'existing-local')") < confirmAt);
});

test('every new branch copy key resolves in all nine locales', () => {
  const locales = [branch_en, branch_zh, branch_zhTW, branch_jaJP, branch_koKR, branch_deDE, branch_frFR, branch_esES, branch_ruRU] as Record<string, string>[];
  const keys = [
    'showDiffWithWorkingTree',
    'checkoutAndRebaseOnto',
    'checkoutAndRebaseTargetProtected',
    'checkoutAndRebaseCreateTitle',
    'checkoutAndRebaseCreateBody',
    'checkoutAndRebaseCreateOk',
  ];
  for (const locale of locales) {
    for (const key of keys) {
      assert.ok(typeof locale[key] === 'string' && locale[key].length > 0, `${key} missing`);
    }
    assert.match(locale.checkoutAndRebaseOnto, /\{\{branch\}\}/);
    for (const param of ['name', 'remote', 'current']) {
      assert.ok(locale.checkoutAndRebaseCreateBody.includes(`{{${param}}}`), `body lacks ${param}`);
    }
  }
});

test('the create-tracking confirmation names the missing local branch and the new tracking branch', () => {
  assert.match(branch_en.checkoutAndRebaseCreateBody, /No local branch «\{\{name\}\}» exists/);
  assert.match(branch_en.checkoutAndRebaseCreateBody, /tracking branch/);
  assert.match(branch_en.checkoutAndRebaseCreateBody, /rebased onto «\{\{current\}\}»/);
});

