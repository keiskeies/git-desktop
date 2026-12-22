import { useCallback, useEffect, useState } from 'react';
import { Modal, Radio, Spin } from 'antd';
import { useTranslation } from 'react-i18next';
import type { CommitDto, ComparedFileDto, CompareLocalDto, CompareMode } from '../../api/types';
import { api } from '../../api/commands';
import { useAppStore } from '../../store/appStore';
import { useUiStore } from '../../store/uiStore';
import { useDiffStore } from '../../store/diffStore';
import { formatDateTime, shortHash } from '../../lib/format';
import { messageKeyOf } from '../../lib/repoOps';
import { useListNav } from '../../lib/useListNav';
import { Button } from 'antd';
import { EmptyState, StatusBadge } from '../common/Ui';
import { CHANGE_BADGE, badgeClass } from '../../lib/format';
import '../../styles/compare-local.css';

/**
 * Compare commit page size = 100. Not a payload decision (DESIGN.md D141): the
 * 1MB message cap is enforced by the frame codec, which splits an oversized
 * answer instead of shrinking it, so a larger page would arrive in more frames
 * rather than fewer rows. The only hard bound on this number is the engine
 * clamping the request into `1..=MAX_LOG_PAGE` (`core/src/app/mod.rs`, applied
 * by `RepoSession::compare`). What decides it is first paint: the modal is a
 * fixed viewport, its commit column renders every loaded row without a
 * virtualiser, and continuation is a Load-more button — the page requested on
 * open is the cost the dialog front-loads. It deliberately asks for less than
 * DESIGN.md 4.5's timeline page (logStore `LOG_ROW_BUDGET`): that number sizes
 * an infinite scroll, while this list is a bounded scan between two revisions
 * whose first screen dominates.
 */
const PAGE_SIZE = 100;

/**
 * The one place the engine's naming trio (`CompareLocalDto`) becomes a phrase.
 * Kept as a single ordered decision because the three arms are mutually
 * exclusive by construction — an unborn HEAD is neither attached nor detached
 * (`detached` comes from the HEAD identity, `unbornHead` from its absence,
 * core/src/app/session.rs) — so testing unborn first can never mislabel a
 * state the DTO reports, and no consumer may re-derive a wording from the
 * flags (DESIGN.md 4.12: one state, one sentence).
 *
 * Exported for the unit tests: the modal itself needs a DOM the harness does
 * not have, but this trio is a pure function, and the one decision it encodes
 * is exactly the part that must not rot silently (same posture as the pure
 * builders in lib/diffMenus).
 */
export function localSideCopy(data: CompareLocalDto): { key: string; options?: Record<string, unknown> } {
  if (data.unbornHead) return { key: 'compare.localSideUnborn' };
  if (data.detached) return { key: 'compare.localSideDetached' };
  return { key: 'compare.localSideBranch', options: { branch: data.branch ?? '' } };
}

/**
 * Branch/commit compare (DESIGN.md 2.14.2): commits plus changed files between
 * two revisions, three-dot by default (merge-base…right) with a two-dot toggle.
 * The file list reuses the commit-diff viewer for per-file inspection.
 *
 * The `compareLocal` arm (DESIGN.md 2.14.2) shares the modal, the file-list markup
 * and every loading/empty/error posture, but nothing else: one fixed read
 * (commit → working tree), no dot-mode (there is exactly one comparison), no
 * commit column (one commit is named in the title itself), and per-file diffs
 * aimed at the resolved commit through a re-aimed worktree tab.
 */
export function CompareDialog() {
  const { t, i18n } = useTranslation();
  const dialog = useUiStore((state) => state.dialog);
  const close = useUiStore((state) => state.closeDialog);
  const repoId = useAppStore((state) => state.activeRepoId);
  const openCommitDiff = useDiffStore((state) => state.openCommitDiff);
  const openWorktreeDiff = useDiffStore((state) => state.openWorktreeDiff);
  const open = dialog?.kind === 'compare';
  const left = dialog?.kind === 'compare' ? dialog.left : '';
  const right = dialog?.kind === 'compare' ? dialog.right : '';
  const leftLabel = dialog?.kind === 'compare' ? dialog.leftLabel ?? left : '';
  const rightLabel = dialog?.kind === 'compare' ? dialog.rightLabel ?? right : '';
  // The checkout arm reads its own slot on the same `dialog` union member; a
  // dialog is single-slot, so the two arms are mutually exclusive by store shape
  // and never render at once.
  const localOpen = dialog?.kind === 'compareLocal';
  const localRev = dialog?.kind === 'compareLocal' ? dialog.rev : '';

  // The dot-mode the request asked to open in, three-dot when it named none
  // (`DialogRequest.compare.mode`). The incoming summary's 「查看」 passes two-dot
  // because the strip's count is that range; every other entry point leaves it out
  // and keeps 2.14.2's default. Resolved here rather than at the call sites so a
  // caller cannot pair a mode with a title that says otherwise.
  const initialMode: CompareMode = dialog?.kind === 'compare' ? dialog.mode ?? 'threeDots' : 'threeDots';
  const [mode, setMode] = useState<CompareMode>(initialMode);
  const [commits, setCommits] = useState<CommitDto[]>([]);
  const [files, setFiles] = useState<ComparedFileDto[]>([]);
  const [base, setBase] = useState<string | null>(null);
  const [cursor, setCursor] = useState<number | null>(null);
  const [hasMore, setHasMore] = useState(false);
  const [loading, setLoading] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Own state for the checkout read: the revision read pages, toggles modes and
  // derives a base, this one resolves a single DTO — sharing the slots would
  // mean clearing fields the other arm never filled on every arm switch.
  const [localData, setLocalData] = useState<CompareLocalDto | null>(null);
  const [localLoading, setLocalLoading] = useState(false);
  const [localError, setLocalError] = useState<string | null>(null);

  const load = useCallback(
    async (nextMode: CompareMode, nextCursor: number | null, append: boolean) => {
      if (!repoId || !left || !right) return;
      if (append) setLoadingMore(true);
      else {
        setLoading(true);
        setError(null);
        setCommits([]);
        setFiles([]);
        setBase(null);
      }
      try {
        const page = await api.dispatch({
          type: 'compare',
          repoId,
          left,
          right,
          mode: nextMode,
          limit: PAGE_SIZE,
          cursor: nextCursor ?? undefined,
        });
        setBase(page.base);
        setFiles(page.files);
        setCommits((current) => (append ? [...current, ...page.commits] : page.commits));
        setCursor(page.next ?? null);
        setHasMore(page.hasMore && Boolean(page.next));
      } catch (failure) {
        setError(messageKeyOf(failure));
      } finally {
        setLoading(false);
        setLoadingMore(false);
      }
    },
    [repoId, left, right],
  );

  // Runs on every open rather than relying on the `useState` initializer: the
  // component itself outlives the modal (`destroyOnHidden` destroys the modal's
  // content, not this hook), so the mode a previous open toggled to would otherwise
  // leak into the next request — including the incoming strip's two-dot request
  // arriving after someone left the toggle on two-dot, and vice versa. The state
  // and the first read are set from one value so the two can never disagree about
  // which range is on screen.
  useEffect(() => {
    if (!open) return;
    setMode(initialMode);
    void load(initialMode, null, false);
  }, [open, initialMode, load]);

  /**
   * One read per open: the engine resolves the rev, names the local side and
   * returns the full file list in one DTO — there is no page, mode or base to
   * re-request, so the only inputs are the repo and the clicked rev.
   */
  const loadLocal = useCallback(
    async (rev: string) => {
      if (!repoId || !rev) return;
      setLocalLoading(true);
      setLocalError(null);
      setLocalData(null);
      try {
        setLocalData(await api.dispatch({ type: 'compareLocal', repoId, rev }));
      } catch (failure) {
        setLocalError(messageKeyOf(failure));
      } finally {
        setLocalLoading(false);
      }
    },
    [repoId],
  );

  // Fires on every open, not only on rev changes: the dialog is single-slot, so
  // re-opening the same commit after a close is a fresh question about state
  // that may have moved (the whole point of comparing against a checkout).
  useEffect(() => {
    if (!localOpen) return;
    void loadLocal(localRev);
  }, [localOpen, localRev, loadLocal]);

  const switchMode = (next: CompareMode) => {
    if (next === mode) return;
    setMode(next);
    void load(next, null, false);
  };

  const openCommit = (commit: CommitDto) => {
    if (!repoId) return;
    void api
      .repoLogDetail(repoId, commit.id)
      .then((detail) => {
        const first = detail.changedFiles[0];
        if (first) openCommitDiff(repoId, commit.id, first.path);
      })
      .catch(() => undefined);
  };

  // One list, two sources: each arm renders the rows its own read produced. The
  // checkout arm's rows only exist once the DTO arrived, so no separate empty
  // guard is needed on its side.
  const shownFiles = localOpen ? localData?.files ?? [] : files;

  const openFile = (file: ComparedFileDto) => {
    if (!repoId) return;
    if (localOpen && localData) {
      // A worktree tab aimed at the dialog's commit — not HEAD, and not
      // `openCommitDiff`: the commit viewer shows commit↔parent, while every
      // row of this dialog promises commit↔working tree. The explicit baseline
      // also re-aims a tab this path already has open: the comparison the
      // dialog states in its title beats whatever baseline the tab happened to
      // sit at (see `openWorktreeDiff`). No label: the spec is the engine's
      // resolved commit id, which DiffArea prints beside the hash it reports —
      // honest verbatim, while a prose label belongs to a ref the user named,
      // which this is not (DESIGN.md 4.12).
      openWorktreeDiff(repoId, file.path, {
        baseline: { type: 'revspec', spec: localData.commit },
      });
      return;
    }
    if (!commits.length) return;
    openCommitDiff(repoId, commits[0].id, file.path);
  };

  // DESIGN.md 2.9.3 「Tab 在面板间移动焦点」: the two candidate lists are separate
  // panels, so each gets its own tab stop rather than sharing one traversal.
  // Enter is each row's existing click verb — opening a diff is read-only, so the
  // app rule 「Enter 只绑定只读动词」 holds without inventing anything new.
  const fileNav = useListNav({
    count: shownFiles.length,
    onActivate: (index) => {
      const file = shownFiles[index];
      if (file) openFile(file);
    },
    // The revision read anchors its diff on the compare's first commit, so with
    // none loaded the verb is unavailable and Enter must bubble rather than be
    // swallowed. The checkout read anchors on the resolved commit inside its
    // DTO, which every rendered row already proves — no commit dependency.
    canActivate: () => (localOpen ? true : commits.length > 0),
  });
  // The Load-more button lives inside the scrolling grid, so it is a physical row
  // the keys skip: a grid's direct children must be rows, and the footer is not a
  // record the arrows should stop on. Tab still reaches it as a real control.
  const commitNav = useListNav({
    count: commits.length + (hasMore ? 1 : 0),
    isDestination: (index) => index < commits.length,
    onActivate: (index) => {
      const commit = commits[index];
      if (commit) openCommit(commit);
    },
  });

  // One busy/failure gate for both arms; each arm names its own read. The
  // checkout sentence differs because the pair is fixed — the branch read
  // literally asks "which two revisions", and the loading line should not
  // promise a question the dialog never asked.
  const busy = localOpen ? localLoading : loading;
  const failure = localOpen ? localError : error;

  // The title arrives with the answer: before the DTO there is no resolved
  // commit id and no engine verdict on the local side, and printing the
  // requested abbreviation as if it were the commit would repeat the
  // claim-before-content bug `baselineHeading` documents. A failed read keeps
  // `compare.failed` — the same sentence the error EmptyState repeats as its
  // title, so header and body never disagree about what went wrong.
  let localTitle: string;
  if (localError) localTitle = t('compare.failed');
  else if (localData) {
    const side = localSideCopy(localData);
    localTitle = t('compare.titleLocal', {
      // The subject can be empty when its metadata cannot be read; the DOM
      // collapses the gap and the hash still names the commit.
      commit: localData.commitSubject,
      hash: shortHash(localData.commit),
      local: t(side.key, side.options),
    });
  } else localTitle = t('compare.loadingLocal');

  const filesColumn = (
    <div className="ag-compare-column">
      <div className="ag-compare-heading">{t('compare.files')}</div>
      {shownFiles.length === 0 ? (
        // Two empties, two truths: `emptyFiles` speaks of a pair of revisions
        // with nothing between them; here the checkout matching the commit
        // exactly is the finding itself, not an empty query result.
        <EmptyState compact title={localOpen ? t('compare.emptyFilesLocal') : t('compare.emptyFiles')} />
      ) : (
        // `grid` rather than the old `list`: `list`/`listitem` support neither
        // `aria-activedescendant` nor `aria-selected`, so the keyboard highlight
        // would stay a visual-only promise. The column heading lives outside this
        // container, so there is no header row to skip.
        <div
          className="ag-compare-list"
          role="grid"
          aria-label={t('compare.files')}
          aria-readonly="true"
          {...fileNav.containerProps}
        >
          {shownFiles.map((file, index) => (
            <div
              key={file.path}
              role="row"
              className={`ag-compare-file${fileNav.isActive(index) ? ' is-active' : ''}`}
              {...fileNav.rowProps(index)}
              title={t('compare.openDiff')}
              onClick={() => openFile(file)}
            >
              <span role="gridcell">
                <StatusBadge
                  badge={CHANGE_BADGE[file.kind]}
                  className={badgeClass(file.kind)}
                  title={t(`status.${file.kind === 'type_changed' ? 'typeChanged' : file.kind}`)}
                />
              </span>
              <span role="gridcell" className="ag-compare-path">
                {file.path}
              </span>
            </div>
          ))}
        </div>
      )}
    </div>
  );

  return (
    <Modal
      open={open || localOpen}
      title={localOpen ? localTitle : t('compare.title', { left: leftLabel, right: rightLabel })}
      onCancel={close}
      footer={null}
      width={880}
      destroyOnHidden
      className="ag-compare-modal"
    >
      {/* The checkout read has one comparison, so it has no mode to toggle and no
          merge base to name: an empty toolbar strip would be chrome with nothing
          in it. */}
      {!localOpen ? (
        <div className="ag-compare-toolbar">
          <Radio.Group value={mode} onChange={(event) => switchMode(event.target.value as CompareMode)}>
            <Radio.Button value="threeDots">{t('compare.threeDots')}</Radio.Button>
            <Radio.Button value="twoDots">{t('compare.twoDots')}</Radio.Button>
          </Radio.Group>
          {base ? (
            <span className="ag-compare-base" title={base}>
              {t('compare.baseLabel')}: <code>{shortHash(base)}</code>
            </span>
          ) : null}
        </div>
      ) : null}

      {busy ? (
        <div className="ag-dialog-loading">
          <Spin size="small" /> <span>{t(localOpen ? 'compare.loadingLocal' : 'compare.loading')}</span>
        </div>
      ) : failure ? (
        <EmptyState title={t('compare.failed')} hint={t(failure, { defaultValue: failure })} />
      ) : (
        // The single-column class only lands on the checkout arm: it overrides
        // the shared two-track grid (see styles/compare-local.css) and must not
        // stretch the branch compare's commit column.
        <div className={localOpen ? 'ag-compare-body ag-compare-body-single' : 'ag-compare-body'}>
          {filesColumn}
          {localOpen ? null : (
            <div className="ag-compare-column">
              <div className="ag-compare-heading">{t('compare.commits')}</div>
              {commits.length === 0 ? (
                <EmptyState compact title={t('compare.emptyCommits')} />
              ) : (
                // Grid for the same reason as the files list: the highlight has to be
                // announced, not just drawn. See `fileNav` for the footer-row reasoning.
                <div
                  className="ag-compare-list"
                  role="grid"
                  aria-label={t('compare.commits')}
                  // Pagination loads the history in pages: while another page may
                  // follow, the true total is unknown, which is `-1` per spec.
                  aria-rowcount={hasMore ? -1 : commits.length}
                  aria-readonly="true"
                  {...commitNav.containerProps}
                >
                  {commits.map((commit, index) => (
                    <div
                      key={commit.id}
                      role="row"
                      aria-rowindex={index + 1}
                      className={`ag-compare-commit${commitNav.isActive(index) ? ' is-active' : ''}`}
                      {...commitNav.rowProps(index)}
                      title={`${commit.summary} · ${commit.authorName}`}
                      onClick={() => openCommit(commit)}
                    >
                      <span role="gridcell" className="ag-filehistory-hash">
                        {shortHash(commit.id)}
                      </span>
                      <span role="gridcell" className="ag-filehistory-summary">
                        {commit.summary}
                      </span>
                      <span role="gridcell" className="ag-filehistory-author">
                        {commit.authorName}
                      </span>
                      <span role="gridcell" className="ag-filehistory-date">
                        {formatDateTime(commit.time, i18n.language)}
                      </span>
                    </div>
                  ))}
                  {hasMore ? (
                    // Wrapped as a row because grid children must be rows; the keys skip
                    // it (it is not a record), Tab still reaches the button itself.
                    <div role="row" className="ag-compare-more">
                      <span role="gridcell">
                        <Button
                          size="small"
                          loading={loadingMore}
                          onClick={() => void load(mode, cursor, true)}
                        >
                          {t('compare.loadMore')}
                        </Button>
                      </span>
                    </div>
                  ) : null}
                </div>
              )}
            </div>
          )}
        </div>
      )}
    </Modal>
  );
}