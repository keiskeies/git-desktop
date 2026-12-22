import type { Translate } from './editGuard';

/**
 * The one copy builder behind the Drop Commit confirmation (DESIGN.md 2.14.1).
 *
 * Why it exists: the dialog used to print one hand-written sentence claiming the
 * dropped commit's changes "stay in the working tree". Measured, that is the
 * opposite of the tip route. The engine's `GitWrite::drop_commit`
 * (`core/src/adapters/git2.rs`) splits on `head == target`: the tip is dropped
 * with `git reset --hard <parent>`, and its own test asserts the file that commit
 * introduced is *gone* afterwards (`assert!(!c.txt.exists())`). A non-tip commit
 * goes through `run_interactive_rebase` with a `drop` todo, which replays the
 * descendants without it — so its changes leave the later commits too. A dialog
 * that reassures about the exact thing being destroyed is worse than a silent
 * button: it trains the user to distrust the disclosures that are correct, and
 * dropping the commit you just made is the single most common way to reach this
 * verb. Same shape as `resetOps.resetConfirmCopy`, `stashOps.stashDropConfirmCopy`
 * and `conflictOps.resolveByRemovalConfirmCopy`: pure, no React, no store, `t`
 * injected, and every clause traceable to engine code rather than to folklore.
 *
 * What the dialog deliberately does *not* say:
 *
 * - **No at-risk file list.** The reset dialog names paths because the engine lets
 *   a hard reset proceed on a dirty worktree. This lane refuses one first:
 *   `rewrite_refusal` with `refuses_uncommitted` (domain/history.rs) answers
 *   `StagedChanges` / `UnstagedChanges` / `Conflicts` before any writer spawns, on
 *   the strength of `git diff --cached --quiet` and `git diff --quiet`
 *   (`rewrite_state`, git2.rs). Naming files that cannot be lost would cry wolf,
 *   and a wolf-crying loss dialog gets clicked through.
 * - **No descendant count.** The log page is filtered and paginated, so "N later
 *   commits" is not data this surface holds; `Reword`'s sibling sentence already
 *   says "as well" without a number, and this one follows it.
 * - **No file count.** `CommitDto` carries id, parents, refs, summary, the two
 *   identities and the timestamps — no path list — so a count here would be
 *   invented. The engine would have to grow a read for it, and that is not this
 *   lane's call.
 */

/** Which of the engine's two routes a drop takes: `head == target`, nothing else. */
export interface CommitDropFacts {
  /** Short hash already cut by the caller's `shortHash` — the builder does not size hashes. */
  hash: string;
  /**
   * Whether the target *is* `HEAD`. The caller binds this to `commit.id === head`
   * (`repo.snapshot.head`), which is the same fact the engine tests at dispatch
   * time. `CommitDto.onCurrent` is not interchangeable: it is true for any commit
   * carrying the current branch's ref badge (`CommitDto::from_meta` in
   * `core/src/api/mod.rs`), and under detached HEAD it is false for the tip — the
   * one case where the wording would flip to the wrong route.
   */
  isTip: boolean;
}

/** The `modal.confirm` fields CommitListPane spreads; the `onOk` write stays with the pane. */
export interface CommitDropConfirmCopy {
  title: string;
  content: string;
  okText: string;
  cancelText: string;
  /** Both routes destroy content, so the button is always dangerous. */
  okButtonProps: { danger: true };
}

/**
 * Build the drop confirmation for one commit.
 *
 * Two sentences, in the order the decision needs them: what is destroyed, then
 * what can bring it back. The recovery sentence is app truth, and it states its
 * own condition instead of a number on purpose. `drop_commit` runs through
 * `head_branch_guarded`, which always records a `DropCommit` undo entry, and the
 * undo restores the recorded refs through a checkout — so the files come back
 * with them, which is why the sentence may promise the restore at all. The
 * condition is the engine's: `UndoRecord::eligibility` compares HEAD, the HEAD
 * ref and every local branch against the recorded "after" state and answers
 * `StaleRefs` when any of them moved. A number was the tempting shape — the toast
 * window is `UNDO_TOAST_TTL_MS` — but it would *understate* the affordance,
 * because the operation history offers the same undo on its newest entry over a
 * record retained under `OPLOG_RETENTION_DAYS` / `OPLOG_MAX_ENTRIES`; it is also
 * a third copy of a number the UI already mirrors in `store/undoStore.ts`.
 */
export function commitDropConfirmCopy(
  t: Translate,
  facts: CommitDropFacts,
): CommitDropConfirmCopy {
  return {
    // Literal keys per route (not a computed `log.dropBody${…}`) so the check-i18n
    // gate can see each key and its call site agree.
    title: t('log.dropTitle', { hash: facts.hash }),
    // Both sentences stand on their own in either locale, so they join with a
    // space — the same join `resetConfirmCopy` and `stashDropConfirmCopy` use.
    content: `${t(facts.isTip ? 'log.dropBodyTip' : 'log.dropBodyReplayed')} ${t(
      'log.dropRecovery',
    )}`,
    okText: t('log.dropConfirm'),
    cancelText: t('context.cancel'),
    okButtonProps: { danger: true },
  };
}
