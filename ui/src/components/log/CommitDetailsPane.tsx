import { useEffect, useMemo, useState } from 'react';
import { App as AntApp, Spin } from 'antd';
import { api } from '../../api/commands';
import { activeCommitDiffPath } from '../../lib/activeDiff';
import { messageKeyOf, refreshRepoState } from '../../lib/repoOps';
import { useExternalEditor } from '../../lib/openEditor';
import { useListNav } from '../../lib/useListNav';
import {
  CloseOutlined,
  EyeOutlined,
  FolderOutlined,
  HistoryOutlined,
  MenuFoldOutlined,
  MenuUnfoldOutlined,
  UndoOutlined,
} from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { DEFAULT_LAYOUT, LAYOUT_BOUNDS, selectActiveRepo, useAppStore } from '../../store/appStore';
import { useDiffStore } from '../../store/diffStore';
import { useLogStore } from '../../store/logStore';
import { useUiStore } from '../../store/uiStore';
import { CHANGE_BADGE, RENAME_ARROW, ROW_HINT_SEPARATOR, badgeClass, copyTextSafe, formatDateTime, shortHash } from '../../lib/format';
import { baseName, buildDetailTree, detailAllDirIds, flattenDetailRows, renameSourceOf, rowIndent } from '../../lib/changeTree';
import { refChipClass } from '../../lib/refs';
import { item, openMenuForEvent, separator } from '../common/ContextMenu';
import { ResizeHandle } from '../common/ResizeHandle';
import { EmptyState, IconButton, StatusBadge } from '../common/Ui';
import { openRevertScopeConfirm } from './RevertFileDialog';
import { restoreFilesFromCommit } from './restoreFromFile';
import { revertCommandsOf } from './revertScope';

export function CommitDetailsPane() {
  const { t, i18n } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const repo = useAppStore((state) => selectActiveRepo(state));
  const repoId = repo?.repoId ?? '';
  const detail = useLogStore((state) => state.detail);
  const detailLoading = useLogStore((state) => state.detailLoading);
  const detailError = useLogStore((state) => state.detailError);
  const selectCommit = useLogStore((state) => state.selectCommit);
  const openCommitDiff = useDiffStore((state) => state.openCommitDiff);
  // Two narrow selectors rather than the whole store: this pane only needs to know
  // which tab is on screen, and a whole-store subscription would re-render it on
  // every open of any diff anywhere in the app.
  const diffTabs = useDiffStore((state) => state.tabs);
  const activeTabId = useDiffStore((state) => state.activeTabId);
  const openDialog = useUiStore((state) => state.openDialog);
  // 2.14.4: opening a file in the configured editor is a worktree action with a
  // command preview, so it goes through the shared helper rather than a
  // second copy of the consent flow.
  const openExternal = useExternalEditor();
  // The divider between the changed-file list and the message (DESIGN.md 2.4.3,
  // D212): stored height + setter, read as two narrow selectors like every other
  // handle in this app.
  const layout = useAppStore((state) => state.layout);
  const setLayout = useAppStore((state) => state.setLayout);

  const detailId = detail?.id ?? null;

  /**
   * The changed-file row whose diff is the active tab, or null (DESIGN.md 2.4.3
   * 提交详情: the row says 「正在查看」 without the user guessing which tab is
   * theirs). Exact identity only — see `activeCommitDiffPath` for why every
   * mismatch stays unhighlighted instead of guessing.
   */
  const openPath = useMemo(
    () =>
      detailId === null
        ? null
        : activeCommitDiffPath({ tabs: diffTabs, activeTabId, repoId, commitId: detailId }),
    [diffTabs, activeTabId, repoId, detailId],
  );

  /**
   * The one "open this row's commit diff" path: the row click, the context menu's
   * show-diff entry and the Enter key all go through it, so the three cannot drift
   * on which commit/path pair they hand the store.
   */
  const openFileDiff = (path: string) => {
    if (detailId === null) return;
    openCommitDiff(repoId, detailId, path);
  };

  /**
   * The changed-file TREE (DESIGN.md D222): the detail read answers a flat path
   * list and the pane shows IDEA's hierarchy on the commit tree's trie — every
   * level kept, directories counting their files. Expansion is keyed by node id
   * and re-opens fully when another commit is selected (the commit panel's
   * posture): collapsing is a reading gesture, not a fact about a commit.
   */
  const section = useMemo(() => (detail ? buildDetailTree(detail.changedFiles) : null), [detail]);
  const allDirIds = useMemo(() => (section ? detailAllDirIds(section) : []), [section]);
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());
  useEffect(() => {
    setExpanded(new Set(section ? detailAllDirIds(section) : []));
    // Re-initialise per commit; the current section reads once here.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [detailId]);
  const treeRows = useMemo(
    () => (section ? flattenDetailRows(section, expanded) : []),
    [section, expanded],
  );

  /** The directory row's verb: clicking the row and Enter both fold/unfold it. */
  const toggleDir = (id: string) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  /**
   * Enter on a row opens its diff — the same verb a click has, matching the lists
   * DESIGN.md 2.12.8 makes keyboard-walkable. The hook owns the single tab stop,
   * the arrow keys and the highlight; the host supplies the markup and this verb.
   * Since D222 the walk runs over the flattened tree, so Enter on a directory
   * folds it instead — a dir row's only verb.
   */
  const nav = useListNav({
    count: treeRows.length,
    onActivate: (index) => {
      const row = treeRows[index];
      if (!row) return;
      if (row.node.isDir) toggleDir(row.node.id);
      else openFileDiff(row.node.path);
    },
  });

  /**
   * Refs split by what they actually assert: a branch contains the commit, a tag
   * merely points at it. The panel counts them in separate sentences for that
   * reason (see the two lines near the bottom of the pane).
   */
  const branchRefs = detail ? detail.refs.filter((badge) => badge.kind !== 'tag') : [];
  const tagRefs = detail ? detail.refs.filter((badge) => badge.kind === 'tag') : [];

  const revertCommit = () => {
    if (!detail || !repoId) return;
    // Same shared confirm+checklist flow as the log pane's menu entry (DESIGN.md
    // 2.11.4): one gating implementation for both surfaces.
    openRevertScopeConfirm(modal, t, {
      title: t('log.revertTitle', { hash: shortHash(detail.id) }),
      repoId,
      ids: [detail.id],
      // One dispatch per run, and a single commit is always one run: `revertCommandsOf`
      // keeps the command byte-identical to the pre-checklist dialog when nothing was
      // unchecked, and adds the parent (`mainline`) when this commit is a merge — the same
      // answer the log pane's revert-selected sends, so the two entry points cannot disagree
      // about what "revert this merge" means.
      run: async (answer) => {
        try {
          for (const command of revertCommandsOf(repoId, answer)) {
            const snapshot = await api.dispatch(command);
            useAppStore.getState().applySnapshot(snapshot);
          }
          message.success(t('log.reverted', { count: 1 }));
          await refreshRepoState(repoId, { log: true });
        } catch (failure) {
          const key = messageKeyOf(failure);
          message.error(t(key, { defaultValue: key }));
        }
      },
    });
  };

  /**
   * 「恢复/更新」 (DESIGN.md 2.4.3 `?`): this commit's version of every file it
   * left in its tree, in ONE dispatch — the engine decides per path (needs_confirmation,
   * refusals) and looping per file would split one intent into N requests. `deleted`
   * rows are excluded: the commit's tree no longer has them, so the engine could only
   * answer `unusable.missing` (`restore.missing_in_commit`) — the row menu disables that
   * per row with the same reason.
   */
  const restoreCommitFiles = () => {
    if (!detail || !repoId) return;
    const paths = detail.changedFiles.filter((file) => file.kind !== 'deleted').map((file) => file.path);
    if (paths.length === 0) return;
    restoreFilesFromCommit({ modal, message }, t, repoId, detail.id, paths);
  };

  const openFirst = () => {
    if (!detail) return;
    // The first VISIBLE file row (D222): with a directory folded, its files are
    // not on screen and highlighting one would mark a row the reader cannot see;
    // with everything folded, fall back to the commit's first changed file.
    const first = treeRows.find((row) => !row.node.isDir)?.node.path ?? detail.changedFiles[0]?.path;
    if (first) openFileDiff(first);
    else message.info(t('diff.noHunks'));
  };

  /** Whether the changed-file list has any rows to navigate. */
  const hasFiles = detail !== null && detail.changedFiles.length > 0;

  return (
    <div className="ag-details-pane">
      <div className="ag-pane-toolbar">
        {/* DESIGN.md 2.4.3 `:165` order: `?` 恢复/更新, ↩ Revert, 👁 Show Diff, × 关闭.
            ⇕ 展开 is deliberately absent: opening one diff tab per changed file has no
            grounded concurrency cap anywhere in the UI (diffStore.openCommitDiff is
            per-tab, restoreBounds.ts's MAX_RESTORE_* are session-restore budgets), and an
            uncapped loop would flood the tab bar — see this lane's report. */}
        <IconButton
          title={t('log.restoreFiles')}
          icon={<HistoryOutlined />}
          disabled={!detail || detail.changedFiles.every((file) => file.kind === 'deleted')}
          hint={
            detail && detail.changedFiles.every((file) => file.kind === 'deleted')
              ? t('restore.missing_in_commit')
              : undefined
          }
          onClick={restoreCommitFiles}
        />
        <IconButton
          title={t('context.revert')}
          icon={<UndoOutlined />}
          disabled={!detail}
          onClick={revertCommit}
        />
        <IconButton
          title={t('context.showDiff')}
          icon={<EyeOutlined />}
          disabled={!detail || detail.changedFiles.length === 0}
          onClick={openFirst}
        />
        <div className="ag-toolbar-spacer" />
        {/* The tree pair (DESIGN.md D222): fold/unfold the directory rows. These
            open no tab, so they carry no cap question — the ⇕ note above stands. */}
        <IconButton
          title={t('commit.expandAll')}
          icon={<MenuUnfoldOutlined />}
          disabled={!section || allDirIds.length === 0}
          onClick={() => setExpanded(new Set(allDirIds))}
        />
        <IconButton
          title={t('commit.collapseAll')}
          icon={<MenuFoldOutlined />}
          disabled={!section || allDirIds.length === 0}
          onClick={() => setExpanded(new Set())}
        />
        <IconButton
          title={t('diff.closeTab')}
          icon={<CloseOutlined />}
          disabled={!detail}
          onClick={() => void selectCommit(repoId, null)}
        />
      </div>

      {/* D212: 变更文件列表在上、提交消息在下，中间是一条可拖的分界线。此前这里
          是一个黏在窗格底部的「提交详情」标题条和一行「变更文件（N）」——IDEA 的
          Commit details 两样都没有（2.4.3）：分区靠那条缝，名字只给读屏。 */}
      {detail && !detailLoading && !detailError ? (
        <>
          <div className="ag-detail-files-scroll" style={{ height: layout.detailFilesHeight }}>
            {/* Files first, then the message, then who and where it lives: the
                order the same window uses in IDEA, and the order a reader asks in
                — "what did it touch" before "what did it say". */}
            <div
              className="ag-detail-files"
              // A tree only when it holds rows: with no changed files there is
              // nothing to walk, so an empty tree must not own a tab stop or
              // announce a treeitem role it has none of.
              role={hasFiles ? 'tree' : undefined}
              aria-label={hasFiles ? t('log.changedFiles', { count: detail.changedFiles.length }) : undefined}
              {...(hasFiles ? nav.containerProps : {})}
            >
              {treeRows.map((row, index) => {
                const { node, depth } = row;
                if (node.isDir) {
                  const dirOpen = expanded.has(node.id);
                  // A directory row toggles — it opens no diff and carries no menu; its
                  // count is the file tally under it, same wording as the commit tree.
                  return (
                    <div
                      key={node.id}
                      className={`ag-detail-file${nav.isActive(index) ? ' is-active' : ''}`}
                      style={{ paddingLeft: rowIndent(depth) }}
                      role="treeitem"
                      aria-level={depth + 1}
                      aria-expanded={dirOpen}
                      {...nav.rowProps(index)}
                      title={node.path}
                      onClick={() => toggleDir(node.id)}
                    >
                      <span className="ag-row-icon is-folder">
                        <FolderOutlined />
                      </span>
                      <span className="ag-row-name">{node.name}</span>
                      <span className="ag-row-count">{t('commit.fileCount', { count: node.fileCount })}</span>
                    </div>
                  );
                }
                // The row's node IS the file (directories returned above); the name stays
                // `file` because every affordance below addresses the file, not the slot.
                const file = node;
                // One gate for both rename surfaces: renameSourceOf refuses a non-`renamed`
                // row's oldPath outright — the commit lane's `copy` rows carry their source
                // too (core ChangedFile::old_path) and labelling those 「重命名自」 would
                // claim a deletion that never happened (api/types.ts ChangedFileDto doc).
                const renameOld = renameSourceOf(file);
                // `aria-current` says this row's diff is the tab on screen; the
                // keyboard highlight the hook maintains is a different fact and
                // keeps its own attribute from rowProps.
                const isOpen = openPath !== null && openPath === file.path;
                // A trie file node always carries its kind — only directories omit it,
                // and they took the branch above. The assertion answers the optionality
                // of ChangeTreeNode.kind, not a case the builder can produce.
                const kind = file.kind!;
                return (
                <div
                  key={file.id}
                  // `is-active` is the visual half of the hook's highlight: the hook
                  // returns the index but no class (hosts own their row markup), and
                  // without it the shared keyboard wash in list-nav.css has no selector
                  // match — the keyboard would move with nothing on screen to show it.
                  className={`ag-detail-file${nav.isActive(index) ? ' is-active' : ''}${isOpen ? ' is-open' : ''}`}
                  style={{ paddingLeft: rowIndent(depth) }}
                  role="treeitem"
                  aria-level={depth + 1}
                  {...nav.rowProps(index)}
                  aria-current={isOpen ? 'true' : undefined}
                  // Rename rows lead the tooltip with the provenance sentence (the body's
                  // `old -> new` shows basenames since D222; only the tooltip carries both
                  // full paths), then keep the plain path so the copy-to-clipboard
                  // affordance it always had survives. Composition idiom from ChangeTree.
                  title={
                    renameOld
                      ? `${t('diff.renameFrom', { oldPath: renameOld })}${ROW_HINT_SEPARATOR}${file.path}`
                      : file.path
                  }
                  onClick={() => openFileDiff(file.path)}
                  onContextMenu={(event) =>
                    openMenuForEvent(event, [
                      item({
                        id: 'show-diff',
                        label: t('context.showDiff'),
                        onSelect: () => openFileDiff(file.path),
                      }),
                      item({
                        id: 'restore-file',
                        label: t('log.restoreFile'),
                        // The commit deleted this file, so its tree cannot answer "the
                        // commit's version" — the engine would only say
                        // restore.missing_in_commit. Same reason shape as the editor row
                        // below (5.3), same wording as the engine copy.
                        disabled: file.kind === 'deleted',
                        hint: file.kind === 'deleted' ? t('restore.missing_in_commit') : undefined,
                        onSelect: () => restoreFilesFromCommit({ modal, message }, t, repoId, detail.id, [file.path]),
                      }),
                      item({
                        id: 'editor',
                        label: t('context.openEditor'),
                        // A file this commit deleted is usually gone from the worktree, and the
                        // editor opens the worktree copy - same rule as the commit tree (5.3).
                        disabled: file.kind === 'deleted',
                        onSelect: () => repoId && openExternal(repoId, file.path),
                      }),
                      item({
                        id: 'history',
                        label: t('context.fileHistory'),
                        onSelect: () => openDialog({ kind: 'fileHistory', path: file.path }),
                      }),
                      item({
                        id: 'apply-patch',
                        label: t('palette.applyPatch'),
                        onSelect: () => openDialog({ kind: 'applyPatch', path: file.path }),
                      }),
                      separator(),
                      item({
                        id: 'copy',
                        label: t('context.copyPath'),
                        onSelect: () => void copyTextSafe(file.path),
                      }),
                    ])
                  }
                >
                  <StatusBadge badge={CHANGE_BADGE[kind]} className={badgeClass(kind)} />
                  {/* A rename REPLACES the path span instead of preceding it, mirroring the
                      commit tree's `.ag-change-rename` chip. Since D222 both halves carry
                      BASE names — the directories are the tree now, so printing the full
                      path again in the row would repeat what the indentation already says.
                      The old side shrinks first; the destination — the path the click
                      opens — yields last, and the tooltip keeps the full pair. */}
                  {renameOld ? (
                    <span className="ag-detail-file-rename">
                      <span className="ag-detail-file-rename-old">{baseName(renameOld)}</span>
                      <span className="ag-detail-file-rename-arrow" aria-hidden="true">
                        {RENAME_ARROW}
                      </span>
                      {/* D230: the name wears the row's own status class — the same
                          `badgeClass(kind)` the colour dot two slots above carries, so
                          name and mark are one fact reading one token. The SOURCE half
                          stays recessive on purpose: it names a path that no longer
                          exists, and IDEA recesses it the same way. */}
                      <span className={`ag-detail-file-rename-new ${badgeClass(kind)}`}>{file.name}</span>
                    </span>
                  ) : (
                    <span className={`ag-detail-file-path ${badgeClass(kind)}`}>{file.name}</span>
                  )}
                  <span className="ag-detail-file-open">›</span>
                </div>
                );
              })}
            </div>
          </div>
          <ResizeHandle
            growsTowards="down"
            value={layout.detailFilesHeight}
            min={LAYOUT_BOUNDS.detailFilesHeight.min}
            max={LAYOUT_BOUNDS.detailFilesHeight.max}
            onChange={(value) => setLayout({ detailFilesHeight: value })}
            onReset={() => setLayout({ detailFilesHeight: DEFAULT_LAYOUT.detailFilesHeight })}
            label={t('log.changedFiles', { count: detail.changedFiles.length })}
          />
          <div className="ag-details-scroll">
            <pre className="ag-detail-message">{detail.message}</pre>
            {/* One line, hash first, the way the reference window prints it: the
                identity of the commit, then who wrote it and when. Kept as one
                wrappable row instead of three stacked blocks so a long message
                cannot push the sha off screen. */}
            <div className="ag-detail-meta">
              <span className="ag-detail-hash" title={detail.id}>
                {shortHash(detail.id)}
              </span>
              <span className="ag-detail-author">
                <span className="ag-detail-name">{detail.authorName}</span>
                <span className="ag-detail-email">&lt;{detail.authorEmail}&gt;</span>
              </span>
              <span className="ag-detail-date">{formatDateTime(detail.authorTime, i18n.language)}</span>
            </div>
            {detail.committerName !== detail.authorName ? (
              <div className="ag-detail-committer">
                {t('log.committer')}: {detail.committerName} · {formatDateTime(detail.committerTime, i18n.language)}
              </div>
            ) : null}
            {/* 「在 N 个分支中」 counts only refs that are branches (local or
                remote). Tags point at the commit without containing it, so folding
                them into the count would state a fact the repository does not
                have; they get their own line. */}
            {branchRefs.length > 0 ? (
              <div className="ag-detail-refs-line">
                <span className="ag-detail-refs-title">{t('log.refsInBranches', { count: branchRefs.length })}</span>
                <span className="ag-detail-refs">
                  {branchRefs.map((badge) => (
                    <span key={`${badge.kind}:${badge.name}`} className={refChipClass(badge.kind)} title={badge.name}>
                      {badge.name}
                    </span>
                  ))}
                </span>
              </div>
            ) : null}
            {tagRefs.length > 0 ? (
              <div className="ag-detail-refs-line">
                <span className="ag-detail-refs-title">{t('log.tagsTitle', { count: tagRefs.length })}</span>
                <span className="ag-detail-refs">
                  {tagRefs.map((badge) => (
                    <span key={`${badge.kind}:${badge.name}`} className={refChipClass(badge.kind)} title={badge.name}>
                      {badge.name}
                    </span>
                  ))}
                </span>
              </div>
            ) : null}
          </div>
        </>
      ) : (
        <div className="ag-details-scroll">
          {detailLoading ? (
            <div className="ag-details-loading">
              <Spin size="small" />
            </div>
          ) : detailError ? (
            <EmptyState title={t('diff.loadFailed')} hint={t(detailError, { defaultValue: detailError })} />
          ) : (
            <EmptyState title={t('log.selectCommit')} />
          )}
        </div>
      )}
    </div>
  );
}
