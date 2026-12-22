/**
 * Contract tests for the host-key decision layer (DESIGN.md 2.11 首次联系确认,
 * 2.10.4 「SSH host key」 row). This is the one flow where being wrong in the
 * friendly direction is a support-ticket incident and being wrong in the safe
 * direction locks a user out of their own repository, so each arm is pinned
 * with the product reason next to it.
 *
 * DISCREPANCY REPORTED (not asserted as a promise): `acceptPlanOf`'s comment
 * (hostkeyFlow.ts:52-53) says returning null 「makes a double click
 * structurally impossible」. On disk the function is pure — two clicks with the
 * same probe both get a plan; the actual double-click guard is `busy` inside
 * HostKeyDialog's accept closure (HostKeyDialog.tsx:80). The tests below pin
 * the real behaviour and flag the comment for the owning agent.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import {
  acceptPlanOf,
  canAccept,
  displayStateOf,
  primaryOfferedKey,
  stashHostKeyRetry,
  takeHostKeyRetry,
} from '../lib/hostkeyFlow';
import type { HostKeyProbeDto, OfferedKeyDto } from '../api/types';

function offered(keyType: string): OfferedKeyDto {
  return {
    keyType,
    bits: 256,
    sha256: `SHA256:${keyType}-hash`,
    md5: `MD5:${keyType}-hash`,
    knownHostsLine: `github.com ${keyType} ${keyType}-base64`,
  };
}

/** Minimal probe: first contact with one offered key and no recorded lines. */
function probe(overrides: Partial<HostKeyProbeDto> = {}): HostKeyProbeDto {
  return {
    pattern: 'github.com',
    target: 'github.com:22',
    remote: 'origin',
    host: 'github.com',
    port: 22,
    possiblyAlias: false,
    state: 'first_contact',
    offered: [offered('ssh-ed25519')],
    recordedConflicts: [],
    ...overrides,
  };
}

test('displayStateOf maps each of the four dialog states from the minimal facts the dialog needs', () => {
  // The engine only says "something is recorded"; the dialog must not cry wolf
  // (man-in-the-middle banner) when the recorded lines all match the offered
  // ones — that race is an already-trusted key, not a changed identity
  // (hostkeyFlow.ts:15-21).
  assert.equal(displayStateOf(null), 'loading', 'a probe still in flight renders the loading state');
  assert.equal(displayStateOf(probe()), 'first_contact', 'state=first_contact maps through');
  assert.equal(
    displayStateOf(probe({ state: 'changed', recordedConflicts: [offered('ssh-rsa')] })),
    'changed',
    'a recorded line the offer does not contain is the changed-identity banner',
  );
  assert.equal(
    displayStateOf(probe({ state: 'changed', recordedConflicts: [] })),
    'already_recorded',
    'engine state=changed with empty conflicts is the trusted-between-refusal-and-probe race, not a change',
  );
});

test('primaryOfferedKey picks the engine-sorted first offer, never a recorded or missing one', () => {
  // The dialog confirms exactly one fingerprint; `offered` is already in
  // ssh-preference order from the engine, so UI-side re-sorting would drift.
  const sorted = probe({ offered: [offered('ssh-ed25519'), offered('ecdsa-sha2-nistp256')] });
  assert.equal(primaryOfferedKey(sorted)?.keyType, 'ssh-ed25519', 'the first offered key wins, order is the engine\'s');
  assert.equal(primaryOfferedKey(probe({ offered: [] })), null, 'noKeys means no key to confirm');
  assert.equal(primaryOfferedKey(null), null, 'loading has no primary yet');
});

test('canAccept stays true in changed: refusing a rotated host key would brick every SSH op for this repo', () => {
  // Product judgement (owner-decided, DESIGN 2.11): a legitimate key rotation
  // that cannot be accepted leaves the user unable to push/pull/fetch against
  // this remote at all — a support-ticket-level lockout, worse than the risk
  // the dialog manages. The MITM protection is the warning banner plus the
  // recorded-conflict details, not a disabled button. What must be refused is
  // `already_recorded`: there is no new key to accept and `record_host_key`
  // would re-`-R` and append the identical known_hosts line (hostkeyFlow.ts:35-37).
  assert.equal(
    canAccept(probe({ state: 'changed', recordedConflicts: [offered('ssh-rsa')] })),
    true,
    'a changed identity with an offered key must remain acceptable (rotation lockout is the worse failure)',
  );
  assert.equal(canAccept(probe()), true, 'first contact is the dialog\'s reason to exist');
  assert.equal(canAccept(probe({ state: 'changed', recordedConflicts: [] })), false, 'already_recorded would be a no-op duplicate append');
  assert.equal(canAccept(probe({ offered: [] })), false, 'nothing offered means nothing to write');
  assert.equal(canAccept(null), false, 'loading must not accept a key that is not there yet');
});

test('acceptPlanOf returns one door+target+line plan, or null for every arm with nothing to record', () => {
  // Exactly one record-host-key dispatch (design decision 2/4 — one line, no
  // snapshot, undo stays manual per 2.11); the line is the engine-provided
  // known_hosts format verbatim, never reassembled in the UI. The repository
  // door (`{ repoId }`) is the failure-dialog path; the URL door (`{ url }`) is
  // the clone-dialog path (DESIGN 2.10.4 「SSH host key」 repo-less refusal).
  const plan = acceptPlanOf(probe(), { repoId: 'r1' });
  assert.equal(plan?.door, 'repo', 'a repoId takes the recordHostKey command');
  assert.equal(plan?.target, 'r1', 'the plan carries the repo the dispatch targets');
  assert.equal(plan?.line, 'github.com ssh-ed25519 ssh-ed25519-base64', 'the plan carries the engine line verbatim');
  // URL door (DESIGN 2.10.4 clone refusal): the plan carries the URL verbatim so
  // the engine can rerun `insteadOf` before writing (hostkeyFlow.ts `AcceptPlan`).
  const urlPlan = acceptPlanOf(probe(), { url: 'git@github.com:foo/bar.git' });
  assert.equal(urlPlan?.door, 'url');
  assert.equal(urlPlan?.target, 'git@github.com:foo/bar.git');
  // A repoId wins when both are somehow present, because the repository door
  // resolves the ssh config / per-repo default through git itself; a URL is only
  // what the user typed (hostkeyFlow.ts acceptPlanOf).
  const both = acceptPlanOf(probe(), { repoId: 'r1', url: 'git@github.com:x/y.git' });
  assert.equal(both?.door, 'repo', 'repo door beats URL door');
  assert.equal(acceptPlanOf(probe(), null), null, 'no door means no dispatch target');
  assert.equal(acceptPlanOf(probe(), {}), null, 'an empty target cannot dispatch');
  assert.equal(acceptPlanOf(null, { repoId: 'r1' }), null, 'loading means nothing to record yet');
  assert.equal(acceptPlanOf(probe({ offered: [] }), { repoId: 'r1' }), null, 'noKeys means nothing to record');
  assert.equal(acceptPlanOf(probe({ state: 'changed', recordedConflicts: [] }), { repoId: 'r1' }), null, 'already_recorded means nothing new to record');
});

test('acceptPlanOf is pure: repeated calls with the same probe all return a plan (the double-click guard lives in the dialog, not here)', () => {
  // See the header: the comment claims structural double-click immunity, the
  // code does not drain anything. Pinned as-is so a future refactor that DOES
  // drain (silently making the second accept of a slow double click a no-op
  // mid-write) has to come here on purpose and update this expectation.
  const p = probe();
  assert.notEqual(acceptPlanOf(p, { repoId: 'r1' }), null, 'first click gets a plan');
  assert.notEqual(acceptPlanOf(p, { repoId: 'r1' }), null, 'second click also gets a plan (dialog busy flag is what stops the second dispatch)');
});

test('the retry slot takes nothing without a stash, drains on take, and a newer stash overwrites the older', () => {
  // Module-side single slot because the uiStore hostKey variant carries no
  // callback (hostkeyFlow.ts:62-68). Drain-on-take stops a dialog reopened
  // later replaying an old retry; overwrite stops a stale retry from winning
  // after the failure dialog stashed a fresher one.
  // The slot is shared module state: every case drains it on entry and exit so
  // test order (which node:test does not guarantee as a contract) cannot leak.
  takeHostKeyRetry(); // clear before
  assert.equal(takeHostKeyRetry(), null, 'take without a stash yields null');
  const first = async () => 'first';
  stashHostKeyRetry(first);
  assert.equal(takeHostKeyRetry(), first, 'the stashed retry comes back unchanged');
  assert.equal(takeHostKeyRetry(), null, 'take drains the slot — a second take gets nothing');
  const older = async () => 'older';
  const newer = async () => 'newer';
  stashHostKeyRetry(older);
  stashHostKeyRetry(newer);
  assert.equal(takeHostKeyRetry(), newer, 'a newer stash overwrites the older one');
  takeHostKeyRetry(); // clear after
});
