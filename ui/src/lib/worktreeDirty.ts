import type { WorktreeDirtyState } from '../api/types';

/**
 * The worktree panel's dirty column (DESIGN.md 2.9.2 「路径 + 分支 + dirty 标记」).
 *
 * The whole column policy lives here, as a pure table over the wire enum, for one reason:
 * every state in [`WorktreeDirtyState`] is a claim about whether the **Remove** button on the
 * same row is safe to press. `clean` is the only one that says "yes, nothing is lost", so a
 * UI that mapped states with a `default:` arm would answer that question optimistically the
 * first time the engine grew a state — which is the moment the panel starts lying. A
 * `switch` without a `default` makes that a compile error instead of a shipped behaviour.
 *
 * Two rules the table encodes, both traceable to the engine:
 *  - **`not_scanned` draws no badge.** The engine sends it for a row the cost cap dropped
 *    and for the current tab before its first snapshot
 *    (`crate::domain::worktree::WORKTREE_DIRTY_SCAN_CAP`); neither is a statement about the
 *    working copy, so the honest rendering is an empty cell plus the disclosed count.
 *  - **`unknown` is a warning, not a shrug.** The scan ran and could not answer, which is
 *    precisely the situation where assuming "clean" deletes somebody's work.
 */
export type WorktreeDirtyBadge = {
  /** Copy key in the `worktree` namespace, resolved by the caller through `t`. */
  messageKey: string;
  /** Modifier class appended to `.ag-worktree-tag`; carries the colour token only. */
  tone: string;
  /**
   * Copy key for the tooltip, i.e. *why* the column says this. Separate from the label
   * because the label has to fit a sidebar while the sentence has to explain a safety
   * property — and because a row can be `clean` for two different reasons the user cannot
   * otherwise tell apart (scanned-and-empty vs. nothing-to-check).
   */
  hintKey: string;
};

/**
 * The badge for one row, or `null` when the row must stay empty.
 *
 * `null` is returned rather than a "no badge" variant so the component's job stays
 * mechanical: render what the table hands you, render nothing when it hands you nothing.
 */
export function worktreeDirtyBadge(state: WorktreeDirtyState): WorktreeDirtyBadge | null {
  switch (state) {
    case 'clean':
      // The affirmative reading is deliberate: this is the one state that makes the
      // Remove control on the row safe, so it must be as visible as `dirty`, not the
      // default absence of a badge — absence is already taken by `not_scanned`.
      return { messageKey: 'worktree.dirtyClean', tone: 'is-clean', hintKey: 'worktree.dirtyCleanHint' };
    case 'dirty':
      return { messageKey: 'worktree.dirtyTag', tone: 'is-dirty', hintKey: 'worktree.dirtyHint' };
    case 'unknown':
      return { messageKey: 'worktree.dirtyUnknown', tone: 'is-unknown', hintKey: 'worktree.dirtyUnknownHint' };
    case 'no_working_copy':
      // A bare repository: there is no checkout, so nothing can be uncommitted. Worded as
      // a fact about the repository, because a bare repo is usually kept on purpose.
      return {
        messageKey: 'worktree.dirtyNoCheckout',
        tone: 'is-no-checkout',
        hintKey: 'worktree.dirtyNoCheckoutHint',
      };
    case 'unavailable':
      // A prunable registration: the folder git recorded is gone. Styled like the `stale`
      // flag beside it for the same reason — both point at Prune, not at Remove.
      return {
        messageKey: 'worktree.dirtyMissing',
        tone: 'is-missing',
        hintKey: 'worktree.dirtyMissingHint',
      };
    case 'not_scanned':
      return null;
  }
}

/**
 * Whether the scan answered at all, and what to say when it did not.
 *
 * Kept as a pure classifier over the engine's refusal codes rather than a boolean, because
 * the two refusals need different sentences *and* different exits:
 *  - `repo.restricted` — a status scan is not passive. Measured (`.tmp/m50-wtdirty/probe6.log`
 *    A2/A4/A5): `git status` spawns the repository's own clean/smudge filters and rewrites
 *    `.git/index`. Trusting the repository is the way to get badges, and the app already owns
 *    that action, so this copy points at it instead of offering a retry.
 *  - `E_NOT_IMPLEMENTED` — the session's worktree lane cannot scan. Nothing the user can do,
 *    so the sentence is a capability note with no call to action.
 *  - `E_REPO_AUDIT_UNAVAILABLE` — the trust gate that normally answers `repo.restricted`
 *    could not read the repository's config, so it refused rather than cleared. The badge is
 *    still unreachable and the settings switch is still the way through (the switch is an
 *    explicit override, which works whether or not the check ran) — but the sentence must not
 *    say the repository *is* restricted, because nothing was found and the banner above the
 *    workspace already says so plainly.
 */
export type WorktreeDirtyRefusal = 'restricted' | 'no-lane' | 'not_checked';

/** Wire codes that mean "this column has no answer, and retrying changes nothing". */
const REFUSAL_CODES: Record<string, WorktreeDirtyRefusal> = {
  'repo.restricted': 'restricted',
  E_NOT_IMPLEMENTED: 'no-lane',
  E_REPO_AUDIT_UNAVAILABLE: 'not_checked',
};

export function worktreeDirtyRefusal(code: string): WorktreeDirtyRefusal | null {
  return REFUSAL_CODES[code] ?? null;
}

/**
 * The column note for a refusal. No `default` arm on purpose: a fourth refusal the engine
 * grows must be a compile error here rather than a silent fallthrough to the sentence that
 * tells the user their repository is restricted.
 */
export function worktreeDirtyRefusalKeys(refusal: WorktreeDirtyRefusal): {
  messageKey: string;
  hintKey: string;
} {
  switch (refusal) {
    case 'restricted':
      return { messageKey: 'worktree.dirtyRestricted', hintKey: 'worktree.dirtyRestrictedHint' };
    case 'not_checked':
      return { messageKey: 'worktree.dirtyNotChecked', hintKey: 'worktree.dirtyNotCheckedHint' };
    case 'no-lane':
      return { messageKey: 'worktree.dirtyNoLane', hintKey: 'worktree.dirtyNoLaneHint' };
  }
}

/**
 * Maps a failure to the column's state, keeping the two refusals out of the retryable arm.
 *
 * Exported for the same reason as the rest of this module: the store and a unit test must
 * agree on the same table, and the difference between "you can fix this" and "this build
 * cannot do it" is exactly the kind of thing a refactor silently flattens.
 */
export function worktreeDirtyFailure(code: string): {
  blocked: WorktreeDirtyRefusal | null;
  failed: boolean;
} {
  const refusal = worktreeDirtyRefusal(code);
  return refusal ? { blocked: refusal, failed: false } : { blocked: null, failed: true };
}
