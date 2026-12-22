import { useEffect, useRef, useState } from 'react';
import { App as AntApp, Button, Modal, Select } from 'antd';
import { ArrowDownOutlined, ArrowUpOutlined, HolderOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type { RebaseAction, RebaseEntryDto } from '../../api/types';
import { api } from '../../api/commands';
import { useAppStore } from '../../store/appStore';
import { useOpsStore } from '../../store/opsStore';
import { messageKeyOf, refreshRepoState } from '../../lib/repoOps';
import { shortHash } from '../../lib/format';
import { offerUndo } from '../../lib/undo';
import { DialogError } from '../common/DialogForm';
import { IconButton, EmptyState } from '../common/Ui';

const ACTIONS: RebaseAction[] = ['pick', 'reword', 'edit', 'squash', 'fixup', 'drop'];

export interface InteractiveRebaseDialogProps {
  open: boolean;
  upstream: string;
  entries: RebaseEntryDto[];
  truncated: boolean;
  onClose: () => void;
}

/**
 * Mirrors `RebaseTodo::validate` (core/src/domain/rebase.rs): the first entry
 * cannot squash/fixup, at least one commit must be kept, and squash/fixup needs
 * a kept commit above it. The backend stays authoritative.
 */
export function validateRebaseEntries(entries: RebaseEntryDto[]): string | null {
  if (entries.length === 0) return 'rebase.errEmpty';
  const keeps = (action: RebaseAction) => action !== 'drop';
  if (!entries.some((entry) => keeps(entry.action))) return 'rebase.errNoKept';
  for (let index = 0; index < entries.length; index += 1) {
    const entry = entries[index];
    if (entry.action !== 'squash' && entry.action !== 'fixup') continue;
    if (index === 0) return 'rebase.errLeadingSquash';
    if (!entries.slice(0, index).some((previous) => keeps(previous.action))) return 'rebase.errNoPrevious';
  }
  return null;
}

export function InteractiveRebaseDialog({ open, upstream, entries, truncated, onClose }: InteractiveRebaseDialogProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const [rows, setRows] = useState<RebaseEntryDto[]>(entries);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [dragIndex, setDragIndex] = useState<number | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);
  const dragging = useRef<number | null>(null);

  useEffect(() => {
    if (!open) return;
    setRows(entries);
    setError(null);
    setBusy(false);
    setDragIndex(null);
  }, [open, entries]);

  const invalid = validateRebaseEntries(rows);

  const patchRow = (index: number, action: RebaseAction) => {
    setRows((current) => current.map((entry, position) => (position === index ? { ...entry, action } : entry)));
  };

  const move = (index: number, delta: 1 | -1) => {
    const target = index + delta;
    if (target < 0 || target >= rows.length) return;
    setRows((current) => {
      const next = [...current];
      const [moved] = next.splice(index, 1);
      next.splice(target, 0, moved);
      return next;
    });
  };

  const beginDrag = (event: React.PointerEvent<HTMLButtonElement>, index: number) => {
    event.preventDefault();
    dragIndexHandler(index);
    const onMove = (moveEvent: PointerEvent) => {
      const container = listRef.current;
      const from = dragging.current;
      if (!container || from === null) return;
      const rowNodes = Array.from(container.querySelectorAll<HTMLElement>('[data-rebase-row]'));
      let target = from;
      for (let position = 0; position < rowNodes.length; position += 1) {
        const rect = rowNodes[position].getBoundingClientRect();
        if (moveEvent.clientY >= rect.top && moveEvent.clientY <= rect.bottom) {
          target = position;
          break;
        }
      }
      if (moveEvent.clientY < 0) target = 0;
      if (target === from) return;
      setRows((current) => {
        const next = [...current];
        const [moved] = next.splice(from, 1);
        next.splice(target, 0, moved);
        return next;
      });
      dragging.current = target;
      dragIndexHandler(target);
    };
    const onUp = () => {
      dragging.current = null;
      dragIndexHandler(null);
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
    };
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
  };

  const dragIndexHandler = (value: number | null) => {
    dragging.current = value;
    setDragIndex(value);
  };

  const start = async () => {
    if (!repoId || busy || invalid) return;
    setBusy(true);
    setError(null);
    // Anchor for the undo offer's freshness gate: read before the rebase call.
    const startedAtMs = Date.now();
    try {
      await api.dispatch({
        type: 'startRebase',
        repoId,
        upstream,
        todo: { entries: rows },
      });
      onClose();
      await refreshRepoState(repoId, { log: true });
      const ops = useOpsStore.getState().states[repoId];
      if (ops?.rebase && ops.conflicts) message.warning(t('rebase.conflictNote'));
      else {
        message.success(t('rebase.started'));
        // 2.9.4 「完成后 Toast 提供撤销」. Only the completed branch asks: while the
        // sequencer is paused the engine refuses the record (a detached
        // mid-sequence HEAD must never be a restore target), so asking there would
        // just silently do nothing.
        await offerUndo(repoId, ['rebase'], startedAtMs);
      }
    } catch (failure) {
      await refreshRepoState(repoId);
      const ops = useOpsStore.getState().states[repoId];
      if (ops?.rebase) {
        // Conflicts stop the rebase: the banner owns continue/skip/abort.
        onClose();
        message.warning(t('rebase.conflictNote'));
      } else {
        setError(messageKeyOf(failure));
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      title={t('rebase.title')}
      onCancel={onClose}
      width={760}
      destroyOnHidden
      className="ag-rebase-modal"
      footer={
        <div className="ag-rebase-footer">
          <span className="ag-rebase-upstream">
            {t('rebase.subtitle', { count: rows.length, upstream: upstream.slice(0, 10) })}
          </span>
          <span className="ag-toolbar-spacer" />
          <Button onClick={onClose}>{t('context.cancel')}</Button>
          <Button type="primary" disabled={Boolean(invalid) || busy} loading={busy} onClick={() => void start()}>
            {t('rebase.start')}
          </Button>
        </div>
      }
    >
      {truncated ? <div className="ag-dialog-hint">{t('rebase.truncated')}</div> : null}
      {rows.length === 0 ? (
        <EmptyState title={t('rebase.errEmpty')} />
      ) : (
        <>
          <div className="ag-rebase-head">
            <span className="ag-rebase-col-action">{t('rebase.action')}</span>
            <span className="ag-rebase-col-summary">{t('rebase.summary')}</span>
          </div>
          <div className="ag-rebase-list" ref={listRef} role="list">
            {rows.map((entry, index) => (
              <div
                key={`${entry.id}-${index}`}
                data-rebase-row
                role="listitem"
                className={`ag-rebase-row ${dragIndex === index ? 'is-dragging' : ''}`}
              >
                <button
                  type="button"
                  className="ag-rebase-grip"
                  aria-label={t('rebase.dragHandle')}
                  title={t('rebase.dragHandle')}
                  onPointerDown={(event) => beginDrag(event, index)}
                >
                  <HolderOutlined />
                </button>
                <span className="ag-rebase-order">{index + 1}</span>
                <Select
                  size="small"
                  className="ag-rebase-action"
                  value={entry.action}
                  onChange={(value) => patchRow(index, value as RebaseAction)}
                  options={ACTIONS.map((action) => ({ value: action, label: t(`rebase.${action}`) }))}
                />
                <span className="ag-rebase-summary" title={`${entry.summary} (${shortHash(entry.id)})`}>
                  <span className="ag-rebase-hash">{shortHash(entry.id)}</span>
                  {entry.summary}
                </span>
                <span className="ag-rebase-moves">
                  <IconButton
                    title={t('rebase.moveUp')}
                    icon={<ArrowUpOutlined />}
                    disabled={index === 0}
                    onClick={() => move(index, -1)}
                  />
                  <IconButton
                    title={t('rebase.moveDown')}
                    icon={<ArrowDownOutlined />}
                    disabled={index === rows.length - 1}
                    onClick={() => move(index, 1)}
                  />
                </span>
              </div>
            ))}
          </div>
          {invalid ? (
            <div className="ag-form-error" role="alert">
              {t(invalid)}
            </div>
          ) : null}
          <DialogError text={error ? t(error, { defaultValue: error }) : null} />
        </>
      )}
    </Modal>
  );
}
