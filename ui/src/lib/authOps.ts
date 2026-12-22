import { toApiError } from '../api/commands';
import { useUiStore } from '../store/uiStore';

/**
 * The engine's auth diagnostic codes — one per network verb (verified against
 * `core/src/adapters/cli.rs`). Codes are matched next to message keys because
 * an auth failure reaches the UI on two channels: a rejected dispatch carries
 * `ApiError.code`, while a fetch that runs on past a refused remote reports it
 * as a *value* (`FailedRemoteDto.messageKey`) inside an otherwise successful
 * result. Both channels must open the login dialog; a UI that only watches
 * throws would toast-and-forget the most common auth case of all.
 */
const AUTH_CODES = new Set(['E_PUSH_AUTH', 'E_FETCH_AUTH', 'E_PULL_AUTH', 'E_CLONE_AUTH']);
const AUTH_KEYS = new Set(['push.auth_failed', 'fetch.auth_failed', 'pull.auth_failed', 'clone.auth_failed']);

/**
 * Opens the credential dialog for a rejected operation. Returns true when the
 * dialog owns the failure — callers keep their existing error handling for
 * every other code. `retry` re-runs exactly the operation that failed, so a
 * partially-done compound command (commit-and-push) must pass a narrower
 * closure rather than replaying itself wholesale.
 */
export function offerCredentialLogin(error: unknown, retry: () => void): boolean {
  const apiError = toApiError(error);
  if (!AUTH_CODES.has(apiError.code) && !AUTH_KEYS.has(apiError.messageKey)) return false;
  useUiStore.getState().openDialog({
    kind: 'credential',
    // The engine names the remote whenever the operation targeted one; guessing
    // here could save a working credential to a different host of the same repo.
    remote: apiError.remote ?? null,
    retry,
  });
  return true;
}

/**
 * The same decision for a failure carried as a result value: `pushError` on a
 * push whose commit already landed, or one entry of a fetch's `failed` list.
 * Only the message key is available on the fetch path, so the key decides.
 */
export function offerCredentialLoginFor(
  failure: { messageKey: string; remote?: string | null },
  retry: () => void,
): boolean {
  if (!AUTH_KEYS.has(failure.messageKey)) return false;
  useUiStore.getState().openDialog({ kind: 'credential', remote: failure.remote ?? null, retry });
  return true;
}

/**
 * A fetch that ran on past refused remotes reports them as values inside an
 * otherwise successful result. One dialog per run: the first refused remote
 * opens it, and its name preselects the remote the login will target.
 */
export function offerCredentialLoginForFailed(
  failed: readonly { messageKey: string; remote?: string }[],
  retry: () => void,
): boolean {
  const entry = failed.find((item) => AUTH_KEYS.has(item.messageKey));
  if (!entry) return false;
  useUiStore.getState().openDialog({ kind: 'credential', remote: entry.remote ?? null, retry });
  return true;
}

/**
 * Git's credential protocol is a newline-framed handshake: a record ends at CR
 * or LF, so a value containing one would silently open a second record on
 * git's side. The engine validates this too; dialogs check first so the user
 * learns which field is wrong instead of getting a protocol error after a
 * round trip.
 */
export function credentialHasNewline(...values: string[]): boolean {
  return values.some((value) => /[\r\n]/.test(value));
}
