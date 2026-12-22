import { useEffect, useMemo, useState } from 'react';
import { App as AntApp, Button, Checkbox, Modal } from 'antd';
import { EyeOutlined, RollbackOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type { ChangeDto } from '../../api/types';
import { api, toApiError } from '../../api/commands';
import { useAppStore } from '../../store/appStore';
import { useDiffStore } from '../../store/diffStore';
import { buildChangeSections, changeKey, checkState, parseChangeKey } from '../../lib/changeTree';
import { offerUndo } from '../../lib/undo';
import { ChangeTree, initialExpanded } from './ChangeTree';
import { IconButton } from '../common/Ui';

export interface RollbackDialogProps {
  open: boolean;
  repoId: string;
  changes: ChangeDto[];
  moduleRoots: string[];
  presetKeys: string[] | null;
  onClose: () => void;
}

function dedupeByPath(changes: ChangeDto[]): ChangeDto[] {
  const seen = new Set<string>();
  const out: ChangeDto[] = [];
  for (const change of changes) {
    if (seen.has(change.path)) continue;
    seen.add(change.path);
    // Rollback targets a path, not a stage: collapse staged/unstaged twins into
    // one tree row (the backend resets both index and worktree for the path).
    out.push({ ...change, stage: 'unstaged' });
  }
  return out;
}

export function RollbackDialog({ open, repoId, changes, moduleRoots, presetKeys, onClose }: RollbackDialogProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const groupMode = useAppStore((state) => state.groupMode);
  const openWorktreeDiff = useDiffStore((state) => state.openWorktreeDiff);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [deleteAdded, setDeleteAdded] = useState(false);
  const [busy, setBusy] = useState(false);
  const [wide, setWide] = useState(false);

  const deduped = useMemo(() => dedupeByPath(changes), [changes]);
  const sections = useMemo(
    () => buildChangeSections(deduped, groupMode, moduleRoots),
    [deduped, groupMode, moduleRoots],
  );
  const allKeys = useMemo(() => sections.flatMap((section) => section.keys), [sections]);

  useEffect(() => {
    if (!open) return;
    setExpanded(new Set(['rollback-root', ...initialExpanded(sections)]));
    const preset = presetKeys
      ? presetKeys
          .map((key) => parseChangeKey(key).path)
          .map((path) => {
            const match = deduped.find((change) => change.path === path);
            return match ? changeKey(match) : null;
          })
          .filter((key): key is string => Boolean(key))
      : allKeys;
    setSelected(new Set(preset.length > 0 ? preset : allKeys));
    setDeleteAdded(false);
    setBusy(false);
    // Reset only when the dialog opens or its payload changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, deduped, allKeys]);

  const selectedChanges = useMemo(
    () => deduped.filter((change) => selected.has(changeKey(change))),
    [deduped, selected],
  );
  const hasAdded = selectedChanges.some((change) => change.kind === 'added');
  const effectiveDeleteAdded = deleteAdded && hasAdded;

  useEffect(() => {
    if (!hasAdded) setDeleteAdded(false);
  }, [hasAdded]);

  const summary = useMemo(() => {
    const counts = new Map<string, number>();
    for (const change of selectedChanges) counts.set(change.kind, (counts.get(change.kind) ?? 0) + 1);
    const parts: string[] = [];
    const keys: Record<string, string> = {
      added: 'rollback.summaryAdded',
      modified: 'rollback.summary',
      deleted: 'rollback.summaryDeleted',
      renamed: 'rollback.summaryRenamed',
      untracked: 'rollback.summaryUntracked',
      type_changed: 'rollback.summary',
      conflict: 'rollback.summaryConflict',
    };
    for (const [kind, count] of counts) parts.push(t(keys[kind] ?? 'rollback.summary', { count }));
    return parts.join(' · ');
  }, [selectedChanges, t]);

  const toggleExpanded = (id: string) => {
    setExpanded((previous) => {
      const next = new Set(previous);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const selectKeys = (keys: string[], select: boolean) => {
    setSelected((previous) => {
      const next = new Set(previous);
      for (const key of keys) {
        if (select) next.add(key);
        else next.delete(key);
      }
      return next;
    });
  };

  const rootState = checkState(allKeys, selected);
  const rootOpen = expanded.has('rollback-root');

  const preview = () => {
    const first = selectedChanges[0];
    if (!first) return;
    openWorktreeDiff(repoId, first.path);
    onClose();
  };

  const runRollback = async () => {
    if (selectedChanges.length === 0) {
      message.warning(t('rollback.noneSelected'));
      return;
    }
    const paths = [...new Set(selectedChanges.map((change) => change.path))];
    setBusy(true);
    // Anchor for the undo offer's freshness gate: read before the mutation.
    const startedAtMs = Date.now();
    try {
      const result = await api.repoRollback(repoId, paths, effectiveDeleteAdded);
      message.success(t('rollback.success', { count: result.trackedCount + result.addedCount }));
      const snapshot = await api.repoRefresh(repoId);
      useAppStore.getState().applySnapshot(snapshot);
      setBusy(false);
      onClose();
      await offerUndo(repoId, ['rollback'], startedAtMs);
    } catch (error) {
      const apiError = toApiError(error);
      message.error(t('rollback.failed') + ': ' + t(apiError.messageKey, { defaultValue: apiError.messageKey }));
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      onCancel={onClose}
      footer={null}
      closable
      width={wide ? 760 : 420}
      className="ag-rollback-dialog"
      title={
        <div className="ag-rollback-title">
          <span>{t('rollback.title')}</span>
          <IconButton
            title={t('rollback.expand')}
            icon={<span>⤢</span>}
            onClick={() => setWide((value) => !value)}
          />
        </div>
      }
    >
      <div className="ag-rollback-body" style={{ height: wide ? 560 : 480 }}>
        <div className="ag-rollback-toolbar">
          <div className="ag-rollback-toolbar-left">
            <IconButton
              title={t('rollback.rollback')}
              icon={<RollbackOutlined />}
              onClick={() => void runRollback()}
              disabled={busy || selectedChanges.length === 0}
            />
            <IconButton
              title={t('rollback.preview')}
              icon={<EyeOutlined />}
              onClick={preview}
              disabled={selectedChanges.length === 0}
            />
          </div>
        </div>

        <div className="ag-rollback-tree">
          <div
            className="ag-change-row is-section is-rollback-root"
            onClick={() => toggleExpanded('rollback-root')}
            role="treeitem"
            aria-expanded={rootOpen}
          >
            <span className="ag-row-caret">{rootOpen ? '▾' : '▸'}</span>
            <span className="ag-row-check" onClick={(event) => event.stopPropagation()}>
              <Checkbox
                checked={rootState.checked}
                indeterminate={rootState.indeterminate}
                onChange={() => selectKeys(allKeys, !rootState.checked)}
                aria-label={t('rollback.selectAll')}
              />
            </span>
            <span className="ag-row-name">
              {allKeys.length === 0
                ? t('rollback.empty')
                : t('rollback.root', { count: allKeys.length })}
            </span>
          </div>
          {rootOpen ? (
            <ChangeTree
              sections={sections}
              selected={selected}
              expanded={expanded}
              onToggleExpand={toggleExpanded}
              onSelectKeys={selectKeys}
              onRowContextMenu={() => undefined}
              hideSections
              emptyText={t('rollback.empty')}
            />
          ) : null}
        </div>

        <div className="ag-rollback-summary">{summary}</div>
        <label className={`ag-rollback-delete ${hasAdded ? '' : 'is-disabled'}`}>
          <Checkbox
            checked={effectiveDeleteAdded}
            disabled={!hasAdded}
            onChange={(event) => setDeleteAdded(event.target.checked)}
          />
          <span>{t('rollback.deleteAdded')}</span>
          {!hasAdded ? <span className="ag-form-hint">{t('rollback.deleteAddedHint')}</span> : null}
        </label>
        {effectiveDeleteAdded ? <div className="ag-rollback-warning">{t('rollback.deleteAddedConfirm')}</div> : null}

        <div className="ag-rollback-footer">
          <Button onClick={onClose} disabled={busy}>
            {t('rollback.close')}
          </Button>
          <Button
            type="primary"
            danger
            loading={busy}
            disabled={selectedChanges.length === 0}
            onClick={() => void runRollback()}
          >
            {t('rollback.rollback')}
          </Button>
        </div>
      </div>
    </Modal>
  );
}
