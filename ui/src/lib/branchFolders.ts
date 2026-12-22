/**
 * Branch names as a tree (DESIGN.md 2.4.1, D178).
 *
 * Git branch names are slash paths, and the reference draws them that way: the
 * row for `backup/pre-scrub-main` in IntelliJ is a `backup` folder with a
 * `pre-scrub-main` branch inside it, not one row printing the whole slash path.
 * This module turns a flat list into that shape and nothing else — no state, no
 * sort, no filtering — because the pane already owns all three and a model that
 * also sorted would have to be told what "HEAD first" means.
 *
 * Why a folder row is worth the extra row: the pane is 220–240px wide and a
 * deeply named branch prints as `backup/pre-scru…`, which names neither the
 * group nor the branch. Folded, the group is one row that can be collapsed and
 * the leaf prints in full at the indent that says which group it belongs to.
 *
 * Order is the caller's, preserved: a folder appears where its **first** branch
 * appeared, and the branches inside it keep their relative order. That is what
 * keeps the reference's own arrangement — HEAD first, then the rest — surviving
 * the fold: the head branch does not move because its folder was inserted where
 * it already stood.
 *
 * A folder is NOT compressed when it holds one child (`backup` with only
 * `pre-scrub-main` stays a folder, exactly as the reference draws it): the folder
 * row is the name of the group, and `backup/pre-scrub-main` → `pre-scrub-main`
 * would hide which group the branch is in, which is the thing the fold is for.
 */

/** One folder level: a group of branches sharing a slash prefix. */
export interface BranchFolder<T> {
  kind: 'folder';
  /** The single segment this folder is named by, e.g. `backup`. */
  name: string;
  /**
   * The slash path this folder stands for, e.g. `backup` or `feature/x`.
   *
   * Identity is the path, not the name: two nested folders can share a segment
   * (`a/x` and `b/x`), and a fold keyed by the name would collapse both at once.
   */
  path: string;
  children: BranchTreeNode<T>[];
}

/** A branch at the leaf: what the row prints is the last segment. */
export interface BranchLeaf<T> {
  kind: 'leaf';
  /** The last segment of the branch name — the row's text. */
  name: string;
  branch: T;
}

export type BranchTreeNode<T> = BranchFolder<T> | BranchLeaf<T>;

interface Pending<T> {
  branch: T;
  /** The segments still to be placed, relative to the level being built. */
  segments: string[];
}

function group<T>(items: Pending<T>[], prefix: string): BranchTreeNode<T>[] {
  const nodes: BranchTreeNode<T>[] = [];
  // Insertion-ordered, and each bucket remembers the slot its folder occupies in
  // `nodes`, so the folder sits where its first branch did rather than at the end.
  const buckets = new Map<string, { slot: number; items: Pending<T>[] }>();

  for (const { branch, segments } of items) {
    const [head, ...rest] = segments;
    if (!head) continue;
    if (rest.length === 0) {
      nodes.push({ kind: 'leaf', name: head, branch });
      continue;
    }
    let bucket = buckets.get(head);
    if (!bucket) {
      bucket = { slot: nodes.length, items: [] };
      buckets.set(head, bucket);
      nodes.push({ kind: 'folder', name: head, path: prefix ? `${prefix}/${head}` : head, children: [] });
    }
    bucket.items.push({ branch, segments: rest });
  }

  for (const bucket of buckets.values()) {
    const folder = nodes[bucket.slot];
    if (folder.kind === 'folder') folder.children = group(bucket.items, folder.path);
  }
  return nodes;
}

/**
 * Folds `branches` — already filtered and sorted by the caller — into the tree the
 * pane draws. `nameOf` is the branch's full name (`feature/x`), because that is
 * the only field the split needs and the pane's own rows may carry other fields.
 *
 * Empty segments are dropped (`a//b` is `a/b`), a name that is only slashes
 * produces no row, and a folder path is never emitted empty — git allows odd refs,
 * and a tree row with no glyph would be a row the user cannot click.
 */
export function foldBranches<T>(branches: readonly T[], nameOf: (branch: T) => string): BranchTreeNode<T>[] {
  return group(
    branches.map((branch) => ({
      branch,
      segments: nameOf(branch)
        .split('/')
        .filter((segment) => segment !== ''),
    })),
    '',
  );
}
