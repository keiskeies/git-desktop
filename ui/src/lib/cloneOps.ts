import type { CloneResultDto } from '../api/types';

/**
 * How long a partial-clone notice stays on screen.
 *
 * Same choice as `PROBLEM_NOTICE_SECONDS` (lib/fetchOps.tsx:23) and for the same reason: the
 * notice names folders the user has to act on — a submodule that is not there — so it must not
 * expire mid-read. AntD's 4.5s default is timed for a notice you only glance at.
 */
export const CLONE_PROBLEM_NOTICE_SECONDS = 0;

/**
 * What a clone result says: the engine's headline plus the detail lines that make it specific.
 *
 * Split from the AntD call the way `lib/remoteAddFlow.ts` splits its notice (words here, JSX in
 * the dialog) so the product rules are unit-testable without a component: the headline is always
 * `summaryKey` (chosen in Rust, so no translation can upgrade a partial clone into an unqualified
 * success) and the details are non-empty exactly when the clone is incomplete — which is the one
 * condition the dialog branches on for green-versus-warning, the same contract `reportFetch`
 * implements.
 *
 * The details list is *git's* report, not the tree's truth, and that distinction is load-bearing:
 * probe60 `B1` measured a recursion that aborted on one child and left a *second* child present
 * but hollow without ever naming it. So nothing here may claim to be the full shortfall — see
 * `clone.partial`, which names what git reported and stops. The exhaustive lane is the
 * Submodules panel, whose hollow detector reads the tree instead of git's stderr.
 *
 * `name` is the destination the user asked for — the same value `clone.done` interpolates. Both
 * sentences name the folder because the question after a clone is always "and where is it", and
 * a partial notice that only names what is missing leaves the successful half unconfirmed.
 */
export function cloneReportLines(
  result: CloneResultDto,
  t: (key: string, options?: Record<string, unknown>) => string,
  name: string,
): { headline: string; details: string[] } {
  const details: string[] = [];
  const named = result.failedSubmodules.filter((row) => row.label !== null && row.label !== undefined);
  for (const row of named) {
    details.push(
      row.url
        ? t('clone.partialEntry', { path: row.label, url: row.url })
        : t('clone.partialBare', { path: row.label }),
    );
  }
  // git named a child but gave neither a usable path nor its own word: rarer than the rows above
  // (it needs the summary line to be missing while the absolute line is present) and it must not
  // silently vanish, or the count the user can see in the panel disagrees with this list.
  const unnamed = result.failedSubmodules.length - named.length;
  if (unnamed > 0) details.push(t('clone.partialUnnamed', { count: unnamed }));
  const hint = hintKeyFor(result);
  if (hint) details.push(t(hint));
  return {
    headline: t(result.summaryKey, { name, defaultValue: result.summaryKey }),
    details,
  };
}

/**
 * The 「what do I do now」 key, or `null` when no such sentence may be claimed.
 *
 * The route comes from the engine (`CloneResultDto.repairRoute`) because the alternative is a guess
 * the UI would have to get right on its own, and both cheap guesses are measurably wrong. Testing
 * the label for a `/` sends `vendor/a` — a direct submodule, a real panel row, repairable by that
 * exact path (probe61 `F2`/`C`/`R`) — off to "open another repository". Testing git's own word
 * instead (`Failed to clone 'deep'`) claims the panel lists `deep` when it lists only `child`
 * (probe60 `A2`). So the engine compares each proven path against the destination's index — the
 * same `ls-files -s -z` the Submodules panel joins its rows onto — and this function only maps the
 * answer to copy.
 *
 * `null` (no line at all) is a designed outcome, not a missing case: when a child cannot be placed
 * inside the destination, or the index could not be read, both sentences would assert something we
 * do not know. The notice still names the folders and the sources git tried, which is the useful
 * half of the report, and the Submodules panel is reachable regardless because it reads the tree.
 */
function hintKeyFor(result: CloneResultDto): string | null {
  switch (result.repairRoute ?? null) {
    case 'panel':
      return 'clone.partialPanelHint';
    case 'nested':
      return 'clone.partialNestedHint';
    case 'mixed':
      return 'clone.partialMixedHint';
    default:
      return null;
  }
}
