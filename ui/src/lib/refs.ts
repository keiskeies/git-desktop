import type { RefBadgeDto, RefKindDto } from '../api/types';

/**
 * Reference chips in the commit row (DESIGN.md 5.5 / 2.4.2).
 *
 * The engine already sorts chips by display priority (current branch → local
 * branch → tag → remote), so nothing here re-orders them; this module only
 * decides what is *shown*.
 */

/**
 * Visible chips per row before an explicit `+N` counter appears.
 *
 * Basis: a commit can carry at most one interesting chip per ref class — the
 * checked-out branch, the release tag, the remote tip — so three chips covers
 * the informative case, which is also what the refs column is widened to hold
 * (`--ag-refs-col-max-w`). Beyond that the chips are duplicated history lines,
 * and counting the remainder is deliberate: the previous CSS clipped overflow
 * silently, so a ref could exist and simply not appear. The full list stays
 * reachable in the tooltip and in the uncapped details pane.
 */
export const MAX_VISIBLE_REF_CHIPS = 3;

/** Chip modifier class per ref class; `app.css` owns the colors (5.9 tokens). */
export function refChipClass(kind: RefKindDto): string {
  switch (kind) {
    case 'current_branch':
      return 'ag-ref-chip is-current';
    case 'local_branch':
      return 'ag-ref-chip is-local';
    case 'tag':
      return 'ag-ref-chip is-tag';
    case 'remote_branch':
      return 'ag-ref-chip is-remote';
  }
}

/**
 * `Compact References View` (5.5).
 *
 * Drops a remote-tracking chip `<remote>/<name>` when the same commit also
 * carries a local branch `<name>`: the local chip already identifies that line
 * of history, and the sync state of the remote tip belongs to the branch tree
 * (2.4.1), not to the log row. A remote tip with no local counterpart stays — it
 * is the only chip that tells you commits exist upstream.
 */
export function compactRefBadges(badges: readonly RefBadgeDto[]): RefBadgeDto[] {
  const localNames = new Set(
    badges
      .filter((badge) => badge.kind === 'local_branch' || badge.kind === 'current_branch')
      .map((badge) => badge.name),
  );
  return badges.filter((badge) => {
    if (badge.kind !== 'remote_branch') return true;
    const separator = badge.name.lastIndexOf('/');
    if (separator < 0) return true;
    return !localNames.has(badge.name.slice(separator + 1));
  });
}

/**
 * `Tag Names` (5.5): tag chips are opt-in because release tags are dense in
 * long-lived repositories and would otherwise dominate every row near a release.
 */
export function visibleRefBadges(
  badges: readonly RefBadgeDto[],
  options: { tagNames: boolean; compact: boolean },
): readonly RefBadgeDto[] {
  const filtered = options.tagNames ? badges : badges.filter((badge) => badge.kind !== 'tag');
  return options.compact ? compactRefBadges(filtered) : filtered;
}
