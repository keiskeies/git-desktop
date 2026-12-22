import { DISCARD_PATHS_NAMED, joinPaths, localeOf, type Translate } from './editGuard';

/**
 * The one copy builder behind the 「Delete untracked file(s)」 confirmation in the
 * commit panel (DESIGN.md 2.12.5). Same shape as `resetOps.resetConfirmCopy` and
 * `commitDropOps.commitDropConfirmCopy`: pure, no React, no store, `t` injected,
 * literal keys, every clause traceable.
 *
 * Why it exists: the dialog used to name `paths[0]` no matter how many rows were
 * selected — a batch of six files, or a whole collapsed directory, read as "this
 * one thing will be deleted", which is the failure mode the reset and rebase
 * dialogs were rewritten to kill. The named-window discipline is the house one:
 * one path rides the `{{path}}` body, several ride the `{{paths}}` list cut to
 * {@link DISCARD_PATHS_NAMED} with the remainder counted, because a confirm
 * dialog does not scroll and past the fifth name the count is the only honest
 * signal left.
 *
 * The clauses and their sources:
 *
 * - **"permanently deleted from disk"** — the engine lane is
 *   `delete_untracked` (`core/src/adapters/git2.rs`), which for each path calls
 *   `remove_from_workdir`: `fs::remove_file` for a file and
 *   `fs::remove_dir_all` for a real directory (a directory symlink is removed as
 *   a link, never followed). The engine's own test
 *   `delete_untracked_removes_directories_and_ignores_missing` asserts a nested
 *   tree is gone. Naming a collapsed directory path and promising deletion is
 *   therefore true for its contents too.
 * - **the count is the count of named rows** — the snapshot runs status with
 *   `--untracked-files=normal` (`core/src/adapters/cli.rs`), measured in
 *   `.tmp/r86c-copy/rmtree-probe2/` (git 2.56.0.windows.2) to report a wholly
 *   untracked directory as ONE collapsed `? scratch/` row, while a file and a
 *   directory side by side produce two rows (`? loose.txt`, `? scratch/`). The
 *   dialog counts rows the user selected; it does not enumerate what git
 *   collapsed, and does not claim to.
 * - **"cannot be recovered afterwards"** — an untracked file was never committed,
 *   so no ref and no index entry names its content; the same measured position
 *   `resetOps` takes for destroyed staged blobs (`.tmp/r84-resetfacts.log` R2:
 *   "no ref references its blob"). There is also no undo lane: `delete_untracked`
 *   runs through `with_trusted_session`, not `with_undo`
 *   (`core/src/app/router.rs`), so the copy offers no recovery — only the
 *   absence of one.
 *
 * Not reused from `conflictOps`: its `atRiskTail` is module-private and its copy
 * (`rebase.atRisk*`: "It includes your changes in …") speaks of *changes* to
 * files, which an untracked deletion is not — importing it would rename the
 * loss rather than share the window. The shared part that IS reused is the
 * window itself: `DISCARD_PATHS_NAMED`, `joinPaths`, `localeOf`.
 */

/** What the dialog needs: the paths the selection resolves to, in snapshot order. */
export interface DeleteUntrackedConfirmFacts {
  paths: readonly string[];
}

/** The `modal.confirm` fields the panel spreads; the `onOk` write stays with the panel. */
export interface DeleteUntrackedConfirmCopy {
  title: string;
  content: string;
  okText: string;
  cancelText: string;
  /** Disk deletion of content nothing references: always dangerous. */
  okButtonProps: { danger: true };
}

/**
 * The counted sentence for two or more paths: the real total, the first
 * {@link DISCARD_PATHS_NAMED} names, and the remainder counted rather than
 * dropped — `resetOps.atRiskSentence` restated for this namespace's verbs.
 */
function countedSentence(t: Translate, paths: readonly string[]): string {
  const named = paths.slice(0, DISCARD_PATHS_NAMED);
  const rest = paths.length - named.length;
  const listed =
    rest > 0
      ? joinPaths(named, localeOf(t)) + ' ' + t('context.deleteUntrackedMore', { count: rest })
      : joinPaths(named, localeOf(t));
  // `_one` / `_other` live in the copy; the call site passes a number, because
  // which counts a locale pluralises at is the locale's decision.
  return t('context.deleteUntrackedMany', { count: paths.length, paths: listed });
}

/**
 * Build the delete-untracked confirmation for a batch of selected rows. One
 * selected path names it directly; several go through the counted sentence.
 */
export function deleteUntrackedConfirmCopy(
  t: Translate,
  facts: DeleteUntrackedConfirmFacts,
): DeleteUntrackedConfirmCopy {
  const single = facts.paths.length === 1 ? facts.paths[0] : undefined;
  return {
    // The title is a plural stem too: the entry is reachable with a
    // multi-selection, and a singular title over six rows would repeat the
    // very claim the body fix removes. `count` is what selects `_one`/`_other`.
    title: t('context.deleteUntrackedTitle', { count: facts.paths.length }),
    content:
      single !== undefined
        ? t('context.deleteUntrackedBody', { path: single })
        : countedSentence(t, facts.paths),
    okText: t('context.deleteConfirm'),
    cancelText: t('context.cancel'),
    okButtonProps: { danger: true },
  };
}
