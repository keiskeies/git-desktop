import type { PullStrategy, UpdateStrategy } from '../api/types';

/**
 * The one model behind the Push Rejected panel (DESIGN.md 2.11.3 「Push 被拒」).
 *
 * The panel exists because a rejected push is not one problem but three
 * recoveries with different histories (rebase / merge / force-with-lease), and
 * the settings document plus all three of them need to agree on what the user's
 * configured strategy means. Before this module the mapping was spelled out
 * three times — `UpdateProjectDialog` normalised the setting for its default,
 * `recoveryOps.pullThenRetry` normalised it again for the failure dialog's
 * 「拉取后重试」, and `PushDialog` skipped the setting entirely and hardcoded
 * `'rebase'`. The hardcoded arm is the reason it mattered: a repository set to
 * merge silently got a rebase at the exact moment its history was disputed.
 *
 * So the setting is read here, once, and every surface asks this module — the
 * Update Project dialog for the strategy it shows, and both recovery paths
 * (`PushDialog`'s panel and the failure dialog's 「拉取后重试」) for the strategy
 * they may run unattended. Those are two questions, so there are two functions:
 * {@link concreteStrategy} and {@link recoveryPullStrategy}.
 */

/** What the panel can offer after a non-fast-forward refusal (2.10.3 「non-fast-forward」). */
export type RejectedAction = 'rebase' | 'merge' | 'force';

/**
 * The two arms that integrate the remote's commits into the local branch. `force`
 * is not one of them: it replaces the remote instead of reconciling with it, which
 * is why it is never remembered as a strategy, never run unattended, and never the
 * answer one of these functions gives.
 */
export type IntegratingAction = Exclude<RejectedAction, 'force'>;

/**
 * Turns the user's update-strategy preference into a strategy a pull accepts.
 *
 * `UpdateStrategy` and `PullStrategy` are deliberately different wire types
 * (one includes `ask`, the other does not), so the narrowing needs one home.
 * Both arms that do not name a pull mode land on merge: `ask` is "no preference
 * recorded", and merge is what `git pull` itself does with no configuration —
 * matching the tool the user is typing around rather than inventing a house
 * default.
 *
 * `reset` passes through, because this is the question "what did the user
 * configure?", asked by a surface that shows the answer as a choice the user can
 * see and change (the Update Project dialog's radio). A surface that pulls
 * without showing a strategy uses {@link recoveryPullStrategy} instead.
 */
export function concreteStrategy(strategy: UpdateStrategy): PullStrategy {
  return strategy === 'rebase' || strategy === 'reset' ? strategy : 'merge';
}

/**
 * The pull strategy a recovery may run on the user's behalf.
 *
 * Identical to {@link concreteStrategy} except that `reset` becomes merge. Reset
 * discards local commits to match the upstream, and a recovery asks for it at the
 * worst possible moment: the user clicked 「拉取后重试」 on a push, so the local
 * commits are the thing they are trying to publish, and a reset would delete them
 * and then push a branch that no longer has them. No recovery takes that without
 * an explicit click on an arm that says so — which only the Update Project
 * dialog does (2.13.1), and that surface keeps `reset` for exactly this reason.
 */
export function recoveryPullStrategy(strategy: UpdateStrategy): PullStrategy {
  return strategy === 'reset' ? 'merge' : concreteStrategy(strategy);
}

/**
 * The recovery a rejected push should offer pre-selected.
 *
 * A force push that was rejected is treated as a request to force again, not as
 * a request to integrate: the user already armed `--force-with-lease` in the
 * Push dialog, and a panel that pre-selected "fetch & rebase" instead would
 * quietly rewrite the history they were trying to replace. The lease still
 * refuses the push if the remote moved in a way they have not seen, which is why
 * repeating the arm is safe.
 *
 * Otherwise the configured strategy decides, with `ask` (and `reset`, for the
 * reason documented on {@link recoveryPullStrategy}) arriving at merge — the least
 * surprising of the two histories the panel can build.
 */
export function preselectedAction(update: UpdateStrategy, forceRequested: boolean): RejectedAction {
  if (forceRequested) return 'force';
  return recoveryPullStrategy(update) === 'rebase' ? 'rebase' : 'merge';
}

/**
 * The pull strategy behind a non-force recovery. `force` never reaches this:
 * that arm pushes without integrating, so there is no pull to configure.
 */
export function pullStrategyOf(action: RejectedAction): PullStrategy {
  return action === 'rebase' ? 'rebase' : 'merge';
}

/** Which settings document 「记住此选择」 writes to. */
export type RememberScope = 'global' | 'repository';/**
 * The scope a remembered strategy belongs in.
 *
 * A repository that already carries an override keeps the memory local: the
 * user had a reason to set that repository apart, and a checkbox in its push
 * dialog must not quietly retune every other repository. With no override, the
 * global default is the one that produced this pre-selection, so that is the one
 * corrected — writing a per-repository override instead would leave the global
 * default wrong and surprise the user at the next repository.
 */
export function rememberScope(hasRepositoryOverride: boolean): RememberScope {
  return hasRepositoryOverride ? 'repository' : 'global';
}

/**
 * The recovery 「Push 被拒后自动更新」 (2.11.3 「或设置自动更新」) may run on its own,
 * or `null` when the panel has to stay open.
 *
 * `git.push_auto_update` says the user wants the rejected push fixed without being
 * asked which history to build. Two refusals are not that shortcut's to take, and
 * both refusals are decided here rather than at the call sites so the third surface
 * that ever reads the flag cannot forget them:
 *
 * - **A force push that was rejected.** The user already armed `--force-with-lease`;
 *   the remote still said no, which means the history they were replacing moved
 *   somewhere they have not seen. The setting's promise is "stop asking me how to
 *   integrate", not "overwrite the remote the second time" — and the automatic arm
 *   has no panel to show that escalation in. A force request always keeps the panel.
 * - **A reset configuration.** {@link recoveryPullStrategy} already refuses reset for
 *   every unattended pull, so a `reset` repository arrives at merge; the switch never
 *   turns a configured reset into a commit-destroying recovery.
 *
 * Returning `null` is the honest answer for those cases: the flag is on, but this
 * rejection is not the kind it was set for, so the user sees the panel and decides.
 */
export function autoUpdateAction(update: UpdateStrategy, forceRequested: boolean): IntegratingAction | null {
  if (forceRequested) return null;
  // Exactly what the panel would have pre-selected (`preselectedAction(update, false)`),
  // written out because the automatic arm can only ever be one of the two integrating
  // recoveries and the type has to say so for the caller's label table.
  return recoveryPullStrategy(update) === 'rebase' ? 'rebase' : 'merge';
}
