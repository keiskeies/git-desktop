/**
 * The UI half of the round-169 split: a credential helper that could not run is
 * its own failure (`E_CREDENTIAL_HELPER_FAILED` / `error.credential_helper_failed`,
 * `recovery.action.type = no_safe_action`), and it must NOT open the login dialog.
 *
 * Before the split the sync lane classified these blocks as `E_*_AUTH`, and
 * every consumer below keyed on that — so an MSYS runtime that died at Low
 * integrity sent the user to a credential form whose save path runs through the
 * same helper that never started. Pinned here are the three auth affordances and
 * the recovery gate: none of them may claim the new failure, while a real
 * `E_PUSH_AUTH` keeps opening the dialog (negative control).
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { offerCredentialLogin, offerCredentialLoginFor, offerCredentialLoginForFailed } from '../authOps';
import { offerRecovery } from '../recoveryOps';
import { useUiStore } from '../../store/uiStore';

const helperFailure = {
  code: 'E_CREDENTIAL_HELPER_FAILED',
  messageKey: 'error.credential_helper_failed',
  recovery: {
    actionKey: 'recovery.none',
    destructive: false,
    action: { type: 'no_safe_action' as const },
  },
  remote: 'origin',
};

test('a credential-helper failure never opens the login dialog on any auth channel', () => {
  useUiStore.getState().closeDialog();
  const retry = () => undefined;

  assert.equal(offerCredentialLogin(helperFailure, retry), false);
  assert.equal(offerCredentialLoginFor({ messageKey: helperFailure.messageKey, remote: 'origin' }, retry), false);
  assert.equal(
    offerCredentialLoginForFailed([{ messageKey: helperFailure.messageKey, remote: 'origin' }], retry),
    false,
  );
  assert.equal(useUiStore.getState().dialog, null, 'no credential dialog may be left in the single slot');
});

test('a credential-helper failure opens no recovery modal either (no_safe_action)', () => {
  useUiStore.getState().closeDialog();
  assert.equal(offerRecovery(helperFailure, { repoId: 'r1', operation: 'failure.op.push' }), false);
  assert.equal(useUiStore.getState().dialog, null);
});

test('negative control: a real auth refusal still opens the credential dialog', () => {
  useUiStore.getState().closeDialog();
  const auth = {
    code: 'E_PUSH_AUTH',
    messageKey: 'push.auth_failed',
    recovery: {
      actionKey: 'recovery.retry_with_auth',
      destructive: false,
      action: { type: 'retry_with_authentication' as const },
    },
    remote: 'origin',
  };
  assert.equal(offerCredentialLogin(auth, () => undefined), true);
  const dialog = useUiStore.getState().dialog;
  assert.equal(dialog?.kind, 'credential');
  useUiStore.getState().closeDialog();
  assert.equal(offerCredentialLoginFor({ messageKey: 'push.auth_failed', remote: 'origin' }, () => undefined), true);
  useUiStore.getState().closeDialog();
});
