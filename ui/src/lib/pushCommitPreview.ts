/**
 * The Push dialog's per-commit file preview (DESIGN.md D245 ⑤).
 *
 * The preview lists the commits on their way out; picking one unfolds the files
 * that commit touched so the user can choose one and open it in the main panel's
 * diff. The API answers `ChangedFileDto[]` — path, kind, and (for a rename)
 * `oldPath` — while a row needs three things the DTO does not carry: a React key
 * that stays unique even when git reports the same path twice, a label with the
 * shared rename arrow, and the kind for the shared status badge. Keeping that
 * derivation here (rather than in the component) makes the ordering and key
 * contract testable without a DOM.
 */

import type { ChangedFileDto, ChangeKind } from '../api/types';
import { renameSourceOf } from './changeTree';
import { RENAME_ARROW } from './format';

export interface PushCommitFileRow {
  /** React row key: unique within one read, including duplicate path/kind rows. */
  key: string;
  /** The path the diff is opened for (the destination path of a rename). */
  path: string;
  /** What the row shows: `path`, or `old → path` for a rename with a source. */
  label: string;
  /** Carried unchanged so the component can use CHANGE_BADGE / badgeClass. */
  kind: ChangeKind;
}

/**
 * Build the rows for one commit's `changedFiles`, keeping the engine's order.
 *
 * The rename arrow goes through `renameSourceOf`, the one gate the commit tree
 * and the Log details pane use. The kind check is deliberate: a `copy` also
 * carries its source in `oldPath` because the model has no copied kind, but an
 * arrow there would claim a rename that never happened. A missing or empty
 * `oldPath` likewise leaves the plain path, never a dangling arrow.
 *
 * The index in the key is not decoration: git can report the same path more
 * than once (for example a type change alongside a content row), and a key
 * built from path and kind alone would make React silently drop a row. The
 * input array is never mutated.
 */
export function buildPushCommitFileRows(files: readonly ChangedFileDto[]): PushCommitFileRow[] {
  return files.map((file, index) => {
    const oldPath = renameSourceOf(file);
    return {
      key: `${file.path}:${file.kind}:${index}`,
      path: file.path,
      label: oldPath ? `${oldPath} ${RENAME_ARROW} ${file.path}` : file.path,
      kind: file.kind,
    };
  });
}
