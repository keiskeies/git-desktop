/**
 * The drag payload that carries a ref from the branch tree to the commit list.
 *
 * A private MIME type, not `text/plain`: the same gesture would otherwise let a
 * branch name be dropped into an editor or a commit-message box as stray text,
 * where it means nothing and cannot be validated. With a custom type the drop
 * target can recognise exactly this payload, and a drop anywhere else is a
 * no-op rather than an accidental paste.
 *
 * No `:`/`/` guessing happens here — the payload is the very ref key the store
 * and the `Branch ▾` menu use (`lib/logRefSelect`), so a dropped ref and a
 * clicked row narrow to the same selection.
 */
export const REF_DRAG_MIME = 'application/x-ag-ref-key';

/** True when a drag carries a ref key (browsers expose only the type list here). */
export function hasRefDrag(types: readonly string[] | DOMStringList): boolean {
  return Array.from(types).includes(REF_DRAG_MIME);
}
