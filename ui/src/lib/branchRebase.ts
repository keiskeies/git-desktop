/**
 * Pure plans for the two BranchPane direct commands (DESIGN.md 5.3).
 *
 * Checkout and Rebase onto <current>: git's plain `git rebase <upstream>` replays
 * the commits reachable from HEAD but not from <upstream> onto <upstream>'s tip.
 * That is exactly IDEA's semantics after checking out the selected branch B on the
 * branch C that was current at action start: upstream must be C's *tip OID* (what
 * start_rebase resolves when newBase is absent), and newBase (--onto) stays null.
 * With C = c1 and B = b1 -> b2 -> b3 over common root a1: upstream c1, newBase null,
 * todo null replays b1, b2, b3 onto c1. Passing B's own oid or the current branch
 * *name* would either replay nothing or fail: session.start_rebase parses both
 * arguments with Oid::from_hex (session.rs), and git2.rs `rebase_onto` runs
 * `git rebase [--onto new_base] upstream` with todo: None being the non-interactive
 * lane. The current branch is frozen at action start; the rebase itself runs on
 * the checked-out selected branch, so the UI must gate both HEAD's protection
 * (before the switch) and the selected branch's protection (after it).
 */

/** Arguments for the one startRebase dispatch, keyed to the engine's DTO. */
export interface CheckoutRebaseArgs {
  upstream: string;
  newBase: null;
  todo: null;
}

export interface CheckoutRebaseGateInput {
  opsBlocked: boolean;
  currentHead: string | null;
  currentHeadId: string | null;
  targetName: string;
  targetOid: string;
  headProtected: boolean;
  targetProtected: boolean;
}

export type CheckoutRebaseBlock =
  | 'opsBlocked'
  | 'detached'
  | 'headProtected'
  | 'targetProtected'
  | 'self';

/** Hint-key precedence mirroring rebaseCurrentOntoEntry, plus the target gate. */
export function checkoutRebaseGate(input: CheckoutRebaseGateInput): { blocked: CheckoutRebaseBlock | null; hintKey: string | null } {
  if (input.opsBlocked) return { blocked: 'opsBlocked', hintKey: 'conflict.blocksCommit' };
  if (!input.currentHead || !input.currentHeadId) {
    return { blocked: 'detached', hintKey: 'log.rebaseCurrentOntoDetachedHint' };
  }
  if (input.headProtected) return { blocked: 'headProtected', hintKey: 'log.protectedBranchHint' };
  // After the checkout the selected branch becomes HEAD; start_rebase refuses a
  // protected HEAD before the sequencer exists, so this must be refused up front.
  if (input.targetProtected) return { blocked: 'targetProtected', hintKey: 'branch.checkoutAndRebaseTargetProtected' };
  if (input.targetName === input.currentHead || input.targetOid === input.currentHeadId) {
    return { blocked: 'self', hintKey: 'branch.sameBranch' };
  }
  return { blocked: null, hintKey: null };
}

export interface CheckoutRebaseInput {
  currentHead: string | null;
  currentHeadId: string | null;
  targetName: string;
  targetOid: string;
}

export type CheckoutRebasePlan =
  | { kind: 'blocked'; reason: 'detached' | 'self' }
  | { kind: 'ready'; checkoutName: string; rebase: CheckoutRebaseArgs };

/** Freeze the current branch's tip as the upstream; checkout the target, then rebase. */
export function planCheckoutAndRebase(input: CheckoutRebaseInput): CheckoutRebasePlan {
  if (!input.currentHead || !input.currentHeadId) return { kind: 'blocked', reason: 'detached' };
  if (input.targetName === input.currentHead || input.targetOid === input.currentHeadId) {
    return { kind: 'blocked', reason: 'self' };
  }
  return {
    kind: 'ready',
    checkoutName: input.targetName,
    rebase: { upstream: input.currentHeadId, newBase: null, todo: null },
  };
}

export interface RemoteCheckoutRebaseInput {
  remote: string;
  branchName: string;
  remoteTipOid: string;
  /** Names of the already existing local branches. */
  localNames: readonly string[];
  currentHead: string | null;
  currentHeadId: string | null;
}

export type RemoteCheckoutRebasePlan =
  | { kind: 'blocked'; reason: 'detached' }
  | { kind: 'existing-local'; localName: string; rebase: CheckoutRebaseArgs }
  | {
      kind: 'create-local-tracking';
      localName: string;
      at: string;
      checkout: true;
      upstreamTracking: string;
      /** The branch the confirmation dialog must name explicitly. */
      requiresConfirmation: true;
      rebase: CheckoutRebaseArgs;
    };

/**
 * Remote row: IDEA would silently create a local tracking branch. This product
 * states it first, so a missing local branch yields an explicit create plan
 * (requiresConfirmation) and never a bare dispatch. `at` is the remote tip OID;
 * createBranch only creates refs and checks out, setUpstream records tracking.
 */
export function planRemoteCheckoutAndRebase(input: RemoteCheckoutRebaseInput): RemoteCheckoutRebasePlan {
  if (!input.currentHead || !input.currentHeadId) return { kind: 'blocked', reason: 'detached' };
  const base = { upstream: input.currentHeadId, newBase: null, todo: null } as const;
  if (input.localNames.includes(input.branchName)) {
    return { kind: 'existing-local', localName: input.branchName, rebase: { ...base } };
  }
  return {
    kind: 'create-local-tracking',
    localName: input.branchName,
    at: input.remoteTipOid,
    checkout: true,
    upstreamTracking: `${input.remote}/${input.branchName}`,
    requiresConfirmation: true,
    rebase: { ...base },
  };
}

/** i18n keys the explicit remote-branch confirmation and its menu row use. */
export const REMOTE_CREATE_CONFIRM_KEYS = {
  title: 'branch.checkoutAndRebaseCreateTitle',
  body: 'branch.checkoutAndRebaseCreateBody',
  ok: 'branch.checkoutAndRebaseCreateOk',
  cancel: 'context.cancel',
} as const;

export const WORKING_TREE_DIFF_DIALOG = { kind: 'compareLocal' as const };
