import type { Translate } from './editGuard';

/**
 * The one copy builder behind both 「Remove remote」 confirmations (the manager
 * dialog row and the log pane's remote node). Same layering as
 * `resetOps.resetConfirmCopy` and `commitDropOps.commitDropConfirmCopy`: pure,
 * no React, no store, `t` injected, literal keys, and every clause traceable to
 * engine code or a measurement — never to folklore.
 *
 * Why it exists: the dialog used to disclose only that remote-tracking branches
 * go away, and one surface drew the raw URL as the whole "body". The verb is
 * wider than that. `core/src/app/session.rs` routes `remove_remote` through the
 * sync port, whose only live implementation (`CliSync` in
 * `core/src/adapters/cli.rs`) spawns `git remote remove -- <name>`; the engine
 * therefore has exactly git's semantics, and git's semantics include the
 * branch-config sweep.
 *
 * Measured on git 2.56.0.windows.2 (throwaway repo under
 * `.tmp/r86c-copy/rmtree-probe2/`, since cleaned; output quoted from the log):
 * - `branch.feat.remote` / `branch.feat.merge` pointing at `origin` are deleted
 *   by the removal — `git rev-parse --abbrev-ref feat@{upstream}` afterwards
 *   prints `fatal: no upstream configured for branch 'feat'`, exit 128. This is
 *   the loss the old copy hid: the branch survives but every pull/push default
 *   it had is gone.
 * - `refs/remotes/origin/*` are deleted (`for-each-ref` showed the remote's
 *   tracking refs gone afterwards), which the old copy already stated and this
 *   one keeps.
 * - `refs/heads/*` are untouched: every local branch kept its tip
 *   (`feat 7b13f28` identical before and after).
 * - the extra case the audit asked for: a branch tracking a *different* remote
 *   is left completely alone — `branch.other.remote=backup` and
 *   `branch.other.merge=refs/heads/other` survived verbatim and
 *   `other@{upstream}` still resolved to `backup/other` (rc 0). The copy may
 *   therefore carry this reassurance truthfully.
 * - nothing is sent anywhere: the engine's own call site records that
 *   `git remote remove` spawns no transport and no external program even with
 *   hooks, `core.hooksPath`, a credential helper and a `filter.*` driver
 *   configured (`GIT_TRACE` measurement cited in cli.rs), so 「nothing is sent
 *   to the server」 is a statement about the verb, not a hope.
 *
 * What the dialog deliberately does *not* say:
 *
 * - **No branch count.** "N branches lose their upstream" would need the full
 *   branch list with per-branch tracking config; `RemoteEntryDto` carries only
 *   name/url/credentialsEmbedded and the manager dialog holds no branch data at
 *   all, so a count here would be invented. The sentence names the class, not
 *   the number.
 * - **No undo affordance.** `remove_remote` runs through `with_session`, not
 *   `with_undo` (`core/src/app/router.rs`), and `UndoKind` has no remote variant
 *   (`core/src/app/oplog.rs`) — there is no record for `offerUndo` to find, so
 *   the copy says nothing about recovery.
 * - **No URL echo.** The manager dialog used to show `remote.url` as the entire
 *   body; the row above the button already shows it, and the disclosure that
 *   matters is the config sweep, which a URL cannot carry.
 */

/** What the dialog needs before it opens: the remote's name, nothing invented. */
export interface RemoveRemoteConfirmFacts {
  name: string;
}

/** The `modal.confirm` fields both surfaces spread; the `onOk` write stays with the caller. */
export interface RemoveRemoteConfirmCopy {
  title: string;
  content: string;
  okText: string;
  cancelText: string;
  /** The verb deletes refs and config with no undo record: always dangerous. */
  okButtonProps: { danger: true };
}

/**
 * Build the remove-remote confirmation: one sentence for what goes (URL,
 * tracking refs, the upstream config of every branch tracking this remote), one
 * for what survives (local branches and their commits, other remotes' tracking,
 * the server itself). Both sentences stand on their own in either locale, so
 * they join with a space — the same join `resetConfirmCopy` uses.
 */
export function removeRemoteConfirmCopy(
  t: Translate,
  facts: RemoveRemoteConfirmFacts,
): RemoveRemoteConfirmCopy {
  return {
    // Literal keys (not a computed string) so the check-i18n gate can bind each
    // key to this call site.
    title: t('remotes.removeTitle', { name: facts.name }),
    content: `${t('remotes.removeBody')} ${t('remotes.removeSurvives')}`,
    okText: t('remotes.remove'),
    cancelText: t('context.cancel'),
    okButtonProps: { danger: true },
  };
}
