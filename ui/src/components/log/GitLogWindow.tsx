import { useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import { DEFAULT_LAYOUT, LAYOUT_BOUNDS, useAppStore } from '../../store/appStore';
import { useLogStore, type LogTab } from '../../store/logStore';
import { ResizeHandle } from '../common/ResizeHandle';
import { BranchPane } from './BranchPane';
import { CommitListPane } from './CommitListPane';
import { CommitDetailsPane } from './CommitDetailsPane';
import { StashPane } from '../stash/StashPane';
import { WorktreePane } from '../worktree/WorktreePane';
import { SubmodulePane } from '../submodule/SubmodulePane';
import { LfsPane } from '../lfs/LfsPane';

const TABS: { key: LogTab; labelKey: string }[] = [
  { key: 'log', labelKey: 'log.logTab' },
  { key: 'stash', labelKey: 'stash.tab' },
  { key: 'worktree', labelKey: 'worktree.tab' },
  { key: 'submodule', labelKey: 'submodule.tab' },
  { key: 'lfs', labelKey: 'lfs.tab' },
];

/** Tabs whose body is one full-width entity list rather than the three-column history view. */
const SINGLE_PANE_TABS: readonly LogTab[] = ['stash', 'worktree', 'submodule', 'lfs'];

export function GitLogWindow() {
  const { t } = useTranslation();
  const layout = useAppStore((state) => state.layout);
  const setLayout = useAppStore((state) => state.setLayout);
  const tab = useLogStore((state) => state.tab);
  const setTab = useLogStore((state) => state.setTab);

  useEffect(() => {
    const showLog = () => setTab('log');
    const showStash = () => setTab('stash');
    const showWorktree = () => setTab('worktree');
    const showSubmodule = () => setTab('submodule');
    const showLfs = () => setTab('lfs');
    window.addEventListener('ag:show-log', showLog);
    window.addEventListener('ag:show-stash', showStash);
    window.addEventListener('ag:show-worktree', showWorktree);
    window.addEventListener('ag:show-submodule', showSubmodule);
    window.addEventListener('ag:show-lfs', showLfs);
    return () => {
      window.removeEventListener('ag:show-log', showLog);
      window.removeEventListener('ag:show-stash', showStash);
      window.removeEventListener('ag:show-worktree', showWorktree);
      window.removeEventListener('ag:show-submodule', showSubmodule);
      window.removeEventListener('ag:show-lfs', showLfs);
    };
  }, [setTab]);

  return (
    <section className="ag-gitlog-window" aria-label={t('log.logTab')}>
      <div className="ag-gitlog-tabs" role="tablist">
        {TABS.map((entry) => (
          <button
            key={entry.key}
            type="button"
            role="tab"
            aria-selected={tab === entry.key}
            className={`ag-gitlog-tab ${tab === entry.key ? 'is-active' : ''}`}
            onClick={() => setTab(entry.key)}
          >
            {t(entry.labelKey)}
          </button>
        ))}
        <div className="ag-toolbar-spacer" />
      </div>

      {SINGLE_PANE_TABS.includes(tab) ? (
        <div className="ag-gitlog-body is-git" style={{ gridTemplateColumns: 'minmax(0, 1fr)' }}>
          <div className="ag-gitlog-pane">
            {tab === 'stash' ? <StashPane /> : tab === 'worktree' ? <WorktreePane /> : tab === 'submodule' ? <SubmodulePane /> : <LfsPane />}
          </div>
        </div>
      ) : (
        // The history tab's three-column body (5.5): the branch tree you browse from,
        // the commits, and their details beside the tree. The former duplicate Git tab
        // rendered this same body — it was removed as redundant; the branch filter and
        // the tree share this one surface.
        <div
          className="ag-gitlog-body"
          style={{
            gridTemplateColumns: `${layout.branchColWidth}px var(--ag-splitter-size) minmax(0, 1fr) var(--ag-splitter-size) ${layout.detailsColWidth}px`,
          }}
        >
          <div className="ag-gitlog-pane">
            <BranchPane />
          </div>
          <ResizeHandle
            growsTowards="right"
            value={layout.branchColWidth}
            min={LAYOUT_BOUNDS.branchColWidth.min}
            max={LAYOUT_BOUNDS.branchColWidth.max}
            onChange={(value) => setLayout({ branchColWidth: value })}
            onReset={() => setLayout({ branchColWidth: DEFAULT_LAYOUT.branchColWidth })}
            label={t('log.branch')}
          />
          <div className="ag-gitlog-pane">
            <CommitListPane />
          </div>
          <ResizeHandle
            growsTowards="left"
            value={layout.detailsColWidth}
            min={LAYOUT_BOUNDS.detailsColWidth.min}
            max={LAYOUT_BOUNDS.detailsColWidth.max}
            onChange={(value) => setLayout({ detailsColWidth: value })}
            onReset={() => setLayout({ detailsColWidth: DEFAULT_LAYOUT.detailsColWidth })}
            label={t('log.commitDetails')}
          />
          <div className="ag-gitlog-pane">
            <CommitDetailsPane />
          </div>
        </div>
      )}
    </section>
  );
}
