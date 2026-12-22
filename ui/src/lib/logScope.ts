/**
 * The branch filter's data: turning `selectedRefs` into the text its chip shows.
 *
 * The tree already marks scoped rows, but a mark is not a sentence and not a
 * guaranteed sighting: the tree can be scrolled away, collapsed, or filtered by
 * its own search while the narrowed list stays on screen. D32 says the interface
 * must not show less than it knows, so the scope gets a name that does not
 * scroll, cannot be filtered, and disappears only when the scope itself is empty.
 *
 * Since D177 that name lives on the toolbar chip (`分支：main +2 ×`) rather than
 * in a bar of its own under the toolbar: one fact, one surface.
 */
import { shortHash } from './format';

/**
 * One name fits a 505px toolbar chip beside three other filters without pushing
 * the actions off the row; the rest fold into `+N`, whose tooltip lists every
 * leftover key — the full set stays reachable, which is the part D32 requires.
 * (The bar this replaced could afford two names because it owned a whole line.)
 */
export const MAX_VISIBLE_SCOPE_CRUMBS = 1;

export interface ScopeCrumb {
  /** The ref key, used for the React key and the tooltip. */
  key: string;
  /** What the bar prints: a branch/tag name or a short hash. */
  label: string;
}

/**
 * A key without a known prefix is a bare oid — `headRefKey` hands that back for a
 * detached HEAD, where no ref exists to name. Printing the oid whole would push
 * every other crumb out of the bar, so it is shortened the same way the details
 * pane shortens a hash.
 */
export function scopeCrumbLabel(key: string): string {
  if (key.startsWith('local:')) return key.slice('local:'.length);
  if (key.startsWith('remote:')) return key.slice('remote:'.length);
  if (key.startsWith('tag:')) return key.slice('tag:'.length);
  return shortHash(key);
}

export function splitScopeCrumbs(
  keys: readonly string[],
  limit: number = MAX_VISIBLE_SCOPE_CRUMBS,
): { shown: ScopeCrumb[]; hidden: ScopeCrumb[] } {
  const all = keys.map((key) => ({ key, label: scopeCrumbLabel(key) }));
  return { shown: all.slice(0, limit), hidden: all.slice(limit) };
}
