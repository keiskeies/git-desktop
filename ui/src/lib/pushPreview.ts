import type { CommitDto } from '../api/types';
import { isMyCommit, type MeFilter } from '../store/identityStore';

/**
 * The Push dialog's commit preview (DESIGN.md 2.11.3 「预览提交（作者不同标 `*`）」).
 *
 * Two numbers decide this panel and both used to be undocumented — the page the
 * engine is asked for, and how many of the answer is drawn — and they disagreed:
 * the query asked for 50, the list rendered `commits.slice(0, 8)`, and the only
 * explanation ("only the newest 50 are listed") came from `hasMore` and quoted
 * the wrong number. A branch 20 commits ahead therefore showed 8 rows with no
 * hint that 12 existed, the worst shape a confirmation list can take: the user
 * cannot tell a short list from a truncated one.
 */

/**
 * How many ahead commits the preview shows *and* asks for.
 *
 * One constant serves query and render, so the rows on screen are always the
 * whole answer; `hasMore` alone then says whether the outgoing history continues
 * beyond them (the engine probes `limit + 1` for exactly that,
 * `core/src/app/session.rs::push_preview`).
 *
 * 20 is the ceiling on the useful answer rather than a round guess: the panel is
 * a "do I recognise these?" scan in front of an irreversible publish, the box it
 * renders into is capped and scrollable (`.ag-push-preview` in `styles/app.css`),
 * and past a screenful the right surface is the Log window, which has the graph,
 * the refs and the filters. `__tests__/pushPreview.test.ts` pins it inside the
 * engine's page contract so a future raise cannot drift past its clamp while the
 * copy still quotes the old size.
 */
export const PUSH_PREVIEW_LIMIT = 20;

/**
 * The preview commits the user did not author — the rows the panel marks `*`.
 *
 * Returning ids rather than testing each row inside the render keeps the decision
 * in one place: the marks on the rows and the legend under them are two readings
 * of one answer, so the legend can never appear with no mark beside it (or the
 * other way round).
 *
 * `me === null` means the engine could not establish who signs commits *in this
 * repository* (unreadable config, or no usable name/email). That answers with no
 * marks at all, never with "every row is foreign": an unproven identity is not
 * evidence that the user wrote none of these commits (D32 — an affordance must
 * not present an unknown as a finding).
 *
 * "Mine" is `isMyCommit`'s own comparison — the same `MeFilter` the Log's
 * `User ▸ me` and its row dimming use — so the word cannot mean one thing in the
 * Log and another here.
 */
export function foreignAuthorIds(me: MeFilter | null, commits: readonly CommitDto[]): string[] {
  if (!me) return [];
  return commits.filter((commit) => !isMyCommit(me, commit)).map((commit) => commit.id);
}
