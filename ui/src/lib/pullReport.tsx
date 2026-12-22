import type { ReactElement, ReactNode } from 'react';
import { Button } from 'antd';
import type { AutoMergeDto } from '../api/types';
import { useUiStore } from '../store/uiStore';

/**
 * What one inbound run (Pull, or the pull half of Update Project) says about the files
 * its merge engine resolved on its own (DESIGN.md 2.10.1).
 *
 * The spec asks for two sentences that look similar and behave differently:
 *
 * - 无冲突 — 「已自动合并 N 个文件」+ [查看]. Nothing needs a decision, so the
 *   sentence is a Toast and the list is one click away inside it.
 * - 部分冲突 — 「自动合并 3，冲突 2」. Both numbers in *one* sentence, because the
 *   engine's claim is that they are a partition (`domain::sync::merge_tally` removes
 *   every conflicted path from the merged set): read together they say how many files
 *   the run touched and how much of it is still the user's to resolve.
 *
 * The third case is the one the app could not express before the engine measured
 * anything. It could only say 「更新完成」, which is true but worthless after a 40-file
 * inbound merge — nothing distinguishes "nothing arrived" from "the release landed".
 * And when the engine *cannot* measure (the gix lane has no commit→commit read, so
 * `autoMerge` is absent rather than zero) this module prints the plain sentence instead
 * of 「已自动合并 0 个文件」. Withholding a number is the rule the codebase already
 * follows for an unreadable one (`api::ChangeDto::additions`); here it is the
 * difference between a quiet "done" and a confident lie.
 *
 * The verdict is returned as a key plus params rather than translated text, because the
 * two kinds of caller need different halves: the surfaces here translate and render,
 * while `lib/recoveryOps.ts` forwards the key to `FailureDialog`, which translates on
 * its own. A module returning strings would serve only the first, and re-deriving these
 * rules in the recovery lane is how the two sentences drift apart.
 *
 * This module deliberately never says the *generic* success sentence. A pull that
 * merged nothing and a pull that could not be counted both render `sync.pullDone`, and
 * that sentence belongs to whichever surface owns the run — the Update Project headline
 * (`lib/updateReport.tsx`) or the caller's own toast — because the recovery legs that
 * use this module (`PushDialog`'s 「更新并推送」, FailureDialog's 「拉取后重试」) continue
 * straight into another command, and a 「更新完成」 on the way through is a second toast
 * for one event.
 */

/**
 * The toast that carries 「已自动合并 N」 + [查看].
 *
 * A Toast, not a corner notification, because DESIGN.md 2.10.1 says 「不弹窗；Toast…」.
 * That is also the reading that survives contact with 2.12.7: the Toast surface owns a
 * context menu (Copy Message / Open Log / Dismiss, implemented by the shell's
 * `UndoToast`), and a notification in the corner has no such menu. It is the reading
 * that survives contact with the *next* click too — AntD keeps a notification until it
 * is dismissed, so a pull whose notice is still on screen when the user opens the
 * Change List would stack a second layer over the panel they went to. And the app's own
 * precedent for the same shape is Smart Checkout: count in a toast, detail one click
 * away in a modal (`CheckoutBlockedDialog`).
 *
 * `openEditor.tsx` and `externalRoles.tsx` do use a notification with a `btn`, and they
 * are not inconsistent: both describe a *refused* action whose target (a settings tab)
 * is not where the user currently is, so the notice has to outlive the current view.
 * An inbound merge that succeeded is the opposite case.
 */
export interface PullViewAction {
  label: string;
  onSelect: () => void;
}

/**
 * A toast body from this lane: the sentence, plus the list one click away when the merge
 * resolved files. {@link PullReportMessage.withAction} is the only thing that builds one,
 * which is what keeps the affordance and the ten-second reading time attached to the one
 * sentence that needs them.
 */
export interface PullToastContentItem {
  sentence: ReactNode;
  action: PullViewAction | null;
}

/**
 * How long the merged-files toast stays up.
 *
 * Ten seconds, the app's existing figure for a notice that offers a button instead of
 * only words — `ACTION_NOTICE_SECONDS` in `lib/openEditor.tsx` and
 * `lib/externalRoles.tsx`, both derived the same way ("roughly double AntD's 4.5s,
 * because the user reads *and* clicks"). This toast is exactly that shape, a count plus
 * 「查看」, so it takes the same value rather than adding a third timing opinion.
 * `__tests__/pullReport.test.ts` re-reads one of those sources so the citation cannot
 * rot, the guard `lib/updateReport.tsx` carries for its own duration.
 */
export const PULL_NOTICE_SECONDS = 10;

/**
 * The `key` of the pull-summary toast.
 *
 * AntD's notification list is keyed and `syncKeyList` replaces the node that already
 * owns a key instead of appending. Without it, a user who pulls twice — likely, since
 * the first summary may have faded before they looked up — gets two sentences stacked
 * over the Change List the second one's 「查看」 opens. One toast per event is the rule
 * `lib/openEditor.tsx` states for its own notice and the reason it has a `NOTICE_KEY`.
 *
 * The key is applied by {@link pullMessageApi}, not by the callers: the sentence and the
 * merged count are raised by different functions in different modules (`reportPull` and
 * `lib/updateReport.tsx`'s headline), and a rule that only holds when each caller
 * remembers it is one refactor away from not holding at all.
 *
 * It is applied to the *good-news* slot only. {@link PULL_PROBLEM_KEY} is the sibling,
 * because "what landed" and "what went wrong" are different events: a summary that
 * replaced a refusal would hide work still in the stash, and a refusal that replaced a
 * summary would hide the list the user was about to open.
 */
export const PULL_TOAST_KEY = 'pull-summary';

/**
 * The `key` of the pull problem toast — the :388 tally, a merge left waiting for its
 * commit, and, in Update Project, the stash-refusal headline.
 *
 * Same one-toast-per-event rule as {@link PULL_TOAST_KEY}, its own slot for its own event
 * class: two conflicted pulls should not leave the *first* run's count on screen while the
 * user is resolving the second, and neither of them may be erased by a run that merely
 * succeeded. A withheld merge belongs here rather than in the success slot because it is
 * unfinished work: a green toast is the shape this app uses for "nothing further needed",
 * and this sentence is the opposite instruction.
 */
export const PULL_PROBLEM_KEY = 'pull-problem';

/**
 * What an inbound run says about its files.
 *
 * Every arm carries a key plus params, because three callers need the sentence and only
 * one of them also needs to decide whether to stay quiet: the verdict is data, the
 * printing is a policy. `lib/updateReport.tsx` translates whatever comes back into its
 * headline, `lib/recoveryOps.ts` forwards the pair to `FailureDialog`, and
 * {@link reportPull} — the only one of the three that can answer "nothing" — returns
 * without showing anything for `plain`.
 *
 * - `plain` — nothing to report: either the run merged nothing, or the engine could not
 *   tell. It names `sync.pullDone` because that is the sentence a surface with no other
 *   news would use, not because this module prints it; both cases may share one key
 *   precisely because neither claims a number.
 * - `conflicts` — the index is unmerged, so this is a problem notice; `merged` says
 *   whether the sentence already carries the merged half.
 * - `merged` — files landed and nothing conflicted: the 2.10.1 case, sentence plus list.
 * - `pending` — the merge resolved everything and stopped before its commit, because the
 *   run was asked to review first (DESIGN.md 2.10.5 「提交前先检查」). It outranks `merged`
 *   because "done" and "done, and waiting for you" are different instructions; it does
 *   *not* outrank `conflicts`, whose sentence already names the work and the surface that
 *   owns it. `merged` says whether the sentence carries the count, and one `messageKey`
 *   covers both cases: i18next reads `sync.pullPending_one`/`_other` when `count` is in the
 *   params and the bare `sync.pullPending` when it is not, which is how an engine that could
 *   not measure says the sentence without inventing a 0.
 */
export type PullReport =
  | {
      kind: 'plain';
      messageKey: string;
      params: Record<string, string | number>;
    }
  | {
      kind: 'conflicts';
      messageKey: string;
      params: Record<string, string | number>;
      merged: boolean;
    }
  | {
      kind: 'merged';
      messageKey: string;
      params: Record<string, string | number>;
      auto: AutoMergeDto;
    }
  | {
      kind: 'pending';
      messageKey: string;
      params: Record<string, string | number>;
      /** `false` when the engine could not count: the numberless variant of the key. */
      merged: boolean;
    };

/**
 * The files behind a merged-files toast that the list does not show.
 *
 * `AutoMergeDto.paths` is capped engine-side (`domain::sync::MAX_AUTO_MERGED_PATHS`,
 * the D34 rule that a truncated list must still tell the truth) while `count` stays
 * exact, so the remainder is `count − paths.length` and the UI can state it without
 * guessing. `0` when the list is the whole answer. The `max` is not defensive padding:
 * an engine that truncated the *count* instead of the list would otherwise make the
 * dialog print a negative number of missing files, which is a wrongness the reader has
 * no way to notice.
 */
export function unlistedMergedPaths(auto: AutoMergeDto): number {
  return Math.max(0, auto.count - auto.paths.length);
}

/**
 * The verdict for a pull result, as a key plus params (see the module note for why not
 * translated text).
 *
 * Conflicts outrank everything else because an unmerged index is work the user has
 * to do, while merged files are work the machine already finished. A conflicted run with
 * a merged half takes `sync.pullAutoAndConflicts`, which carries both numbers (:388); a
 * conflicted run whose merge resolved *nothing* keeps `sync.pullConflicts`, because
 * prefixing it with 「自动合并 0」 is the lying zero the absent-`autoMerge` case exists
 * to prevent. `Reset` always lands there — it merges nothing, and the engine says so
 * rather than reporting the diff of the commit it discarded.
 *
 * `mergePending` outranks the merged tally for the same kind of reason: 「已自动合并 12」
 * is a complete-sounding sentence about an incomplete run, and the run is incomplete
 * because the user asked it to stop there. `count` is the param name only for
 * `sync.pullAutoMerged`, which is the one key here with `_one`/`_other` forms: i18next
 * reads the plural from `count`, so renaming it would silently pin the sentence to one
 * form. The two conflict keys take `conflicts` / `merged` instead, naming each number
 * after what it counts, and the pending pair takes `count` because it carries the same
 * pluralised merged half.
 */
export function pullReport(
  auto: AutoMergeDto | null | undefined,
  conflicts: number,
  mergePending: boolean,
): PullReport {
  const merged = auto && auto.count > 0 ? auto : null;
  if (conflicts > 0) {
    return merged
      ? {
          kind: 'conflicts',
          messageKey: 'sync.pullAutoAndConflicts',
          params: { merged: merged.count, conflicts },
          merged: true,
        }
      : { kind: 'conflicts', messageKey: 'sync.pullConflicts', params: { conflicts }, merged: false };
  }
  if (mergePending) {
    // One key, two stems: `count` in the params makes i18next pick `_one`/`_other`, its
    // absence picks the bare `sync.pullPending`. Omitting the number rather than printing 0
    // is the rule `AutoMergeDto::additions` follows for an unreadable count — an engine with
    // no commit→commit read (the gix lane) still knows a merge is pending, it just cannot say
    // how many files it landed.
    return merged
      ? {
          kind: 'pending',
          messageKey: 'sync.pullPending',
          params: { count: merged.count },
          merged: true,
        }
      : { kind: 'pending', messageKey: 'sync.pullPending', params: {}, merged: false };
  }
  if (!merged) return { kind: 'plain', messageKey: 'sync.pullDone', params: {} };
  return { kind: 'merged', messageKey: 'sync.pullAutoMerged', params: { count: merged.count }, auto: merged };
}

/**
 * Opens the list behind 「查看」.
 *
 * Reads the store at click time rather than capturing a callback, the way every other
 * notice-with-an-action in the app opens its target (`lib/authOps.ts`,
 * `lib/externalRoles.tsx`). The DTO travels inside the dialog request, so the list the
 * user finally opens is the one this toast described — even if they clicked a minute
 * later, after the repository switched or a second pull replaced the snapshot.
 */
export function openMergedFilesDialog(auto: AutoMergeDto): void {
  useUiStore.getState().openDialog({ kind: 'pullMerged', merged: auto });
}

/**
 * The action for :387's 「查看」, or `null` when there is nothing to open.
 *
 * Separate from {@link pullReport} because the toast renderer and any future surface
 * need the same "only offer a list when the merge actually resolved files" rule, and an
 * empty list dialog is worse than no button. `lib/recoveryOps.ts` does *not* use it:
 * `RecoveryResult`'s `notice` arm is text-only and its conflicted case hands the user to
 * the conflict surface, which lists the unmerged paths itself. The `pending` arm is
 * excluded by the same rule, not by oversight — the 「查看」 dialog is titled
 * 「已自动合并的文件」 and reads as a record of a finished merge, while a withheld run's files
 * are staged rows the Change List already owns and can unstage.
 */
export function pullViewAction(
  report: PullReport,
  t: (key: string, options?: Record<string, unknown>) => string,
): PullViewAction | null {
  if (report.kind !== 'merged') return null;
  return { label: t('sync.pullViewMerged'), onSelect: () => openMergedFilesDialog(report.auto) };
}

/**
 * The :387 sentence and its 「查看」 as one node.
 *
 * :387 pairs the two, and AntD opens one node per call — so two calls would be two
 * toasts, one of them a bare button. Exported because the element a test receives from
 * its stub is then the element the user is shown, rather than a string the test only
 * proves it wrote itself, and because `lib/updateReport.tsx` puts the same pair in the
 * headline of its corner notice (Update Project is the other half of "pull").
 *
 * The button is `type="link" size="small"`, the pairing `openEditor.tsx` and
 * `externalRoles.tsx` use for the action inside their notice.
 */
export function PullSummaryLine({ item }: { item: PullToastContentItem }): ReactElement {
  return (
    <>
      {item.sentence}
      {item.action ? (
        <Button type="link" size="small" onClick={item.action.onSelect}>
          {item.action.label}
        </Button>
      ) : null}
    </>
  );
}

/**
 * The part of AntD's toast API this lane uses.
 *
 * `open` rather than the type methods because the `key` and the `type` are what make
 * one-pull-summary-per-event work, and `open` is the only call that takes both.
 * Structurally satisfied by AntD's `MessageInstance`, so callers hand over
 * `App.useApp().message` whole.
 */
export interface PullToastConfig {
  key: string;
  type: 'success' | 'warning';
  content: ReactNode;
  duration?: number;
}

export interface PullMessageInstance {
  open(config: PullToastConfig): unknown;
}

/**
 * The `message` half of {@link PullReportDeps}: a verdict in, one keyed toast out.
 *
 * Both sentences leave through the same `key`, so a second pull replaces the first
 * summary instead of stacking two of them over the Change List the second one's 「查看」
 * opens — the rule `lib/openEditor.tsx` states for its own notice.
 *
 * The key is applied *here* rather than by the callers, because the two sentences are
 * raised by different functions in different modules (`reportPull` and
 * `lib/updateReport.tsx`'s headline) and a rule that only holds while each caller
 * remembers it is one refactor away from not holding at all. It is also applied to
 * nothing else: an unrelated toast (a push result, an undo offer) is a different event
 * and keeps its own slot, which is why 「已自动合并 12」 survives the 「已推送」 that
 * 「更新并推送」 prints after it.
 */
export interface PullReportMessage {
  success(content: ReactNode): void;
  warning(content: ReactNode): void;
  /** :387's sentence plus its list affordance, in the single toast that carries both. */
  withAction(sentence: ReactNode, action: PullViewAction | null): void;
}

export function pullMessageApi(instance: PullMessageInstance): PullReportMessage {
  return {
    success: (content) => instance.open({ key: PULL_TOAST_KEY, type: 'success', content }),
    warning: (content) => instance.open({ key: PULL_PROBLEM_KEY, type: 'warning', content }),
    withAction: (sentence, action) =>
      instance.open({
        key: PULL_TOAST_KEY,
        // The merged-files summary is good news, and in Update Project it *replaces*
        // the plain success headline (same key) — a warning tint arriving over a green
        // toast would read as a problem that just appeared.
        type: 'success',
        duration: PULL_NOTICE_SECONDS,
        content: <PullSummaryLine item={{ sentence, action }} />,
      }),
  };
}

/**
 * The pieces of the AntD app context a pull report needs, as plain structural types so
 * callers pass `App.useApp()` methods instead of an AntD instance (`useApp()` is
 * per-component, and this module's rules are asserted without a component tree).
 */
export interface PullReportDeps {
  t: (key: string, options?: Record<string, unknown>) => string;
  message: PullReportMessage;
}

/**
 * Shows the pull-specific half of a result: the conflicts sentence, the sentence for a
 * merge left waiting for its commit, and — for a clean merge that committed — 「已自动合并 N」
 * with 「查看」. A run with none of those stays silent by design; see the module note.
 *
 * The conflicted arm gets no list on purpose. The conflict surface (Change List, the
 * three-way editor) already lists the unmerged paths and owns the next step, so a
 * second list would be a third place to keep in sync with the index.
 *
 * `pending` takes `warning`, and the amber tint is not calling the run a failure — the
 * user asked for exactly this stop. It is the tint that says *you have the next move*,
 * which is the same claim the merge banner is already making beside it; a green success
 * toast reading 「合并结果已留在暂存区」 would put a done-mark on an undone run, the precise
 * misreport this lane exists to remove. It goes to {@link PULL_PROBLEM_KEY} for the same
 * reason: a withheld merge is unfinished work, and it must not be erased by an unrelated
 * success toast. No list affordance either — the staged files are ordinary Change List
 * rows the moment they are staged, so a second list would be a place to keep in sync.
 */
export function reportPull(
  auto: AutoMergeDto | null | undefined,
  conflicts: number,
  mergePending: boolean,
  deps: PullReportDeps,
): void {
  const report = pullReport(auto, conflicts, mergePending);
  switch (report.kind) {
    case 'conflicts':
    case 'pending':
      deps.message.warning(deps.t(report.messageKey, report.params));
      return;
    case 'merged':
      deps.message.withAction(deps.t(report.messageKey, report.params), pullViewAction(report, deps.t));
      return;
    case 'plain':
      return;
  }
}

