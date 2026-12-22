import { useCallback, useEffect, useState } from 'react';
import { App as AntApp, Modal, Spin } from 'antd';
import { EllipsisOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type { ChangeDto, ReflogEntryDto, ResetMode } from '../../api/types';
import { api } from '../../api/commands';
import { selectActiveRepo, useAppStore } from '../../store/appStore';
import { useDiffStore } from '../../store/diffStore';
import { copyTextSafe, formatDateTime, shortHash } from '../../lib/format';
import { HISTORY_PAGE_SIZE } from '../../lib/historyPage';
import { messageKeyOf, messageParamsOf, refreshRepoState } from '../../lib/repoOps';
import { RESET_MODE_LABEL, resetConfirmCopy } from '../../lib/resetOps';
import { useListNav } from '../../lib/useListNav';
import { offerUndo } from '../../lib/undo';
import { item, openMenuForAnchor, separator } from '../common/ContextMenu';
import { EmptyState, IconButton } from '../common/Ui';

/** Selector fallback with a stable identity: a fresh `[]` per render would re-render the grid. */
const EMPTY_CHANGES: ChangeDto[] = [];

export interface ReflogDialogProps {
  open: boolean;
  onClose: () => void;
}

/**
 * The column header is the list's first child, so it occupies physical row 0 and is
 * not a record. Everything the keyboard does is addressed by physical index — the
 * container's children are what `scrollIntoView` and the page arithmetic walk — so
 * the destination test is where that offset lives rather than at each call site.
 */
const HEADER_ROWS = 1;

/** Reflog viewer (DESIGN.md 2.9.8): entries, copy hash, reset to entry. */
export function ReflogDialog({ open, onClose }: ReflogDialogProps) {
  const { t, i18n } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  // The snapshot the confirm dialog names at-risk paths from — the same
  // `selectActiveRepo` list the other panes read, so the dialog costs no extra
  // command. The untracked filter itself lives in `resetOps` (measured R3).
  const changes = useAppStore((state) => selectActiveRepo(state)?.snapshot?.changes ?? EMPTY_CHANGES);
  const openCommitDiff = useDiffStore((state) => state.openCommitDiff);
  const [entries, setEntries] = useState<ReflogEntryDto[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Whether the engine's answer continued past the page (DESIGN.md 4.5). Kept beside
  // the rows rather than derived from them: `entries.length === HISTORY_PAGE_SIZE`
  // looks equivalent but reads "complete" for a repo whose reflog is exactly one page
  // deep, which is the silent-truncation failure this field exists to remove.
  const [hasMore, setHasMore] = useState(false);

  const load = useCallback(async () => {
    if (!repoId) return;
    setLoading(true);
    setError(null);
    try {
      const result = await api.dispatch({ type: 'reflog', repoId, limit: HISTORY_PAGE_SIZE });
      setEntries(result.entries);
      setHasMore(result.hasMore);
    } catch (failure) {
      setError(messageKeyOf(failure));
    } finally {
      setLoading(false);
    }
  }, [repoId]);

  useEffect(() => {
    if (!open) return;
    setEntries([]);
    setHasMore(false);
    void load();
  }, [open, load]);

  /**
   * Enter / double-click: open the entry's commit in the Diff viewer.
   *
   * This is the read-only verb, and the reason it is the Enter verb: reading the
   * entry is what someone opening the reflog is doing, while every mutating action
   * a reflog row can take is a reset, and a reset stays behind a confirmation
   * (2.12.1 「危险操作确认」). Mapping Enter onto a reset would make a keystroke that
   * looks like "open" rewrite the branch. The steps mirror
   * `CommitListPane.showCommitDiff` — fetch the detail, land on its first changed
   * file, say so when the commit touched nothing — so a reflog entry behaves like
   * the commit it points at everywhere else in the app.
   */
  const showEntryDiff = async (entry: ReflogEntryDto) => {
    if (!repoId) return;
    try {
      const detail = await api.repoLogDetail(repoId, entry.id);
      const first = detail.changedFiles[0];
      if (first) openCommitDiff(repoId, entry.id, first.path);
      else message.info(t('diff.noHunks'));
    } catch (failure) {
      const key = messageKeyOf(failure);
      message.error(t(key, { defaultValue: key }));
    }
  };

  const nav = useListNav({
    count: entries.length + HEADER_ROWS,
    isDestination: (index) => index >= HEADER_ROWS,
    onActivate: (index) => {
      const entry = entries[index - HEADER_ROWS];
      if (entry) void showEntryDiff(entry);
    },
  });

  const resetTo = (entry: ReflogEntryDto, mode: ResetMode) => {
    if (!repoId) return;
    modal.confirm({
      ...resetConfirmCopy(t, { surface: 'reflog', mode, hash: shortHash(entry.id), changes }),
      onOk: async () => {
        try {
          // Anchor for the undo offer's freshness gate: read before the reset.
          const startedAtMs = Date.now();
          // `ack: true` belongs here and nowhere else: OK on resetConfirmCopy's
          // danger dialog is the user's acknowledgement, and the engine re-checks
          // its own dirty rows regardless (reset.hard_drops_work).
          const snapshot = await api.dispatch({
            type: 'resetTo',
            repoId,
            id: entry.id,
            mode,
            ack: true,
          });
          useAppStore.getState().applySnapshot(snapshot);
          message.success(t('log.resetDone'));
          await refreshRepoState(repoId, { log: true });
          await offerUndo(repoId, ['reset'], startedAtMs);
          await load();
        } catch (failure) {
          const key = messageKeyOf(failure);
          // `{{context}}` is the hard-reset guard's row count; see
          // `repoOps.messageParamsOf` for why every error toast carries it.
          message.error(t(key, { defaultValue: key, ...messageParamsOf(failure) }));
        }
      },
    });
  };

  const entryMenu = (anchor: HTMLElement, entry: ReflogEntryDto) => {
    openMenuForAnchor(anchor, [
      item({
        id: 'copy-hash',
        label: t('reflog.copyHash'),
        onSelect: () => void copyTextSafe(entry.id),
      }),
      item({
        id: 'copy-action',
        label: t('reflog.copyAction'),
        onSelect: () => void copyTextSafe(`${entry.action} ${entry.summary}`.trim()),
      }),
      separator(),
      ...(['soft', 'mixed', 'hard', 'keep'] as ResetMode[]).map((mode) =>
        item({
          id: `reset-${mode}`,
          label: `${t('reflog.resetMenu')} → ${t(RESET_MODE_LABEL[mode])}`,
          danger: mode === 'hard',
          onSelect: () => resetTo(entry, mode),
        }),
      ),
    ]);
  };

  return (
    <Modal
      open={open}
      title={t('reflog.title')}
      onCancel={onClose}
      footer={null}
      width={820}
      destroyOnHidden
      className="ag-reflog-modal"
    >
      {loading ? (
        <div className="ag-dialog-loading">
          <Spin size="small" /> <span>{t('reflog.loading')}</span>
        </div>
      ) : error ? (
        <EmptyState title={t('reflog.failed')} hint={t(error, { defaultValue: error })} />
      ) : entries.length === 0 ? (
        <EmptyState title={t('reflog.empty')} />
      ) : (
        <>
          <div
            className="ag-reflog-list"
            role="grid"
            aria-label={t('reflog.title')}
            aria-readonly="true"
            {...nav.containerProps}
          >
            <div className="ag-reflog-head" role="row">
              <span className="ag-reflog-col-selector" role="columnheader">
                {t('reflog.selector')}
              </span>
              <span className="ag-reflog-col-action" role="columnheader">
                {t('reflog.action')}
              </span>
              <span className="ag-reflog-col-summary" role="columnheader">
                {t('reflog.summary')}
              </span>
              <span className="ag-reflog-col-time" role="columnheader">
                {t('reflog.time')}
              </span>
              <span className="ag-reflog-col-menu" role="columnheader" aria-label={t('reflog.actions')} />
            </div>
            {entries.map((entry, position) => {
              const index = position + HEADER_ROWS;
              return (
                <div
                  key={`${entry.selector}-${entry.id}-${entry.time}`}
                  role="row"
                  className={`ag-reflog-row${nav.isActive(index) ? ' is-active' : ''}`}
                  {...nav.rowProps(index)}
                  onDoubleClick={() => void showEntryDiff(entry)}
                >
                  <span className="ag-reflog-col-selector" role="gridcell" title={entry.selector}>
                    {entry.selector}
                  </span>
                  <span className="ag-reflog-col-action" role="gridcell" title={entry.action}>
                    {entry.action}
                  </span>
                  <span className="ag-reflog-col-summary" role="gridcell" title={entry.summary}>
                    {entry.summary}
                  </span>
                  <span className="ag-reflog-col-time" role="gridcell">
                    {formatDateTime(entry.time, i18n.language)}
                  </span>
                  <span className="ag-reflog-col-menu" role="gridcell">
                    <IconButton
                      title={t('reflog.actions')}
                      icon={<EllipsisOutlined />}
                      onClick={(event) => entryMenu(event.currentTarget, entry)}
                    />
                  </span>
                </div>
              );
            })}
          </div>
          {/* Outside the scrolling container: the sentence has to be readable without
              scrolling to the bottom of the page it is describing. */}
          {hasMore ? (
            <p className="ag-dialog-hint ag-history-more">
              {t('reflog.truncated', { count: HISTORY_PAGE_SIZE })}
            </p>
          ) : null}
        </>
      )}
    </Modal>
  );
}
