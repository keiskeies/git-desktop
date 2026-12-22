import type { ChangeDto } from '../api/types';
// ONE change identity for the whole repo (TASK-dual-counts §2.4 Option A). The
// brief believed `changeKey` was private and asked for its implementation to be
// moved HERE and re-wired into changeTree.ts. Disk said otherwise BEFORE this
// file existed: changeTree.ts already EXPORTS `changeKey` (:46) and
// CommitPanel.tsx / RollbackDialog.tsx already import it from there. Relocating
// it would churn two consumers for zero behavioural gain and break §2.4's own
// "byte-equivalent" spirit, so this module keeps the invariant Option A was
// after — one implementation, reachable from here via re-export. The test file
// pins it twice: a regex pin that this module contains no local `stage:path`
// concatenation, and a runtime pin that the re-exported function is the SAME
// reference changeTree.ts exports.
export { changeKey } from './changeTree';

/**
 * "Partially staged" companion index for the change tree
 * (TASK-dual-counts §2.1; DESIGN.md 2.12 「不可用项禁用并给原因」 and D52③
 * 「控件必须说实话」 applied to stage state).
 *
 * `buildChangeSections` splits the snapshot into Staged / Unstaged /
 * Unversioned sections, so a file whose edit is HALF staged lives on two rows
 * in two sections. A user reading only the Staged section cannot know the
 * commit they are about to make is not the change they are looking at — the
 * other half sits in a section they are not looking at. This index is the
 * answer: a hit for a path means "this path has rows on BOTH sides", and each
 * side carries the honest per-side numbers the engine already emits
 * (`ChangeDto.additions`/`.deletions`, one `git diff --cached --numstat -z` /
 * `git diff --numstat -z` pass per stage in session.rs `attach_counts`).
 */

/** One side's honest numbers. Absent fields = git refused to tell (binary, count-less lane). */
export interface PartialSideCounts {
  adds?: number;
  dels?: number;
}

/** Both sides of one path; present on the Map only when BOTH sides have rows. */
export interface PartialSides {
  staged?: PartialSideCounts;
  unstaged?: PartialSideCounts;
}

/**
 * Index every path that appears on BOTH stages, keyed by path.
 *
 * - WHY keyed by `path` while identity speaks `changeKey` (`stage:path`):
 *   `changeKey` is a full ROW identity (which checkbox, which selection key);
 *   this index is a cross-row FACT about one path — its whole purpose is to
 *   join the two `changeKey` rows of the same path, so the join key must be
 *   the `path` half they share (engine identity agrees: `ChangeKey { path,
 *   stage }` in core/src/domain/change.rs). The key discipline the brief
 *   demands holds by construction: the join uses `change.path`, the exact
 *   field `changeKey` embeds — the two halves of one DTO, so they cannot
 *   drift into "two unrelated things".
 * - WHY both-sides-only: a Map hit must mean "another half hides in the
 *   section you are not looking at". If every row hit, the badge would mark
 *   every row and stop carrying information (brief §2.1).
 * - WHY `kind` is not consulted: identity on disk ignores it on purpose
 *   (`ChangeKey` has no kind field; `changeKey` formats stage:path only), so a
 *   staged `renamed` row and an unstaged `modified` row on the same path are
 *   two halves of one file and must join. Renames attribute their numstat to
 *   the NEW path on both sides (parse_numstat_z), so the paths still line up.
 *   The test file pins this against the implementation, not a guess (brief §5.5).
 * - WHY untracked rows are skipped: they live in the Unversioned section and
 *   git has no index half of them, so "partially staged" can never be true for
 *   them — and skipping keeps a path from sneaking a bogus `unstaged` half in
 *   through an untracked row.
 * - Input discipline (pinned structurally in the test file, brief §5.6): feed
 *   the snapshot's own `ChangeDto[]`, never keys recovered from the tree.
 */
export function indexPartialPaths(changes: ChangeDto[]): Map<string, PartialSides> {
  const stagedHalves = new Map<string, ChangeDto>();
  const unstagedHalves = new Map<string, ChangeDto>();
  for (const change of changes) {
    if (change.kind === 'untracked') continue;
    (change.stage === 'staged' ? stagedHalves : unstagedHalves).set(change.path, change);
  }
  const out = new Map<string, PartialSides>();
  for (const [path, staged] of stagedHalves) {
    const unstaged = unstagedHalves.get(path);
    if (!unstaged) continue; // one-sided → the badge must stay silent
    out.set(path, {
      // `?? undefined` (not `?? 0`), the same posture as changeTree.ts:104:
      // `Some(0)` is "really none", `None`/null is "git refused to tell", and
      // collapsing them would let the tooltip claim "+0 -0" from absent data.
      staged: { adds: staged.additions ?? undefined, dels: staged.deletions ?? undefined },
      unstaged: { adds: unstaged.additions ?? undefined, dels: unstaged.deletions ?? undefined },
    });
  }
  return out;
}

/**
 * Does a side carry at least one honest number? Same question the row-level
 * badge asks in ChangeTree.tsx (`node.adds == null && node.dels == null ? null
 * : …`), named here so the row and the tooltip ask it from one rule. `0`
 * counts as honest ("确实没有"); only nullish means "没有诚实的数字"
 * (changeTreeCounts.test.ts documents that pair).
 */
function sideHasHonestNumber(side: PartialSideCounts): boolean {
  return (side.adds ?? side.dels) !== undefined;
}

/**
 * The tooltip lines as (key, params) pairs — NOT finished sentences, so
 * translation stays in the UI layer (brief §2.1).
 *
 * - Fixed order (staged line, then unstaged line): the staged half is what
 *   the commit will capture and what the user is most likely looking at, so
 *   it reads first in both languages.
 * - A side WITHOUT an honest number emits no line (brief §2.1: 不许用 0 顶替).
 *   Both sides without numbers → empty array, and the UI shows the count-free
 *   fallback tooltip instead of a fabricated sentence.
 * - The `?? 0` fallbacks below fire only when the OTHER field on the same
 *   side is honest, the exact posture the row badge takes in ChangeTree.tsx
 *   (`+{node.adds ?? 0}` renders `+0` for an honest pure-addition file). If
 *   BOTH fields are nullish the line is already gone, so the fallback can
 *   never dress absent data as zero.
 */
export function partialBadgeText(sides: PartialSides): { key: string; options: Record<string, unknown> }[] {
  const lines: { key: string; options: Record<string, unknown> }[] = [];
  if (sides.staged && sideHasHonestNumber(sides.staged)) {
    lines.push({ key: 'commit.partialStaged', options: { adds: sides.staged.adds ?? 0, dels: sides.staged.dels ?? 0 } });
  }
  if (sides.unstaged && sideHasHonestNumber(sides.unstaged)) {
    lines.push({ key: 'commit.partialUnstaged', options: { adds: sides.unstaged.adds ?? 0, dels: sides.unstaged.dels ?? 0 } });
  }
  return lines;
}
