import type { HostKeyProbeDto } from '../api/types';
import { toApiError } from '../api/commands';

/**
 * The judgements of the host-key decision flow (DESIGN.md 2.10.4 error table
 * 「SSH host key」 row, 2.11 首次联系确认), kept out of `HostKeyDialog` because
 * this UI tests pure functions only — a judgement left inside a presentational
 * component is a judgement without a test.
 *
 * The flow has two doors, and both are in this module because the judgements
 * are otherwise the same:
 *
 * - **Repository door**: a repo-scoped operation (fetch/push/pull) was refused
 *   because ssh would need a TTY to prompt. Recovery is `Recovery::ReviewHostKey`
 *   attached to a failure the failure dialog already shows. `probeHostKey`
 *   resolves the remote by name (or the default) and probes that URL.
 * - **Clone door**: the *Clone dialog* itself was refused. There is no repo and
 *   no remote name — the URL the user typed *is* the remote. `probeHostKeyUrl`
 *   takes the URL verbatim (router.rs `probe_host_key_url` runs it through
 *   `ls-remote --get-url` first so `insteadOf` still applies, then refuses
 *   non-ssh input with `E_HOSTKEY_NOT_SSH` / `hostkey.not_ssh_url`).
 *
 * Both doors share the probe DTO, the display judgement, the accept plan and the
 * fingerprint dialog component. They differ in two places only: which command
 * the dialog dispatches (`AcceptTarget` below), and who owns the dialog — the
 * failure dialog hands its operation over through the retry stash, while the
 * clone dialog renders the fingerprint dialog itself so the clone form keeps
 * its URL, destination and credential fields underneath.
 */

/** The three things a probe can mean for the person reading the dialog. */
export type HostKeyDisplay = 'loading' | 'first_contact' | 'already_recorded' | 'changed';

/**
 * Maps a probe onto the state the dialog explains.
 *
 * `changed` from the engine means only "something is recorded" — the adapter
 * sets it whenever known_hosts holds any line for the pattern. When every
 * recorded line matches an offered one (`recordedConflicts` empty) nothing has
 * actually changed: that is the race where the key got trusted between the
 * refusal and the probe, and showing the stronger man-in-the-middle warning
 * there would cry wolf.
 */
export function displayStateOf(probe: HostKeyProbeDto | null): HostKeyDisplay {
  if (probe === null) return 'loading';
  if (probe.state === 'first_contact') return 'first_contact';
  return probe.recordedConflicts.length > 0 ? 'changed' : 'already_recorded';
}

/** The one key the user confirms: the engine-sorted primary offer, or none. */
export function primaryOfferedKey(probe: HostKeyProbeDto | null) {
  return probe?.offered[0] ?? null;
}

/**
 * Whether the accept button may write. Accepting is pointless without a key
 * to accept (`noKeys`) and misleading once the line is already recorded —
 * `record_host_key` would re-`-R` and re-append the identical line.
 */
export function canAccept(probe: HostKeyProbeDto | null): boolean {
  return primaryOfferedKey(probe) !== null && displayStateOf(probe) !== 'already_recorded';
}

/**
 * Which door asked for the review, and therefore which command writes the
 * accepted line. A struct with two optional fields rather than a discriminated
 * union of two one-field variants because the callers already hold whichever
 * identifier they have — `recoveryOps` has a `repoId` that may be `null`, the
 * clone dialog has a URL — and a discriminated union would force each caller to
 * branch on the door a second time, outside a tested function, to build it.
 *
 * `acceptPlanOf` is what enforces the invariant: exactly one of the two is
 * present in the plan it returns, and it returns no plan when neither is.
 */
export interface AcceptTarget {
  repoId?: string | null;
  url?: string | null;
}

/** Everything the accept action needs; the engine re-validates the line itself. */
export interface AcceptPlan {
  /** `repo` = repository door (`recordHostKey`), `url` = clone door (`recordHostKeyUrl`). */
  door: 'repo' | 'url';
  /** The identifier the door's command takes: a repo id, or the remote URL as typed. */
  target: string;
  line: string;
}

/**
 * What clicking 「接受」 does: exactly one dispatch (design decision 2/4 — one
 * line, no snapshot, no refresh; undo stays manual per 2.11). Returns `null`
 * when there is nothing to record, which is what makes a double click
 * structurally impossible rather than merely hidden.
 *
 * A `repoId` wins over a `url` when both are somehow present, because the
 * repository door resolves its remote through git itself — `insteadOf`, the
 * ssh config, the per-repository default — while a URL is only ever what the
 * user typed. `recoveryOps` passes one or the other; the overlap cannot happen
 * through the public call sites and is resolved rather than asserted against.
 */
export function acceptPlanOf(probe: HostKeyProbeDto | null, target: AcceptTarget | null): AcceptPlan | null {
  if (!canAccept(probe)) return null;
  const key = primaryOfferedKey(probe);
  if (!key) return null;
  const line = key.knownHostsLine;
  if (target?.repoId) return { door: 'repo', target: target.repoId, line };
  if (target?.url) return { door: 'url', target: target.url, line };
  return null;
}

/**
 * A retry handed to a dialog that owns a follow-up step (host-key accept),
 * stashed module-side because the `uiStore` `hostKey` variant deliberately
 * carries no callback. Mirrors {@link takeRecloneNotice} in `recoveryOps`:
 * read-on-drain so a dialog reopened later cannot replay an old retry, and
 * drained *after* the opening action resolves — a retry that opens another
 * dialog (the login prompt) must not have its slot cleared afterwards.
 */
let pendingHostKeyRetry: (() => Promise<unknown>) | null = null;

export function stashHostKeyRetry(retry: () => Promise<unknown>): void {
  pendingHostKeyRetry = retry;
}

export function takeHostKeyRetry(): (() => Promise<unknown>) | null {
  const retry = pendingHostKeyRetry;
  pendingHostKeyRetry = null;
  return retry;
}

/**
 * The clone dialog's own host-key refusal → the URL to hand `probeHostKeyUrl`.
 *
 * Returns the URL to probe, or `null` when this failure is not a host-key
 * refusal, in which case the caller keeps its existing treatment. Kept pure and
 * separate from `offerRecovery` because the clone dialog has no repository yet:
 * `offerRecovery` opens the failure dialog, and the failure dialog's
 * `review_host_key` arm needs a `repoId` to dispatch against. That arm used to
 * say "manual only" for a repo-less failure — a dead-end that sent users to
 * their terminal to run `ssh-keyscan` by hand, which is the wrong answer when
 * the app already has the whole probe, dialog, and write path implemented. This
 * function is the small piece that lets the Clone dialog open the fingerprint
 * dialog itself, using the URL it just tried to clone from.
 *
 * Detection reads the engine's `recovery.action` descriptor, not prose. The
 * `messageKey` and `code` fields the dialog already uses are diagnostic labels
 * for humans; only `recovery` is the machine-readable "one action to take"
 * channel the engine commits to keeping stable (DESIGN.md 2.10.4 「可执行动作」).
 * Prose detection would break the day errorscan reorders rules or a locale
 * changes wording — and it would be a false negative on any user whose locale
 * is not the one the prose was captured in.
 *
 * @param failure   Rejection from `dispatch({ type: 'clone', ... })`, raw.
 * @returns The URL to hand `probeHostKeyUrl`, or null when the failure is not
 *   a host-key refusal — the caller must then treat it as it did before.
 */
export function cloneHostKeyRefusal(failure: unknown): string | null {
  const apiError = toApiError(failure);
  if (apiError.recovery?.action.type !== 'review_host_key') return null;
  // The URL comes from the error's `remote` when the engine carried one (clone
  // attaches the safe form via `urlmask::mask_remote_url`, cli.rs
  // `probe_host_key_core` / `error.with_remote(error_label)`), because that is
  // the exact URL git itself tried. Falling back to nothing is correct when the
  // engine omitted it — a bare host-key failure that never named a URL has to be
  // handled by the caller passing its own URL, which the Clone dialog can do via
  // `cloneHostKeyRefusalWith` below.
  return typeof apiError.remote === 'string' && apiError.remote.length > 0 ? apiError.remote : null;
}

/**
 * Same as {@link cloneHostKeyRefusal} but takes a caller-supplied URL to return
 * when the engine's `remote` is absent. The Clone dialog is the only legitimate
 * caller: it knows the URL it dispatched, and that URL is what should be probed
 * when the failure arrived without one. The rule "engine's answer wins" keeps
 * `insteadOf` rewrites visible on the dialog: git rewrote the URL, so the
 * fingerprint shown belongs to the *rewritten* host, and hiding that behind the
 * original URL would let an alias substitution look like a fingerprint for a
 * different machine.
 */
export function cloneHostKeyRefusalWith(failure: unknown, fallbackUrl: string): string | null {
  if (toApiError(failure).recovery?.action.type !== 'review_host_key') return null;
  const fromEngine = cloneHostKeyRefusal(failure);
  if (fromEngine) return fromEngine;
  const trimmed = fallbackUrl.trim();
  return trimmed.length > 0 ? trimmed : null;
}
