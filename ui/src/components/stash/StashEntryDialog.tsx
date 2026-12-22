import { useEffect, useState } from 'react';
import { Button, Modal, Spin } from 'antd';
import { useTranslation } from 'react-i18next';
import { api } from '../../api/commands';
import type { StashDto, StashFileDto } from '../../api/types';
import { useAppStore } from '../../store/appStore';
import { useDiffStore } from '../../store/diffStore';
import { CHANGE_BADGE, badgeClass } from '../../lib/format';
import { messageKeyOf } from '../../lib/repoOps';
import { useListNav } from '../../lib/useListNav';
import { EmptyState, StatusBadge } from '../common/Ui';

export interface StashEntryDialogProps {
  open: boolean;
  /** The row the user opened, carried whole so the title stays truthful if the list refreshes underneath. */
  entry: StashDto | null;
  onClose: () => void;
}

/**
 * One stash entry's file list (DESIGN.md 2.14.1 列表「双击看 diff」).
 *
 * The files come from `stashShow` rather than from opening a diff directly: an
 * entry routinely holds thirty paths, and the user has to say which one they
 * meant before a tab is worth spawning. Each row also carries the `untracked`
 * flag, which decides *which read* the diff is — a path from the entry's third
 * parent has no earlier version, so drawing it as a two-sided comparison would
 * invent a baseline that never existed.
 *
 * Double-click is the spec's gesture, and a selected row additionally gets the
 * footer button: a modal whose only action is an undocumented gesture fails the
 * first user who does not know the gesture exists.
 */
export function StashEntryDialog({ open, entry, onClose }: StashEntryDialogProps) {
  const { t } = useTranslation();
  const repoId = useAppStore((state) => state.activeRepoId);
  const openStashDiff = useDiffStore((state) => state.openStashDiff);
  const [files, setFiles] = useState<StashFileDto[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);

  useEffect(() => {
    if (!open || !repoId || !entry) return;
    let cancelled = false;
    setLoading(true);
    setError(null);
    setFiles([]);
    setSelected(null);
    void api
      .dispatch({ type: 'stashShow', repoId, id: entry.oid })
      .then((result) => {
        if (cancelled) return;
        setFiles(result.files);
        setLoading(false);
      })
      .catch((failure: unknown) => {
        if (cancelled) return;
        setError(messageKeyOf(failure));
        setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [open, repoId, entry]);

  const openFile = (file: StashFileDto) => {
    if (!repoId || !entry) return;
    openStashDiff(repoId, entry.oid, file.path, {
      untracked: file.untracked,
      changeKind: file.kind,
    });
    // Deliberately left open, like the file-history dialog: an entry is often
    // inspected file by file, and closing here would make every look-up cost a
    // re-open. The diff viewer is behind the modal, and one Esc returns to it.
  };

  // Enter mirrors double-click: opening a file's diff is the row's read-only
  // verb, exactly like the reflog viewer; this list mutates nothing, so every
  // row is actionable and no Enter can land on a write.
  const nav = useListNav({
    count: files.length,
    onActivate: (index) => {
      const file = files[index];
      if (file) openFile(file);
    },
  });

  if (!entry) return null;

  const chosen = files.find((file) => file.path === selected) ?? null;

  return (
    <Modal
      open={open}
      title={t('stash.viewTitle', { selector: entry.selector, message: entry.message })}
      onCancel={onClose}
      width={720}
      destroyOnHidden
      className="ag-stashview-modal"
      footer={
        <div className="ag-stashview-footer">
          <span className="ag-stashview-hint">{t('stash.viewOpenHint')}</span>
          <Button size="small" type="primary" disabled={!chosen} onClick={() => chosen && openFile(chosen)}>
            {t('stash.openDiff')}
          </Button>
        </div>
      }
    >
      {loading ? (
        <div className="ag-dialog-loading">
          <Spin size="small" /> <span>{t('stash.viewLoading')}</span>
        </div>
      ) : error ? (
        <EmptyState title={t('stash.viewFailed')} hint={t(error, { defaultValue: error })} />
      ) : files.length === 0 ? (
        <EmptyState title={t('stash.viewEmpty')} />
      ) : (
        <div
          className="ag-stashview-list"
          role="grid"
          aria-label={t('stash.viewTitle', { selector: entry.selector, message: entry.message })}
          {...nav.containerProps}
        >
          {files.map((file, index) => (
            <div
              // The path alone is not a key: the same path can appear once from
              // the tracked diff and once from the untracked parent, and React
              // would silently drop one row.
              key={`${file.untracked ? 'untracked' : 'tracked'}:${file.path}`}
              role="row"
              className={`ag-stashview-row${selected === file.path ? ' is-selected' : ''}${
                nav.isActive(index) ? ' is-active' : ''
              }`}
              title={file.path}
              {...nav.rowProps(index)}
              // Selection and highlight are different things: aria-selected is the
              // file driving the footer button, the `is-active` ring is where the
              // arrow keys sit. The hook's default (highlight = selection) is the
              // wrong truth here, so the host overwrites it after the spread.
              aria-selected={selected === file.path}
              onClick={() => {
                setSelected(file.path);
                nav.setActive(index);
              }}
              onDoubleClick={() => openFile(file)}
            >
              <span role="gridcell">
                <StatusBadge badge={CHANGE_BADGE[file.kind]} className={badgeClass(file.kind)} />
              </span>
              <span className="ag-stashview-path" role="gridcell">
                {file.path}
              </span>
              {file.untracked ? (
                <span className="ag-stashview-flag" role="gridcell" title={t('stash.viewUntrackedHint')}>
                  {t('stash.viewUntracked')}
                </span>
              ) : null}
            </div>
          ))}
        </div>
      )}
      {/* The untracked explanation sits once below the list rather than inside
          every affected row: thirty untracked files do not need the same
          sentence thirty times, and a per-row tooltip is not discoverable. */}
      {files.some((file) => file.untracked) ? (
        <div className="ag-dialog-hint">{t('stash.viewUntrackedHint')}</div>
      ) : null}
    </Modal>
  );
}
