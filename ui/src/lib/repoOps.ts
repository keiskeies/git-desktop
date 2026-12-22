import { api, toApiError } from '../api/commands';
import type { Snapshot } from '../api/types';
import { useAppStore } from '../store/appStore';
import { useIdentityStore } from '../store/identityStore';
import { useLogStore } from '../store/logStore';
import { useOpsStore } from '../store/opsStore';
import { useStashStore } from '../store/stashStore';

/** i18n key for an ApiError, used with `t(key, { defaultValue: key })`. */
export function messageKeyOf(error: unknown): string {
  const apiError = toApiError(error);
  return apiError.messageKey || apiError.code;
}

/**
 * Whether the active repository's history is truncated on purpose (a shallow
 * `--depth N` / `--filter` clone), read from the snapshot the engine answered
 * for it (DESIGN.md 4.12).
 *
 * A UI-side helper exists because the honest reading of "no snapshot yet" is
 * "no answer", not "not shallow" — but the *banner* must not fire on a missing
 * snapshot either: it waits for the snapshot that knows. Folding `null` to
 * `false` in one named place keeps every surface that asks from inventing its
 * own null-handling, and the name documents which way the ambiguity resolves:
 * only an engine-said-true counts. The engine never guesses either — a read
 * lane without a native answer is retried on the fallback lane (session.rs
 * `build_snapshot`), so `false` here means "a lane actually looked".
 */
export function isShallow(snapshot: Snapshot | null | undefined): boolean {
  return snapshot?.shallow === true;
}

/**
 * The engine's own detail for a failure, or null.
 *
 * `ApiError.context` is the half of the answer that cannot be localised — the
 * path a refusal named, the selector it kept, the number a limit was set to.
 * A dialog that renders only the message key throws that half away and leaves
 * the user with a sentence like "the patch touches paths outside the
 * repository" and no way to find out which one, which is the difference
 * between a fixable error and a mystery.
 */
export function messageDetailOf(error: unknown): string | null {
  return toApiError(error).context ?? null;
}

/**
 * The interpolation the engine's own sentence asks for, as `t`'s second argument.
 *
 * Some refusal copies carry a `{{context}}` the guard fills with the one number it
 * can honestly state before it refuses — the hard-reset and skip/abort refusals
 * count the at-risk rows (`session.rs::hard_reset_allows_dirty_work`,
 * `rebase_step_allows_unrelated_work`), and `history_order.*` carry a row ceiling
 * and a stale count. Those numbers are in `ApiError.context`, and i18next only
 * fills the placeholder if `context` rides the options — a key without a
 * placeholder ignores it, so passing it is always correct and never renders a
 * bare `{{context}}`. The generic error line used to omit it, which left those
 * sentences reading "throws away  of your changes"; that is the same bug
 * `toolErrorNotice.ts` documents for the tool lane, where "the interpolation rides
 * the classifier's output, not a call-site literal, so every caller gets it and
 * none can forget it." This is that one place for every non-tool error surface.
 *
 * `context` doubles as an i18next key suffix (`key_<context>`), but resolution
 * falls through to the plain key and then `defaultValue` when no suffixed variant
 * exists — which none of these engine keys have — so the suffix lookup is inert
 * here and only the interpolation takes effect.
 *
 * Returns `undefined` (not `{ context: undefined }`) for the many refusals that
 * carry no context, so a spread into the options object stays clean.
 */
export function messageParamsOf(error: unknown): { context: string } | undefined {
  const context = toApiError(error).context;
  return context ? { context } : undefined;
}

/**
 * Refresh everything a mutation can invalidate (2.14 / 14): snapshot, branch
 * tree, operation state, and optionally the stash list / commit log.
 */
export async function refreshRepoState(
  repoId: string,
  options: { log?: boolean; stash?: boolean } = {},
): Promise<void> {
  await Promise.allSettled([
    api.repoRefresh(repoId).then((snapshot) => useAppStore.getState().applySnapshot(snapshot)),
    useLogStore.getState().loadBranches(repoId),
    // The identity is a repository-level fact (a repo can pin its own
    // `user.name`), so `User ▸ me` follows the repository and must be re-read
    // after any write — the identity wizard writes through this path.
    useIdentityStore.getState().load(repoId),
    useOpsStore.getState().refresh(repoId),
  ]);
  if (options.stash) {
    useStashStore.getState().reset();
    await useStashStore.getState().load(repoId);
  }
  if (options.log !== false) window.dispatchEvent(new CustomEvent('ag:log-refresh'));
  // Open diff tabs compare against HEAD/index and can be stale after any write.
  window.dispatchEvent(new CustomEvent('ag:diff-refresh'));
}

/** IDEA's default stash message (2.14.1). */
export function defaultStashMessage(branch: string | null | undefined): string {
  return `WIP on ${branch ?? 'detached HEAD'}`;
}

const INVALID_REF = /[\s~^:?*[\\\u0000-\u001f\u007f]/;
const REF_ERROR = 'error.invalidRefName';

/**
 * Client-side `git check-ref-format` approximation so dialogs can fail fast.
 * Server-side validation stays authoritative.
 */
export function validateRefName(name: string): string | null {
  const value = name.trim();
  if (!value) return 'error.refNameRequired';
  if (value.startsWith('-') || value.startsWith('/') || value.endsWith('/')) return REF_ERROR;
  if (value.includes('..') || value.includes('//') || value.includes('@{')) return REF_ERROR;
  if (value.endsWith('.') || value.endsWith('.lock')) return REF_ERROR;
  if (INVALID_REF.test(value)) return REF_ERROR;
  return null;
}

/** Upstream shorthand accepted by `git branch --set-upstream-to`. */
export function validateUpstream(name: string, remotes: string[]): string | null {
  const invalid = validateRefName(name);
  if (invalid) return invalid;
  const known = remotes.some((remote) => name.startsWith(`${remote}/`));
  return known ? null : 'error.upstreamUnknown';
}
