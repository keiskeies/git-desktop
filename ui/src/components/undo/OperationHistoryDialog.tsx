import { useCallback, useEffect, useState } from 'react';
import { App as AntApp, Button, Modal, Spin } from 'antd';
import { useTranslation } from 'react-i18next';
import type { UndoEligibility, UndoRecordDto, UndoStateDto } from '../../api/types';
import { api } from '../../api/commands';
import { useAppStore } from '../../store/appStore';
import { formatDateTime, shortHash } from '../../lib/format';
import { HISTORY_PAGE_SIZE } from '../../lib/historyPage';
import { messageKeyOf, refreshRepoState } from '../../lib/repoOps';
import { useListNav } from '../../lib/useListNav';
import { EmptyState } from '../common/Ui';

const ELIGIBILITY_KEY: Record<UndoEligibility, string> = {
  allowed: 'undo.eligibilityAllowed',
  stale_refs: 'undo.stale',
  no_change: 'undo.noChange',
  not_undoable: 'undo.unavailable',
};

export interface OperationHistoryDialogProps {
  open: boolean;
  onClose: () => void;
}

/**
 * Operation history (DESIGN.md 2.9.4). `undoLast` consumes the newest record,
 * so only that one is actionable; older rows stay visible with the reason.
 */
export function OperationHistoryDialog({ open, onClose }: OperationHistoryDialogProps) {
  const { t, i18n } = useTranslation();
  const { message } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const [records, setRecords] = useState<UndoRecordDto[]>([]);
  const [state, setState] = useState<UndoStateDto | null>(null);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Whether the engine's answer continued past the page (DESIGN.md 4.5). Kept beside
  // the rows rather than derived from them: `records.length === HISTORY_PAGE_SIZE`
  // looks equivalent but reads "complete" for a session whose log is exactly one page
  // deep, which is the silent-truncation failure this field exists to remove.
  const [hasMore, setHasMore] = useState(false);

  const load = useCallback(async () => {
    if (!repoId) return;
    setLoading(true);
    setError(null);
    try {
      const [history, undoState] = await Promise.all([
        api.dispatch({ type: 'undoHistory', repoId, limit: HISTORY_PAGE_SIZE }),
        api.dispatch({ type: 'undoState', repoId }),
      ]);
      setRecords(history.records);
      setHasMore(history.hasMore);
      setState(undoState);
    } catch (failure) {
      setError(messageKeyOf(failure));
    } finally {
      setLoading(false);
    }
  }, [repoId]);

  useEffect(() => {
    if (!open) return;
    setRecords([]);
    setHasMore(false);
    setState(null);
    void load();
  }, [open, load]);

  const latest = records[0] ?? null;
  const latestAllowed = state?.eligibility === 'allowed' && latest !== null && state.record?.id === latest.id;
  const reason = state ? ELIGIBILITY_KEY[state.eligibility] : 'undo.unavailable';

  const undoLatest = async () => {
    if (!repoId || !latestAllowed) return;
    setBusy(true);
    try {
      const snapshot = await api.dispatch({ type: 'undoLast', repoId });
      useAppStore.getState().applySnapshot(snapshot);
      message.success(t('undo.done'));
      await refreshRepoState(repoId, { log: true });
      await load();
    } catch (failure) {
      const key = messageKeyOf(failure);
      message.error(t(key, { defaultValue: key }));
    } finally {
      setBusy(false);
    }
  };

  // Enter is the row's Undo button, so it inherits the button's predicate rather
  // than getting its own: `undoLast` consumes the newest record, so only row 0 has a
  // verb at all, and on every other row Enter must bubble so the key still closes the
  // dialog. Older rows stay steppable because reading them is the reason the history
  // is open.
  const nav = useListNav({
    count: records.length,
    onActivate: () => void undoLatest(),
    canActivate: (index) => index === 0 && latestAllowed && !busy,
  });

  return (
    <Modal
      open={open}
      title={t('undo.historyTitle')}
      onCancel={onClose}
      footer={null}
      width={760}
      destroyOnHidden
      className="ag-ophistory-modal"
    >
      {loading ? (
        <div className="ag-dialog-loading">
          <Spin size="small" /> <span>{t('undo.loading')}</span>
        </div>
      ) : error ? (
        <EmptyState title={t('undo.historyFailed')} hint={t(error, { defaultValue: error })} />
      ) : records.length === 0 ? (
        <EmptyState title={t('undo.historyEmpty')} />
      ) : (
        <>
          <div className="ag-dialog-hint">
            {latestAllowed ? t('undo.latestHint') : t(reason, { defaultValue: reason })}
          </div>
          <div
            className="ag-ophistory-list"
            role="grid"
            aria-label={t('undo.historyTitle')}
            aria-readonly="true"
            {...nav.containerProps}
          >
            {records.map((record, index) => {
              const kind = t(`undo.${record.kind}`, { defaultValue: record.kind });
              const isLatest = index === 0;
              const enabled = isLatest && latestAllowed;
              return (
                <div
                  key={record.id}
                  role="row"
                  className={`ag-ophistory-row${nav.isActive(index) ? ' is-active' : ''}`}
                  {...nav.rowProps(index)}
                >
                  <span className="ag-ophistory-kind" role="gridcell">
                    {kind}
                  </span>
                  <span className="ag-ophistory-summary" role="gridcell" title={record.summary ?? record.kind}>
                    {record.summary ?? record.kind}
                  </span>
                  <span className="ag-ophistory-hash" role="gridcell" title={record.after.head ?? ''}>
                    {record.after.head ? shortHash(record.after.head) : '—'}
                  </span>
                  <span className="ag-ophistory-time" role="gridcell">
                    {formatDateTime(record.timestampMs / 1000, i18n.language)}
                  </span>
                  <span className="ag-ophistory-action" role="gridcell">
                    <Button
                      size="small"
                      disabled={!enabled}
                      loading={busy && enabled}
                      title={!enabled ? t('undo.latestOnly') : undefined}
                      onClick={() => void undoLatest()}
                    >
                      {t('undo.button')}
                    </Button>
                  </span>
                </div>
              );
            })}
          </div>
          {/* Outside the scrolling container, and below it: see `.ag-history-more`
              in app.css for why the tail sits under these three lists. */}
          {hasMore ? (
            <p className="ag-dialog-hint ag-history-more">
              {t('undo.truncated', { count: HISTORY_PAGE_SIZE })}
            </p>
          ) : null}
        </>
      )}
    </Modal>
  );
}
