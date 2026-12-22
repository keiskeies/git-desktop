import { useTranslation } from 'react-i18next';
import { App as AntApp } from 'antd';
import { BranchesOutlined } from '@ant-design/icons';
import { selectActiveRepo, useAppStore } from '../../store/appStore';
import { useDiffStore } from '../../store/diffStore';
import { useLogStore } from '../../store/logStore';
import { useUiStore } from '../../store/uiStore';
import { copyTextSafe, pathSegments } from '../../lib/format';
import { syncMenuEntries, upstreamStateOf } from '../../lib/gitMenuOps';
import { item, openMenuForAnchor, openMenuForEvent, separator, type MenuEntry } from '../common/ContextMenu';
import { TaskCenter } from './TaskCenter';
import { WatchBadge } from './WatchBadge';

export function StatusBar() {
  const { t } = useTranslation();
  const { message, notification } = AntApp.useApp();
  const repo = useAppStore((state) => selectActiveRepo(state));
  const activeTabId = useDiffStore((state) => state.activeTabId);
  const tabs = useDiffStore((state) => state.tabs);
  const branchTree = useLogStore((state) => state.branchTree);
  const setLogTab = useLogStore((state) => state.setTab);
  const openDialog = useUiStore((state) => state.openDialog);
  if (!repo) return null;
  const snapshot = repo.snapshot;
  const repoId = repo.repoId;
  const headBranch = snapshot?.headBranch ?? null;
  const activeTab = tabs.find((tab) => tab.id === activeTabId && tab.repoId === repo.repoId);
  const status = snapshot?.status;
  const dirty = (status?.total ?? 0) > 0;
  const segments = activeTab ? [repo.name, ...pathSegments(activeTab.path)] : [repo.name];

  /**
   * DESIGN.md 2.12.3 「状态栏 Git 状态 | Fetch；Pull；Push；Copy Branch Name；
   * Open Log」, in spec order. The remote trio comes from lib/gitMenuOps — the
   * same entries and the same fetch the title-bar ↑/↓ menu uses (one fetch
   * implementation for both entry points, D48 ①). The anchor is styled like the
   * branch button because left click opens this menu too (see the JSX below): on
   * a 24px-high strip, a button whose two mouse buttons do different things is
   * a button the user has to remember.
   */
  const gitMenuEntries = (): MenuEntry[] => [
    ...syncMenuEntries({
      repoId,
      snapshotReady: snapshot !== null && snapshot !== undefined,
      upstream: upstreamStateOf(branchTree),
      fetchLabel: t('shell.fetch'),
      openDialog,
      t,
      message,
      notification,
    }),
    separator(),
    item({
      id: 'copy-branch',
      label: t('context.copyBranchName'),
      // Same criterion as the title-bar branch menu (TitleBar.tsx): a detached
      // HEAD or an unborn branch has no name to copy, and that is the hint.
      disabled: !headBranch,
      hint: headBranch ? undefined : t('branch.noBranch'),
      onSelect: () => headBranch && void copyTextSafe(headBranch),
    }),
    item({
      id: 'show-log',
      label: t('context.openInLog'),
      onSelect: () => {
        setLogTab('log');
        window.dispatchEvent(new CustomEvent('ag:show-log'));
      },
    }),
  ];

  return (
    <div className="ag-statusbar">
      <div className="ag-status-crumbs" title={activeTab?.path ?? repo.path}>
        {segments.map((segment, index) => (
          <span key={`${segment}-${index}`} className="ag-crumb">
            {index > 0 ? <span className="ag-crumb-sep">›</span> : null}
            <span className={index === segments.length - 1 ? 'is-current' : ''}>{segment}</span>
          </span>
        ))}
      </div>
      <div className="ag-status-right">
        <button
          type="button"
          className="ag-status-item ag-toolbar-text-btn"
          title={dirty ? t('shell.dirty') : t('shell.clean')}
          aria-label={t('status.menuGitStatus')}
          onClick={(event) => openMenuForAnchor(event.currentTarget, gitMenuEntries())}
          onContextMenu={(event) => openMenuForEvent(event, gitMenuEntries())}
        >
          <BranchesOutlined />
          <span>{snapshot?.headBranch ?? t('shell.noBranch')}</span>
          <span className={`ag-status-dot ${dirty ? 'is-dirty' : 'is-clean'}`} aria-hidden="true" />
          <span>{t('status.changes', { count: status?.total ?? 0 })}</span>
        </button>
        {status && status.conflicted > 0 ? (
          <button
            type="button"
            className="ag-status-item ag-toolbar-text-btn is-conflict"
            title={t('status.conflict')}
            aria-label={t('status.menuGitStatus')}
            onClick={(event) => openMenuForAnchor(event.currentTarget, gitMenuEntries())}
            onContextMenu={(event) => openMenuForEvent(event, gitMenuEntries())}
          >
            ! {status.conflicted}
          </button>
        ) : null}
        <WatchBadge repoId={repo.repoId} />
        <TaskCenter />
      </div>
    </div>
  );
}
