/**
 * The host-key decision judgements (DESIGN.md 2.10.4 / 2.11), kept in
 * `lib/hostkeyFlow` precisely so they are testable: `HostKeyDialog` is a
 * presentational component and this UI has no renderer. What is pinned here
 * is the probe-to-display mapping (including the already-recorded race the
 * engine's two-state `state` cannot express on its own), what one accept
 * click dispatches, and the retry stash the failure dialog uses to hand its
 * operation over to the fingerprint dialog.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import {
  acceptPlanOf,
  canAccept,
  cloneHostKeyRefusal,
  cloneHostKeyRefusalWith,
  displayStateOf,
  primaryOfferedKey,
  stashHostKeyRetry,
  takeHostKeyRetry,
} from '../hostkeyFlow';
import { recoveryDescriptorOf } from '../recoveryOps';
import { useUiStore } from '../../store/uiStore';
import type { HostKeyProbeDto, OfferedKeyDto } from '../../api/types';

const key = (type: string, line?: string): OfferedKeyDto => ({
  keyType: type,
  bits: type === 'ssh-rsa' ? 3072 : 256,
  sha256: `SHA256:${type}-fp`,
  md5: `MD5:${type}-fp`,
  knownHostsLine: line ?? `github.com ${type} ${type}-base64`,
});

const probe = (over: Partial<HostKeyProbeDto> = {}): HostKeyProbeDto => ({
  pattern: 'github.com',
  target: 'github.com',
  remote: 'origin',
  host: 'github.com',
  port: 22,
  possiblyAlias: false,
  state: 'first_contact',
  offered: [key('ssh-ed25519')],
  recordedConflicts: [],
  ...over,
});

test('displayStateOf: loading, first contact, and the changed/recorded split', () => {
  assert.equal(displayStateOf(null), 'loading');
  assert.equal(displayStateOf(probe()), 'first_contact');
  // The engine's `changed` means only "something is recorded" (the adapter
  // sets it from recorded lines, cli.rs); conflicts are what make it a real
  // changed identity — and the man-in-the-middle warning — rather than a race.
  assert.equal(displayStateOf(probe({ state: 'changed', recordedConflicts: [key('ssh-rsa')] })), 'changed');
  assert.equal(displayStateOf(probe({ state: 'changed', recordedConflicts: [] })), 'already_recorded');
});

test('primaryOfferedKey / canAccept: one key, and never a no-op write', () => {
  // The engine pre-sorts by ssh's own preference; the dialog shows index 0.
  const sorted = probe({ offered: [key('ssh-ed25519'), key('ssh-rsa')] });
  assert.equal(primaryOfferedKey(sorted)?.keyType, 'ssh-ed25519');
  assert.equal(primaryOfferedKey(null), null);
  assert.equal(canAccept(probe()), true);
  assert.equal(canAccept(probe({ offered: [] })), false);
  // Accepting an already-recorded identical line would `-R` and re-append it —
  // a known_hosts write the user gets no information from.
  assert.equal(canAccept(probe({ state: 'changed', recordedConflicts: [] })), false);
  // A *changed* key is still acceptable (that is the whole point of 2.11),
  // with the stronger warning.
  assert.equal(canAccept(probe({ state: 'changed', recordedConflicts: [key('ssh-rsa')] })), true);
});

test('acceptPlanOf: exactly one recordHostKey line, or structurally nothing', () => {
  assert.deepEqual(acceptPlanOf(probe(), { repoId: 'r1' }), {
    door: 'repo',
    target: 'r1',
    line: 'github.com ssh-ed25519 ssh-ed25519-base64',
  });
  // The clone door answers the same question with an address instead of a
  // repository (DESIGN.md 2.10.4 repo-less refusal), so the plan says which of
  // the two record commands to dispatch — the dialog must not guess.
  assert.deepEqual(acceptPlanOf(probe(), { url: 'git@github.com:a/b.git' }), {
    door: 'url',
    target: 'git@github.com:a/b.git',
    line: 'github.com ssh-ed25519 ssh-ed25519-base64',
  });
  // No repository, no probe (still loading), or nothing acceptable → no plan,
  // which is what makes a double accept impossible rather than merely hidden.
  assert.equal(acceptPlanOf(probe(), null), null);
  assert.equal(acceptPlanOf(probe(), {}), null);
  assert.equal(acceptPlanOf(null, { repoId: 'r1' }), null);
  assert.equal(acceptPlanOf(probe({ offered: [] }), { repoId: 'r1' }), null);
  assert.equal(acceptPlanOf(probe({ state: 'changed', recordedConflicts: [] }), { repoId: 'r1' }), null);
});

test('host-key retry stash: read-on-drain, so an old retry cannot replay', () => {
  assert.equal(takeHostKeyRetry(), null);
  const retry = async () => 'replayed';
  stashHostKeyRetry(retry);
  assert.equal(takeHostKeyRetry(), retry);
  // Drained: a dialog opened later without a failure context finds nothing.
  assert.equal(takeHostKeyRetry(), null);
});

test('recovery review_host_key hands off to the dialog and carries the retry', async () => {
  useUiStore.getState().closeDialog();
  const meta = { actionKey: 'recovery.review_host_key', destructive: false };
  let retries = 0;
  const descriptor = recoveryDescriptorOf(
    { type: 'review_host_key' },
    { repoId: 'r1', remote: 'upstream', retry: async () => void (retries += 1) },
    meta,
  );
  assert.notEqual(descriptor.run, null);
  assert.equal(descriptor.guidanceKey, 'failure.guidance.hostKey');
  assert.equal(descriptor.stepsKey, undefined);

  const result = await descriptor.run!();
  // The single dialog slot moved to the fingerprint dialog with the *named*
  // remote (null is allowed and resolved engine-side — the UI never mints
  // "origin"), and the retry travelled through the stash, not the store.
  assert.deepEqual(result, { kind: 'handoff' });
  assert.deepEqual(useUiStore.getState().dialog, { kind: 'hostKey', repoId: 'r1', remote: 'upstream' });
  const retry = takeHostKeyRetry();
  assert.notEqual(retry, null);
  await retry!();
  assert.equal(retries, 1);
  useUiStore.getState().closeDialog();
});

test('recovery review_host_key without a repository keeps the manual lane', () => {
  // The failure dialog's door is repository-scoped: it has a `repoId` to dispatch
  // `probeHostKey` against and nothing else. The repo-less lane exists (the Clone
  // dialog probes the address itself via `cloneHostKeyRefusal` + `probeHostKeyUrl`)
  // but it is *not* reachable from here — a failure that reaches this descriptor
  // came from a chrome surface with a repository, and one that has only an address
  // never calls `offerRecovery` at all. So the manual shape stays for a genuinely
  // identifier-less failure rather than silently becoming a probe with no target.
  const descriptor = recoveryDescriptorOf(
    { type: 'review_host_key' },
    { repoId: null },
    { actionKey: 'recovery.none', destructive: false },
  );
  assert.deepEqual(descriptor, {
    actionKey: 'recovery.none',
    destructive: false,
    run: null,
    guidanceKey: 'failure.guidance.manualOnly',
    stepsKey: 'failure.steps.reviewHostKey',
  });
});

/** The smallest failure the clone lane can reject with (engine shape, `toApiError` input). */
const cloneFailure = (over: Record<string, unknown> = {}): Record<string, unknown> => ({
  code: 'E_CLONE_FAILED',
  messageKey: 'clone.failed',
  recovery: { actionKey: 'recovery.review_host_key', destructive: false, action: { type: 'review_host_key' } },
  ...over,
});

test('cloneHostKeyRefusal reads the recovery descriptor, not prose', () => {
  // Detection is the engine's machine-readable channel (DESIGN.md 2.10.4
  // 「可执行动作」). Matching `messageKey` or English prose would false-negative on
  // another locale and on any errorscan rule reorder (hostkeyFlow.ts).
  assert.equal(cloneHostKeyRefusal(cloneFailure({ remote: 'git@github.com:a/b.git' })), 'git@github.com:a/b.git');
  // Not a host-key refusal → null, so the caller keeps its existing treatment
  // (auth failure expands the credential section; network failure stays a line).
  assert.equal(cloneHostKeyRefusal(cloneFailure({ recovery: { actionKey: 'k', destructive: false, action: { type: 'open_credentials' } }, remote: 'x' })), null);
  assert.equal(cloneHostKeyRefusal(cloneFailure({ recovery: undefined })), null);
  // A recognisable failure that named no URL: nothing to probe, and inventing one
  // from prose would probe a host the clone may not have contacted.
  assert.equal(cloneHostKeyRefusal(cloneFailure()), null);
  // An empty-string remote is the engine saying "no remote", not a probeable
  // address (the DTO field is `Option<String>`; `toApiError` keeps only strings).
  assert.equal(cloneHostKeyRefusal(cloneFailure({ remote: '' })), null);
  // A non-ApiError rejection (transport string, cancel) is not a refusal.
  assert.equal(cloneHostKeyRefusal('boom'), null);
});

test('cloneHostKeyRefusalWith: the engine\'s URL wins, the caller\'s fills the gap', () => {
  const typed = 'git@github.com:typed/repo.git';
  // An `insteadOf` rewrite must stay visible: git contacted the rewritten host, so
  // the fingerprint belongs to *that* host (hostkeyFlow.ts cloneHostKeyRefusalWith).
  assert.equal(
    cloneHostKeyRefusalWith(cloneFailure({ remote: 'git@github.com:rewritten/repo.git' }), typed),
    'git@github.com:rewritten/repo.git',
  );
  assert.equal(cloneHostKeyRefusalWith(cloneFailure(), typed), typed, 'no engine URL means the caller\'s own address');
  assert.equal(cloneHostKeyRefusalWith(cloneFailure(), '  '), null, 'a blank fallback is no address either');
  assert.equal(cloneHostKeyRefusalWith(cloneFailure({ recovery: undefined }), typed), null, 'not a refusal means null even with a fallback');
});
