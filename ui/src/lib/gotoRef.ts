/**
 * Pure resolver for §5.4 Go to Hash / Branch / Tag.
 *
 * This module only CLASSIFIES what the user typed; it never touches git or an
 * engine API. The dialog and CommitListPane do the store work. Keeping the
 * rules here lets the acceptance suite exercise every accepted and refused
 * spelling without a DOM.
 *
 * Accepted spellings:
 * - hex, 4–40 digits (full or abbreviated, case-insensitive) → a loaded row
 *   when the prefix matches exactly one commit (ambiguous prefixes are named as
 *   such, never guessed), otherwise the explicit hash-filter lane (`filter.hash`);
 * - `refs/heads/x`, a local branch name → local ref key;
 * - `refs/tags/x` or a tag name → tag ref key;
 * - `origin/x` (or `refs/remotes/origin/x`) → remote ref key.
 * Anything that is a revision expression (`A..B`, `main@{1}`, `HEAD~1`, a
 * leading `-`, whitespace) is refused with its own classification. A plain
 * name with no loaded branch/tag is `notFound`, never a text search: the
 * requirement is explicit that a wrong name must not run a message search.
 */
import type { BranchTreeDto } from '../api/types';
import { localRefKey, remoteRefKey, tagRefKey } from './logRefSelect';

/** Git's own minimum abbreviation length (`core.abbrev`); below this we do not guess. */
export const GOTO_HASH_MIN = 4;
/** SHA-1 object ids; longer hex is refused rather than handed to the engine. */
export const GOTO_HASH_MAX = 40;

export type GotoError =
  | 'empty'
  | 'whitespace'
  | 'option'
  | 'expression'
  | 'hashLength'
  | 'notFound'
  | 'ambiguous';

export type GotoRefKind = 'local' | 'remote' | 'tag';

export interface GotoCommitTarget {
  kind: 'commit';
  /** Exact id of the loaded commit row to select. */
  id: string;
}

export interface GotoHashTarget {
  kind: 'hash';
  /** The lowercased hex prefix for the store's explicit hash filter. */
  hash: string;
}

export interface GotoRefTarget {
  kind: 'ref';
  refKind: GotoRefKind;
  /** Store selection key (`local:x`, `remote:origin/x`, `tag:x`). */
  refKey: string;
  /** The tip the branch tree reports for this ref. */
  oid: string;
  /** Display name: local/tag short name, or `remote/name` for a remote branch. */
  name: string;
}

export interface GotoErrorTarget {
  kind: 'error';
  error: GotoError;
}

export type GotoTarget = GotoCommitTarget | GotoHashTarget | GotoRefTarget | GotoErrorTarget;

/** The log-namespace copy key for each refusal. Kept beside the union so a new error cannot ship without wording. */
export const GOTO_ERROR_KEYS: Record<GotoError, string> = {
  empty: 'log.gotoErrorEmpty',
  whitespace: 'log.gotoErrorWhitespace',
  option: 'log.gotoErrorOption',
  expression: 'log.gotoErrorExpression',
  hashLength: 'log.gotoErrorHashLength',
  notFound: 'log.gotoErrorNotFound',
  ambiguous: 'log.gotoErrorAmbiguous',
};

const HEX_ONLY = /^[0-9a-f]+$/i;
/** Revision syntax that is deliberately outside this feature (never concatenated into a command line). */
const REV_EXPRESSION = /\.\.|@\{|[~^:?*\[\\]|@$|\.lock$|\/$|\/\/|^\//;

const errorOf = (error: GotoError): GotoErrorTarget => ({ kind: 'error', error });

function localTarget(branch: BranchTreeDto['local'][number]): GotoRefTarget {
  return { kind: 'ref', refKind: 'local', refKey: localRefKey(branch.name), oid: branch.id, name: branch.name };
}

function remoteTarget(remote: string, branch: BranchTreeDto['local'][number], display: string): GotoRefTarget {
  return { kind: 'ref', refKind: 'remote', refKey: remoteRefKey(remote, branch.name), oid: branch.id, name: display };
}

function tagTarget(tag: BranchTreeDto['tags'][number]): GotoRefTarget {
  return { kind: 'ref', refKind: 'tag', refKey: tagRefKey(tag.name), oid: tag.id, name: tag.name };
}

/** Resolve a branch/tag spelling against the live tree. Never returns a commit target: the caller checks the loaded rows by oid. */
function lookupRef(raw: string, tree: BranchTreeDto | null): GotoRefTarget | GotoErrorTarget {
  if (!tree) return errorOf('notFound');
  const heads = 'refs/heads/';
  const tags = 'refs/tags/';
  const remotes = 'refs/remotes/';
  if (raw.startsWith(heads)) {
    const name = raw.slice(heads.length);
    const branch = tree.local.find((entry) => entry.name === name);
    return branch ? localTarget(branch) : errorOf('notFound');
  }
  if (raw.startsWith(tags)) {
    const name = raw.slice(tags.length);
    const tag = tree.tags.find((entry) => entry.name === name);
    return tag ? tagTarget(tag) : errorOf('notFound');
  }
  if (raw.startsWith(remotes)) {
    const rest = raw.slice(remotes.length);
    for (const group of tree.remotes) {
      if (!rest.startsWith(`${group.remote}/`)) continue;
      const branch = group.branches.find((entry) => entry.name === rest.slice(group.remote.length + 1));
      if (branch) return remoteTarget(group.remote, branch, rest);
    }
    return errorOf('notFound');
  }
  const local = tree.local.find((entry) => entry.name === raw);
  if (local) return localTarget(local);
  // A remote branch is addressed by the qualified `remote/name` form only, so a
  // remote called `origin` cannot shadow a local branch called `origin/main`
  // (local was checked first) and a bare `main` never silently means origin/main.
  for (const group of tree.remotes) {
    const branch = group.branches.find((entry) => `${group.remote}/${entry.name}` === raw);
    if (branch) return remoteTarget(group.remote, branch, raw);
  }
  const tag = tree.tags.find((entry) => entry.name === raw);
  if (tag) return tagTarget(tag);
  return errorOf('notFound');
}

/**
 * Classify one dialog input against the loaded commits and the branch tree.
 *
 * Order: whitespace/syntax refusals, then hex against loaded rows (exactly one
 * loaded match → `commit`, several → `ambiguous`, none → `hash`), then the
 * branch tree. Hex outside 4–40 is refused unless a branch/tag literally has
 * that name — the abbreviation rule is about hashes, not about forbidding a
 * branch named `abc`.
 */
export function resolveGoto(
  raw: string,
  commits: readonly { id: string }[],
  tree: BranchTreeDto | null,
): GotoTarget {
  if (raw === '') return errorOf('empty');
  if (raw !== raw.trim() || /\s/.test(raw)) return errorOf('whitespace');
  if (raw.startsWith('-')) return errorOf('option');
  if (HEX_ONLY.test(raw)) {
    const needle = raw.toLowerCase();
    if (needle.length >= GOTO_HASH_MIN && needle.length <= GOTO_HASH_MAX) {
      const hits = commits.filter((commit) => commit.id.toLowerCase().startsWith(needle));
      if (hits.length === 1) return { kind: 'commit', id: hits[0].id };
      if (hits.length > 1) return errorOf('ambiguous');
      return { kind: 'hash', hash: needle };
    }
    const named = lookupRef(raw, tree);
    return named.kind === 'ref' ? named : errorOf('hashLength');
  }
  if (REV_EXPRESSION.test(raw)) return errorOf('expression');
  return lookupRef(raw, tree);
}

/** Whether a resolved target points at a loaded commit row (a ref whose tip is on screen counts as a hit). */
export function loadedCommitOf(target: GotoTarget, commits: readonly { id: string }[]): string | null {
  if (target.kind === 'commit') return target.id;
  if (target.kind !== 'ref') return null;
  const hit = commits.find((commit) => commit.id === target.oid || commit.id.startsWith(target.oid));
  return hit ? hit.id : null;
}
