import { useTranslation } from 'react-i18next';
import type { IncomingRangeDto } from '../../api/types';
import { useAppStore } from '../../store/appStore';
import { incomingIsCurrent, useLogStore } from '../../store/logStore';
import { useUiStore } from '../../store/uiStore';

/**
 * The namespace prefix git writes before a remote-tracking ref. Spelled once here
 * because this is the same prefix the engine strips for its own branch-tree rows
 * (`core/src/app/branchtree.rs`), and a strip that printed
 * 「已从 refs/remotes/origin/main 并入」 would be quoting git's storage layout at a user
 * who has only ever typed `origin/main`.
 */
const REMOTE_REF_PREFIX = 'refs/remotes/';

/**
 * The sentence's source, or `null` when the ref cannot name one.
 *
 * `sourceRef` is the ref the sync lane actually integrated — the same string whose
 * commit became `tip` — so this is the update's real origin rather than the branch's
 * configured upstream, which can disagree with it (`git pull origin topic` on a
 * branch tracking `origin/main` moves the branch to `origin/topic`'s commit;
 * measured in `.tmp/inctip-1212/named.log`).
 *
 * A ref outside that namespace is shown verbatim instead of being shortened: the UI
 * does not know what it is, and renaming it would be a guess about the user's
 * repository.
 */
export function incomingSourceLabel(sourceRef: string | null): string | null {
  if (!sourceRef) return null;
  const label = sourceRef.startsWith(REMOTE_REF_PREFIX) ? sourceRef.slice(REMOTE_REF_PREFIX.length) : sourceRef;
  return label === '' ? null : label;
}

/**
 * Whether 「查看」 has a question to answer. The compare dialog needs both revisions,
 * so a half-range would open a dialog that can only fail — the button stays hidden
 * rather than trading a silent absence for an error banner. The count is part of the
 * condition because the engine never sends a zero-count range: the summary is
 * withheld upstream when nothing arrived, so a zero here would mean the wire lied.
 */
export function incomingViewable(range: IncomingRangeDto): boolean {
  return range.base !== '' && range.tip !== '' && range.count > 0;
}

/**
 * The 「更新后在 Log 顶部显示 incoming 摘要」 strip (DESIGN.md 2.10.1).
 *
 * Mounted in the log pane's notice stack, above the rows it qualifies — the same
 * placement rule the path-filter, pinned-log and shallow notices follow, so the
 * sentence stays attached to the list while the rows scroll.
 *
 * One sentence and 「查看」. The count is the engine's two-dot inbound count, and
 * 「查看」 opens the compare dialog in *two-dot* mode over the same two endpoints, so
 * the number and the list it opens are one answer; three-dot would run
 * `merge-base(left, right)` and can list fewer commits than the strip counted. That
 * is why `mode` is passed here and by no other caller.
 *
 * The sentence names the source ref and the count, and deliberately *not* the tip
 * hash. Under the rebase strategy the integrated commits are replayed, so the tip the
 * range names is reachable from `refs/remotes/...` but is not one of the rows now at
 * the top of this list — printing it would invite the user to look for a row that
 * isn't there. 「查看」 still pages exactly those commits, which is where the hash
 * belongs: beside the list that contains them.
 *
 * Renders nothing when there is no summary. The store keeps none for any of the
 * absences the engine reports — no named ref, unresolvable ref, unborn HEAD, zero
 * commits arrived — so the strip never renders 「已并入 0 个提交」: "nothing came in" and "I
 * cannot tell" are identical in a zero, and the honest rendering of both is silence
 * (D34).
 *
 * Not dismissable, unlike the toast that reports the same run. The toast is the
 * acknowledgement channel (2.12.7) and leaves once read; this strip is the record of
 * what the run did, and it clears when the repository changes or the Log resets. A
 * close button would only let the user hide the evidence that commits arrived, which
 * is the one thing this line exists to say.
 */
export function IncomingSummaryStrip() {
  const { t } = useTranslation();
  const incoming = useLogStore((state) => state.incoming);
  const activeRepoId = useAppStore((state) => state.activeRepoId);
  const openDialog = useUiStore((state) => state.openDialog);

  if (!incomingIsCurrent(incoming, activeRepoId)) return null;
  const range = incoming.range;
  const source = incomingSourceLabel(range.sourceRef);

  return (
    <div className="ag-log-incoming-summary" role="status">
      {/* Two stems rather than one sentence with a filler for the missing name, because
          the absence is a fact about the run and not a hole to pad: 「已并入 3 个提交」
          is a complete answer, while 「来自 未知来源」 would invent a source the engine
          could not name (DESIGN.md 4.12). The plural is per stem, which is why the
          catalog carries four forms instead of two. */}
      <span>
        {source
          ? t('log.incomingCountFrom', { count: range.count, source })
          : t('log.incomingCount', { count: range.count })}
      </span>
      {incomingViewable(range) ? (
        // `left` is the base, so two-dot mode means "reachable from the tip and not
        // from the base" — literally the count in the sentence. The labels are the two
        // things the user can check: where the list was before the run, and the ref it
        // came from. The compare title interpolates both, so the arm with no name needs
        // a label; it names the user's own action («the update») rather than a ref.
        <button
          type="button"
          className="ag-log-scan-continue"
          onClick={() =>
            openDialog({
              kind: 'compare',
              left: range.base,
              right: range.tip,
              leftLabel: t('log.incomingBeforeRun'),
              rightLabel: source ?? t('log.incomingSourceUnknown'),
              mode: 'twoDots',
            })
          }
        >
          {t('log.incomingView')}
        </button>
      ) : null}
    </div>
  );
}
