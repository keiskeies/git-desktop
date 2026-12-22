/**
 * Split announcement for 「add a remote, then fetch it right away」 (DESIGN.md D52④).
 *
 * The config write and the network read are two results and must be narrated as
 * two results: a refused fetch may never be worded as 「adding failed」 — the
 * remote *is* in the config, and telling the user otherwise sends them to fix
 * something that is not broken. The add-success toast is fired by the dialog
 * before any fetch starts; what is decided here is only what the *fetch* half
 * says afterwards.
 *
 * Deliberately free of runtime imports. The decision reads the fetch report —
 * headline, detail lines, completeness — as computed by the caller with
 * `fetchReportLines`/`fetchIsComplete` (lib/fetchOps.tsx), so that one
 * implementation still owns the reading of the DTO. Importing them *here*
 * would drag a JSX file into `node --test`: scripts/test-loader.mjs compiles
 * every source with esbuild's plain `ts` loader (test-loader.mjs:43), which
 * chokes on JSX, so any value import from a `.tsx` breaks the unit suite.
 * Every other module under test in src/lib/__tests__ is plain `.ts` for the
 * same reason; the dialog is the one place that needs both halves together.
 */

/**
 * How long the added-but-fetch-failed notice stays on screen.
 *
 * Copies `PROBLEM_NOTICE_SECONDS` (lib/fetchOps.tsx:23): this is the same class
 * of notice — it names a remote the user has to act on (bad URL, refused
 * auth) — so it stays until dismissed rather than expiring mid-read.
 */
export const AFTER_ADD_PROBLEM_NOTICE_SECONDS = 0;

export interface AfterAddFetchOk {
  ok: true;
  /** The engine's own summary sentence (`summaryKey`), never a UI-side guess. */
  headline: string;
}

export interface AfterAddFetchProblem {
  ok: false;
  /**
   * The split sentence: the remote was added, only the fetch did not land.
   * Deliberately not the engine headline — the engine sentence describes the
   * fetch alone and would read as 「the fetch failed」 with no mention that
   * the config write survived, which is the exact confusion D52④ registers.
   */
  headline: string;
  /** Which remotes failed / were not contacted, labelled by `fetchReportLines`. */
  details: string[];
}

export type AfterAddFetchNotice = AfterAddFetchOk | AfterAddFetchProblem;

/**
 * Decide the fetch-half notice for a fetch that *completed* (resolved value).
 *
 * `complete` is the caller's `fetchIsComplete(result)` (lib/fetchOps.tsx:34)
 * and `lines` its `fetchReportLines(result, t)` — the one app-wide reading of
 * the DTO stays there; re-deriving completeness here would be the second
 * implementation that the split sentence then disagrees with. A partial or
 * interrupted run can therefore never be rendered as an unqualified done.
 */
export function afterAddFetchNotice(
  lines: { headline: string; details: string[] },
  complete: boolean,
  remoteName: string,
  t: (key: string, options?: Record<string, unknown>) => string,
): AfterAddFetchNotice {
  if (complete) {
    // A clean fetch needs no split sentence: nothing contradicts the add.
    return { ok: true, headline: lines.headline };
  }
  // `complete === false` ⇒ `fetchReportLines` pushed at least one detail line,
  // so the problem sentence always names the remotes it is talking about.
  return { ok: false, headline: t('remotes.addedFetchFailed', { name: remoteName }), details: lines.details };
}

/**
 * The same notice for the other failure channel: a fetch that *threw* (an
 * `ApiError`, e.g. an unreachable host answered before the run started). The
 * engine key goes through the project's loud-fallback idiom
 * (`t(key, { defaultValue: key })`, PushDialog.tsx:273) — an untranslatable
 * refusal shows the raw key rather than a blank or an optimistic sentence.
 */
export function afterAddFetchErrorNotice(
  remoteName: string,
  messageKey: string,
  t: (key: string, options?: Record<string, unknown>) => string,
): AfterAddFetchProblem {
  return {
    ok: false,
    headline: t('remotes.addedFetchFailed', { name: remoteName }),
    details: [t(messageKey, { defaultValue: messageKey })],
  };
}
