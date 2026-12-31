/**
 * The Push dialog's per-commit file preview (DESIGN.md D245 ⑤).
 *
 * Picking a commit in the preview unfolds this list below the preview rows. The
 * list is an index, not a second diff viewer: choosing a file opens the normal
 * commit diff in the main panel (`openCommitDiff`), so colouring, folding and
 * history stay in one place. It is a `grid` with the shared `useListNav`
 * contract: one tab stop on the container, arrow keys move the highlight and
 * Enter opens the highlighted file.
 *
 * The header sits outside the grid: `role="grid"` promises its children are
 * rows, and loading/empty/error are statuses with no row to be. The grid only
 * exists when there are rows to render, so the row index is the array index
 * with no header offset to account for. The same reason puts `data-enter-skip`
 * on the grid: Enter that the list does not consume must not reach the dialog's
 * submit-on-Enter handler.
 */
import { useEffect, useState } from 'react';
import { Button, Spin } from 'antd';
import { useTranslation } from 'react-i18next';

import { api } from '../../api/commands';
import { CHANGE_BADGE, badgeClass } from '../../lib/format';
import { messageKeyOf } from '../../lib/repoOps';
import { useListNav } from '../../lib/useListNav';
import { buildPushCommitFileRows, type PushCommitFileRow } from '../../lib/pushCommitPreview';
import { useDiffStore } from '../../store/diffStore';
import { StatusBadge } from '../common/Ui';

export interface PushCommitFilesProps {
  repoId: string | null;
  commitId: string | null;
}

/** One read's answer, labelled with the request it belongs to. */
interface PushCommitFilesState {
  requestKey: string;
  rows: PushCommitFileRow[];
  loading: boolean;
  errorKey: string | null;
}

export function PushCommitFiles({ repoId, commitId }: PushCommitFilesProps) {
  const { t } = useTranslation();
  const [attempt, setAttempt] = useState(0);
  const [state, setState] = useState<PushCommitFilesState | null>(null);

  // The attempt is part of the identity so a retry shows its loading state at
  // once, while the answer to the failed attempt stays on screen until then.
  const requestKey =
    repoId && commitId ? JSON.stringify([repoId, commitId, attempt]) : null;

  useEffect(() => {
    if (!repoId || !commitId || requestKey === null) {
      setState(null);
      return;
    }
    let cancelled = false;
    setState({ requestKey, rows: [], loading: true, errorKey: null });
    api.repoLogDetail(repoId, commitId).then(
      (detail) => {
        if (cancelled) return;
        setState({
          requestKey,
          rows: buildPushCommitFileRows(detail.changedFiles),
          loading: false,
          errorKey: null,
        });
      },
      (failure: unknown) => {
        if (cancelled) return;
        setState({ requestKey, rows: [], loading: false, errorKey: messageKeyOf(failure) });
      },
    );
    // Changing commit drops the old answer immediately (its key no longer
    // matches) and this flag keeps the old read from overwriting the new one.
    return () => {
      cancelled = true;
    };
  }, [repoId, commitId, requestKey]);

  // An answer is visible only while it belongs to the request this render is
  // asking for; anything else is still loading. Without that check the previous
  // commit's files would stay on screen for a frame under the new commit.
  const current = state !== null && state.requestKey === requestKey ? state : null;
  const loading = requestKey !== null && (current === null || current.loading);
  const rows = current?.rows ?? [];
  const errorKey = current?.errorKey ?? null;

  const nav = useListNav({
    count: rows.length,
    disabled: loading || errorKey !== null || !repoId || !commitId,
    onActivate: (index) => {
      const row = rows[index];
      if (!row || !repoId || !commitId) return;
      useDiffStore.getState().openCommitDiff(repoId, commitId, row.path);
    },
  });

  const openRow = (row: PushCommitFileRow) => {
    if (!repoId || !commitId) return;
    // The normal main-panel diff, not a renderer of its own inside the dialog.
    useDiffStore.getState().openCommitDiff(repoId, commitId, row.path);
  };

  // No commit picked, no panel: not a header with an empty answer below it.
  if (!commitId) return null;

  return (
    <>
      <div className="ag-push-files-header">{t('sync.pushCommitFiles')}</div>
      {loading ? (
        <div role="status" aria-live="polite">
          <Spin size="small" /> <span>{t('sync.pushCommitFilesLoading')}</span>
        </div>
      ) : errorKey !== null ? (
        <div className="ag-push-files-error" role="alert">
          <span>{t('sync.pushCommitFilesFailed')}</span>
          <span>{t(errorKey, { defaultValue: errorKey })}</span>
          <Button
            className="ag-push-files-retry"
            size="small"
            onClick={() => setAttempt((n) => n + 1)}
          >
            {t('sync.pushCommitFilesRetry')}
          </Button>
        </div>
      ) : rows.length === 0 ? (
        <div className="ag-push-files-empty">{t('sync.pushCommitFilesEmpty')}</div>
      ) : (
        <div
          {...nav.containerProps}
          role="grid"
          data-enter-skip
          className="ag-push-files"
          aria-label={t('sync.pushCommitFiles')}
        >
          {rows.map((row, index) => (
            <div
              key={row.key}
              {...nav.rowProps(index)}
              role="row"
              className={`ag-push-file-row${nav.isActive(index) ? ' is-active' : ''}`}
              // There is no host-owned pick inside this list: opening a file
              // is an action, not a selection. The hook's highlight is thus the
              // only selection this grid expresses, and it is named explicitly
              // after the spread so the row's aria-selected is never left out.
              aria-selected={nav.isActive(index)}
              title={row.label}
              onClick={() => openRow(row)}
            >
              <span role="gridcell">
                <StatusBadge badge={CHANGE_BADGE[row.kind]} className={badgeClass(row.kind)} />
                <span className="ag-push-file-path">{row.label}</span>
              </span>
            </div>
          ))}
        </div>
      )}
    </>
  );
}
