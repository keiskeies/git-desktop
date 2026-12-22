import type { BranchTreeDto } from '../api/types';

/**
 * Ref identity for the Log's branch selection.
 *
 * The selection names *refs*, never oids: the oid of the tip at the moment of
 * the click is resolved fresh from the live branch tree on every fetch (the
 * engine keeps receiving oids — `walk_page` seeds its roots once per walk, so
 * the client is the one layer that can answer "what does this ref point at NOW"
 * exactly once per walk instead of once per page, which is what would let a
 * mid-walk move seed a later page from a different history than the frontier it
 * continues).
 *
 * Oids failed as selection identity twice: two refs sharing one tip (a synced
 * `origin/main`, a tag at a branch tip) made one checkbox light up two rows, and
 * a fetch that moved a branch silently dropped the selection while the rows
 * kept answering for the dead tip. A ref key is stable against both.
 *
 * Shapes: `local:<name>`, `remote:<remote>/<name>`, `tag:<name>`. The prefixes
 * mirror the `Select…` dialog's group keys (`local` / `remote:<name>` / `tags`
 * in BranchSelectDialog). `:` separates prefix from name because git itself
 * forbids the byte in every name this scheme embeds: verified against
 * `git check-ref-format` (probed under `.tmp/refsel` with an empty config and
 * `LC_ALL=C`) — `refs/heads/local:main`, `refs/remotes/origin:x` and
 * `refs/tags/tag:v1.0` are all rejected (exit 1), so no real branch, remote or
 * tag can ever forge or collide with a prefixed key.
 */

/** Prefix marking a local-branch key. */
const LOCAL_PREFIX = 'local:';
/** Prefix marking a remote-tracking-branch key (`remote:<remote>/<name>`). */
const REMOTE_PREFIX = 'remote:';
/** Prefix marking a tag key. */
const TAG_PREFIX = 'tag:';

/** The key of a local branch. */
export function localRefKey(name: string): string {
  return `${LOCAL_PREFIX}${name}`;
}

/**
 * The key of a remote-tracking branch. The qualified `<remote>/<name>` form is
 * what makes a remote row distinct from a local branch of the same name, and is
 * safe to join with `/` because a remote name cannot contain `:` (see above),
 * so the split point is unambiguous.
 */
export function remoteRefKey(remote: string, name: string): string {
  return `${REMOTE_PREFIX}${remote}/${name}`;
}

/** The key of a tag. */
export function tagRefKey(name: string): string {
  return `${TAG_PREFIX}${name}`;
}

/**
 * The key the `Branch ▸ HEAD` row toggles, or `null` when there is no HEAD to
 * pin. Attached, it IS the branch row (`local:<headBranch>`) — one ref, one key,
 * so the two rows can never show different checks. Detached, HEAD has no ref
 * that could move, and the honest key is the oid itself: a key with no known
 * prefix, which {@link resolveRefKeys} resolves to itself.
 */
export function headRefKey(head: string | null, headBranch: string | null): string | null {
  if (head === null) return null;
  return headBranch !== null ? localRefKey(headBranch) : head;
}

/** What a selection resolves to against one tree. */
export interface ResolvedRefs {
  /** The tips to start the walk from, in selection order, deduped. */
  oids: string[];
  /** The keys the tree has no row for — deleted refs (see the tree-null note below). */
  missing: string[];
}

/**
 * Resolve selected ref keys against the live branch tree.
 *
 * Order is selection order and the result is deduped by oid: two selected refs
 * at one tip (main + synced origin/main) seed ONE root. Order only has to be
 * stable for the caller's key comparisons — the engine sorts and dedups roots
 * itself (`LogWalkIdentity`).
 *
 * A key with no known prefix is a bare oid (the detached-HEAD rule in
 * {@link headRefKey}) and resolves to itself: a detached HEAD genuinely has no
 * ref that could move, so there is nothing fresher to answer with.
 *
 * `tree === null` means the tree has not loaded, so NOTHING is known about the
 * prefixed keys: they come back `missing` together with empty oids, which is a
 * statement about the caller's knowledge, not about the refs. A caller must not
 * read `missing` as "deleted" while the tree is null — it must wait for the
 * tree instead of fetching on an empty resolution.
 */
export function resolveRefKeys(tree: BranchTreeDto | null, keys: readonly string[]): ResolvedRefs {
  const oids: string[] = [];
  const missing: string[] = [];
  if (tree === null) {
    return { oids, missing: [...keys] };
  }
  const local = new Map(tree.local.map((branch) => [branch.name, branch.id]));
  const remotes = new Map(
    tree.remotes.flatMap((group) => group.branches.map((branch) => [`${group.remote}/${branch.name}`, branch.id])),
  );
  const tags = new Map(tree.tags.map((tag) => [tag.name, tag.id]));
  const seen = new Set<string>();
  for (const key of keys) {
    let oid: string | undefined;
    if (key.startsWith(LOCAL_PREFIX)) oid = local.get(key.slice(LOCAL_PREFIX.length));
    else if (key.startsWith(REMOTE_PREFIX)) oid = remotes.get(key.slice(REMOTE_PREFIX.length));
    else if (key.startsWith(TAG_PREFIX)) oid = tags.get(key.slice(TAG_PREFIX.length));
    else oid = key; // detached-HEAD oid literal; see the doc above.
    if (oid === undefined) {
      missing.push(key);
      continue;
    }
    if (!seen.has(oid)) {
      seen.add(oid);
      oids.push(oid);
    }
  }
  return { oids, missing };
}
