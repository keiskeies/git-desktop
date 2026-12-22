import type { Settings } from '../api/types';
import { effectiveGit } from './settingsScope';

/**
 * UI mirror of `ProtectedBranches` in core/src/domain/protected.rs (DESIGN.md 2.10.4).
 * This is a pre-flight hint, not enforcement: the router's `refuse_if_head_protected` /
 * `ensure_branch_writable` stay the single authority, and the engine's translated
 * `branch.protected` sentence still renders when a surface acts on a stale read. The
 * mirror exists so a menu can disable what the engine would refuse -- disabled in
 * place with a reason, never hidden (DESIGN.md D52 ③) -- instead of teaching the user
 * that protection is decoration by letting the row dispatch into an error toast.
 */

/**
 * Mirrors `match_pattern` (protected.rs:49-57): exact name, bare `*` (every branch),
 * or one *trailing* `*` as a prefix wildcard (`release/*`). Matching is
 * case-sensitive because git ref names are, and a leading/embedded `*` is a literal,
 * exactly as in Rust (`strip_suffix` only ever peels the tail).
 */
export function matchProtectedPattern(pattern: string, branch: string): boolean {
  if (pattern === '*') return true;
  if (pattern.endsWith('*')) return branch.startsWith(pattern.slice(0, -1));
  return pattern === branch;
}

/**
 * Rust `String`'s Ord is UTF-8 byte order, and UTF-8 preserves code-point order, so
 * this is the byte-order sort `ProtectedBranches::new` gets. JS's default sort
 * compares UTF-16 code units and diverges from code-point order between astral
 * characters (U+10000+) and U+E000..U+FFFF. Only the pattern a refusal *names* can
 * differ -- but naming a rule the engine's context line would not name is exactly the
 * drift this mirror exists to prevent, so it sorts the way Rust sorts.
 */
function compareCodePoints(a: string, b: string): number {
  const left = Array.from(a);
  const right = Array.from(b);
  const shared = Math.min(left.length, right.length);
  for (let index = 0; index < shared; index += 1) {
    const diff = (left[index].codePointAt(0) ?? 0) - (right[index].codePointAt(0) ?? 0);
    if (diff !== 0) return diff;
  }
  return left.length - right.length;
}

/**
 * Mirrors `ProtectedBranches::new` (protected.rs:10-19): trim every entry, drop the
 * blanks, then sort and dedup. The sort is load-bearing for the answer, not just
 * storage: `matching_pattern` reports the first match in *sorted* order, so with an
 * overlapping list (`feature/x` and `feature/*`) the UI names the same rule the
 * engine's `branch.protected` context names.
 */
export function normalizeProtectedPatterns(patterns: readonly string[]): string[] {
  const trimmed = patterns.map((pattern) => pattern.trim()).filter((pattern) => pattern.length > 0);
  trimmed.sort(compareCodePoints);
  return trimmed.filter((pattern, index) => index === 0 || pattern !== trimmed[index - 1]);
}

/**
 * Mirrors `matching_pattern` (protected.rs:41-46): the rule that fires, or `null`
 * when the branch is free. A refusal has to name the rule, because a list carrying
 * `release/*` is incomprehensible to a user told `release/2.0` is protected.
 */
export function matchingProtectedPattern(patterns: readonly string[], branch: string): string | null {
  for (const pattern of normalizeProtectedPatterns(patterns)) {
    if (matchProtectedPattern(pattern, branch)) return pattern;
  }
  return null;
}

/**
 * The effective answer for one repository: the list resolves through `effectiveGit`
 * (the one scope mirror -- a repository override *replaces* the global list, and an
 * explicitly empty override protects nothing even while the global list would, the
 * asymmetry `empty_scope_protects_nothing` anchors in Rust). `branch` is the current
 * HEAD branch; a detached HEAD has no name to match and the engine refuses only when
 * `head().branch` is `Some`, so no branch means no guard.
 */
export function protectedPatternFor(
  settings: Settings,
  repository: string | null,
  branch: string | null | undefined,
): string | null {
  if (!branch) return null;
  return matchingProtectedPattern(effectiveGit(settings, repository).protectedBranches, branch);
}
