import type { ReactNode } from 'react';
import type { FetchResultDto } from '../api/types';

/**
 * The pieces of the AntD app context a fetch report needs, taken as plain structural
 * types so this module stays free of AntD instance imports (the instances come from
 * `App.useApp()`, which is per-component).
 */
export interface FetchReportDeps {
  t: (key: string, options?: Record<string, unknown>) => string;
  message: { success: (content: ReactNode) => void };
  notification: { warning: (config: { message: ReactNode; description?: ReactNode; duration?: number }) => void };
}

/**
 * How long a fetch problem stays on screen.
 *
 * AntD's default 4.5s is timed for a notice you only read. This one names remotes the
 * user has to act on — an expired token or an unreachable host — so it stays until
 * dismissed by hand (`0`), the same choice as the external-tool notice, the other
 * actionable notice in the app (lib/openEditor.tsx).
 */
const PROBLEM_NOTICE_SECONDS = 0;

/**
 * Whether every remote the fetch was asked to contact actually answered.
 *
 * A mirror of `FetchResultDto::is_complete` on the Rust side, which is a helper
 * rather than a wire field — the DTO carries the two lists it derives the answer from,
 * so there is exactly one number on the wire per remote and no flag that can disagree
 * with them. Both consumers of that answer (the toast path here and the inline report in
 * the failure dialog) go through this function so "complete" means one thing app-wide.
 */
export function fetchIsComplete(result: FetchResultDto): boolean {
  return result.failed.length === 0 && result.remaining.length === 0;
}

/**
 * What a fetch result says, as plain text: one headline plus zero or more detail
 * lines.
 *
 * Split out of {@link reportFetch} because the failure dialog now shows the same
 * answer inline (the shallow-history recovery downloads inside that dialog, and its
 * verdict has to stay on screen next to the push it was meant to fix). Two call sites
 * reading the DTO directly is how the *failed* / *not contacted* distinction — the one
 * thing this report gets right — ends up worded two different ways.
 */
export function fetchReportLines(
  result: FetchResultDto,
  t: (key: string, options?: Record<string, unknown>) => string,
): { headline: string; details: string[] } {
  const headline = t(result.summaryKey, { defaultValue: result.summaryKey });
  const details: string[] = [];
  const failed = result.failed.map((entry) => entry.remote);
  if (failed.length > 0) details.push(t('sync.fetchFailedRemotes', { names: failed.join(', ') }));
  if (result.remaining.length > 0) {
    details.push(t('sync.fetchUnreachedRemotes', { names: result.remaining.join(', ') }));
  }
  return { headline, details };
}

/**
 * Reports what a fetch actually did (DESIGN.md 2.4.1 / 2.11.1).
 *
 * The sentence is the engine's (`summaryKey`), never a UI-side guess from a boolean: the
 * engine knows whether the user asked for one remote or all of them and whether the run
 * was stopped, and a UI that re-derived the message from `failed.length === 0` would call
 * an interrupted fetch a success.
 *
 * A clean fetch gets the quiet transient toast. Anything else gets a corner notification
 * that lists the remotes by name, because "some remotes failed" without a name sends the
 * user to check every account they have. The two lists are labelled separately on purpose:
 * a remote that *failed* needs attention, a remote that was *not contacted* needs nothing
 * except to be fetched again later — conflating them implies a broken account that was
 * never asked (the same distinction the wire type makes between `failed` and `remaining`).
 */
export function reportFetch(result: FetchResultDto, deps: FetchReportDeps): void {
  const { headline, details } = fetchReportLines(result, deps.t);
  if (details.length === 0) {
    deps.message.success(headline);
    return;
  }
  deps.notification.warning({
    message: headline,
    description: details.length > 1 ? details.map((line, index) => <div key={index}>{line}</div>) : details[0],
    duration: PROBLEM_NOTICE_SECONDS,
  });
}
