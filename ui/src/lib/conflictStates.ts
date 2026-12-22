/**
 * The words the Commit panel prints for an unmerged path (DESIGN.md 2.2 status
 * column, 2.10.5).
 *
 * Two rules shape this file, and both come from measurement rather than taste.
 *
 * **The seven labels are git's, not ours.** `.tmp/cstate-1212/words.log` captures
 * what `git status` itself says for each injected stage set — `both deleted`,
 * `added by us`, `added by them`, `deleted by them`, `deleted by us`, `both added`,
 * `both modified` — and the Chinese column translates those same seven phrases.
 * Inventing friendlier wording would split the vocabulary: a developer who has read
 * `deleted by them` in a terminal, a CI log or a colleague's screenshot has to meet
 * the same three words here. This is 2.10.4's rule applied to conflict copy — the
 * interface speaks git's language where git's language is already the industry's.
 *
 * **The letters never render.** `DU` and `UD` are two letters apart and mean
 * opposite things; telling them apart requires knowing that porcelain's first column
 * is index-vs-HEAD and the second is worktree-vs-index, which is a fact about git's
 * output format rather than about the user's repository (and, as
 * `.tmp/cstate-1212/measured.log` shows, the letters do not even describe the
 * worktree: the code is identical whether or not the file exists on disk). The
 * letters stay in the engine for diagnostics — `ConflictState::code` — and this file
 * is where they stop.
 *
 * `satisfies` rather than a `Record` annotation, so that both a missing state and a
 * name that is not one of the seven are compile errors while the values keep their
 * literal key types. A state added on the Rust side then fails the build here instead
 * of rendering one row without a qualifier — the exact failure this field exists to
 * remove. The engine's counterpart for iteration is `ConflictState::ALL`.
 */

import type { ConflictState } from '../api/types';

/** Catalog key of the one-line state label, which is also the row's tooltip. */
const STATE_LABEL = {
  both_deleted: 'conflict.stateBothDeleted',
  added_by_us: 'conflict.stateAddedByUs',
  added_by_them: 'conflict.stateAddedByThem',
  deleted_by_them: 'conflict.stateDeletedByThem',
  deleted_by_us: 'conflict.stateDeletedByUs',
  both_added: 'conflict.stateBothAdded',
  both_modified: 'conflict.stateBothModified',
} satisfies Record<ConflictState, string>;

/**
 * One sentence per state: what the index actually holds, and therefore which way the
 * user's decision goes. The conflict list is the first surface that shows this, and it
 * shows it *before* the editor opens, which is the point — `both_modified` and
 * `deleted_by_us` both carry a `!` badge and both open the same three-way editor, but
 * in one case the user is choosing between two texts and in the other they are
 * deciding whether the file should exist at all. A row that hides that difference
 * makes the surprise land after the resolution rather than before it.
 *
 * Each sentence states the state and the decision it implies; none promises an action
 * this surface does not offer. Restoring a side or confirming a deletion happens by
 * editing the file or through the resolve lane's own buttons, so the copy names the
 * choice instead of a button that is not there.
 */
const STATE_HINT = {
  both_deleted: 'conflict.stateBothDeletedHint',
  added_by_us: 'conflict.stateAddedByUsHint',
  added_by_them: 'conflict.stateAddedByThemHint',
  deleted_by_them: 'conflict.stateDeletedByThemHint',
  deleted_by_us: 'conflict.stateDeletedByUsHint',
  both_added: 'conflict.stateBothAddedHint',
  both_modified: 'conflict.stateBothModifiedHint',
} satisfies Record<ConflictState, string>;

export function conflictStateLabelKey(state: ConflictState): string {
  return STATE_LABEL[state];
}

export function conflictStateHintKey(state: ConflictState): string {
  return STATE_HINT[state];
}
