import { useCallback, useEffect, useState } from 'react';
import { App as AntApp } from 'antd';
import { PauseCircleOutlined, PlusOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { api, isTauri, toApiError } from '../../api/commands';
import { isOpenTab, tabId, useAppStore } from '../../store/appStore';
import type { RepoTab } from '../../store/appStore';
import { useUiStore } from '../../store/uiStore';
import { copyTextSafe } from '../../lib/format';
import { guardedRepoClose } from '../../lib/editClose';
import { hasDraft, subscribeDrafts } from '../../lib/drafts';
import { item, openMenuForEvent, openMenuForAnchor, separator } from '../common/ContextMenu';
import { OpenRepoDialog } from '../common/OpenRepoDialog';
import { IconButton } from '../common/Ui';

/** Two-letter monogram for the repo tab avatar ("ai_terminal" → "AT"). */
function monogram(name: string): string {
  const parts = name.split(/[^A-Za-z0-9\u4e00-\u9fff]+/).filter(Boolean);
  if (parts.length >= 2) return (parts[0][0] + parts[1][0]).toUpperCase();
  return name.slice(0, 2).toUpperCase();
}

export function RepoTabStrip() {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const repos = useAppStore((state) => state.repos);
  const activeTabId = useAppStore((state) => state.activeTabId);
  const closedTabs = useAppStore((state) => state.closedTabs);
  // Engine answers, not local guesses: `active`/`suspended` here is what
  // `activate_tab` reported, so a badge cannot claim a watcher is stopped while the
  // engine is still scanning (4.7). A tab with no entry has never answered, and a
  // tab that has not answered shows nothing rather than a maybe.
  const tabStates = useAppStore((state) => state.tabStates);
  // The tab the user just clicked and whose snapshot is replaying. Its badge is
  // suppressed for the length of that request because the veil over the workspace
  // already says the same thing more loudly, and a pause glyph next to a
  // 「正在恢复」 panel reads as a contradiction.
  const restoring = useAppStore((state) => state.restoring);
  const activateTab = useAppStore((state) => state.activateTab);
  const closeTab = useAppStore((state) => state.closeTab);
  const retryTab = useAppStore((state) => state.retryTab);
  const removeTab = useAppStore((state) => state.removeTab);
  const reopenClosedTab = useAppStore((state) => state.reopenClosedTab);
  const [openRepoDialog, setOpenRepoDialog] = useState(false);
  const openDialog = useUiStore((state) => state.openDialog);
  // Draft markers follow the persistence layer, not the store: the 500ms flush and
  // the `pagehide` hook both write outside any action, so no store update
  // necessarily accompanies the change the marker has to reflect (2.13.3).
  const [, setDraftTick] = useState(0);

  useEffect(() => subscribeDrafts(() => setDraftTick((value) => value + 1)), []);

  // openRepository reports a failure only through welcomeError, which is rendered
  // exclusively on the Welcome screen -- invisible exactly when a tab strip (and
  // therefore a reopen) is on screen -- so the failure is toasted here.
  const reopen = useCallback(
    (path: string) => {
      void reopenClosedTab(path).then((opened) => {
        if (opened) return;
        const reason = useAppStore.getState().welcomeError ?? 'app.openFailed';
        message.error(t(reason, { defaultValue: t('app.openFailed') }));
      });
    },
    [message, reopenClosedTab, t],
  );

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey) || !event.shiftKey || event.key.toLowerCase() !== 't') return;
      event.preventDefault();
      // A silent no-op on an empty stack: "nothing to undo" is not an error.
      // The tab strip owns tab actions (2.12.2), so the binding lives here rather
      // than in the app-level key map; the store is read at event time to keep the
      // listener mounted once without a stale stack.
      const newest = useAppStore.getState().closedTabs[0];
      if (newest) reopen(newest.path);
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [reopen]);

  // 2.12.2 「Open in New Window」 / 「New Window」. The shell command builds the
  // window and parks the payload (main.rs / launch.rs `window_new`); the only
  // honest failures are the window cap and a webview build error, and both
  // arrive as engine errors with their own en/zh copy (error.window_limit,
  // error.window_open_failed) -- interpolated with `context` exactly like the
  // CLI launch-error notice in App.tsx. Outside Tauri the menu item is disabled
  // instead, so this catch never runs on the web build.
  const openNewWindow = useCallback(
    (path?: string) => {
      api.windowNew(path).catch((error: unknown) => {
        const apiError = toApiError(error);
        const key = apiError.messageKey || apiError.code;
        message.error(t(key, { defaultValue: key, context: apiError.context }));
      });
    },
    [message, t],
  );

  /**
   * Ask the close guard before a strip lane destroys engine sessions (`appStore.closeTab`
   * awaits `api.repoClose`, so every close here is a repository close: DESIGN.md 2.3
   * row ⑨ turns each into a data-loss path when a diff tab of the repository holds text
   * the disk does not have). Every lane hands over ALL the tabs it destroys -- the bulk
   * ones several sessions at once -- because a refusal aimed at one repository would send
   * the user to close the tabs of one they did not put at risk, which is exactly what
   * `CloseTargets.scopeRepos` in lib/editGuard exists to prevent. An invalid tab
   * contributes nothing: `repoId` is null, so it has no session and cannot hold an
   * editor, and dropping the nulls keeps the refusal honest. The sweep stays
   * all-or-nothing -- a partial close would be its own lie (lib/editClose).
   */
  const guardedRepoSweep = (request: 'repo-close' | 'repo-others', scopeRepos: readonly RepoTab[]) =>
    guardedRepoClose({
      request,
      scopeRepos: scopeRepos.map((entry) => (isOpenTab(entry) ? entry.repoId : null)).filter((repoId): repoId is string => repoId !== null),
      notify: message,
      translate: t,
    });

  const tabMenu = (id: string) => {
    const repo = repos.find((entry) => tabId(entry) === id);
    if (!repo) return [];
    const index = repos.findIndex((entry) => tabId(entry) === id);
    const open = isOpenTab(repo);
    return [
      // An invalid tab is already an error card (5.10), so the menu starts with that
      // card's two actions instead of repository actions that cannot run without a
      // session.
      ...(open
        ? []
        : [
            item({
              id: 'retry',
              label: t('shell.retryOpen'),
              disabled: repo.loading,
              onSelect: () => void retryTab(id),
            }),
            item({ id: 'remove', label: t('shell.removeTab'), onSelect: () => removeTab(id) }),
            separator(),
          ]),
      // Spec order (2.12.2 仓库标签): session-free row actions first, then the
      // close group, then the cross-session undo entry. One separator per group.
      item({
        id: 'new-window',
        label: t('shell.openInNewWindow'),
        // A new window is a shell capability; the web build has no windows.
        disabled: !isTauri(),
        hint: !isTauri() ? t('app.tauriOnlyAction') : undefined,
        // Works on a not-yet-open tab too: the payload parks as an
        // OpenPathNewWindow request and the new window runs it through the same
        // open flow a click on the row would (2.13.4), so no live session needed.
        onSelect: () => openNewWindow(repo.path),
      }),
      item({
        id: 'copy-path',
        label: t('shell.copyRepoPath'),
        onSelect: () => void copyTextSafe(repo.path),
      }),
      item({
        id: 'reveal',
        label: t('shell.revealRepo'),
        // Reveal here goes through the session (the engine resolves the working
        // tree root); a tab that never opened has no root to ask. Welcome's
        // recents rows use the session-free `path_reveal` instead.
        disabled: !isTauri() || !open,
        hint: !isTauri() ? t('app.tauriOnlyAction') : undefined,
        onSelect: () => open && void api.repoReveal(repo.repoId, repo.root),
      }),
      separator(),
      item({
        id: 'close',
        label: t('shell.closeTab'),
        shortcut: 'Ctrl+W',
        onSelect: () => {
          if (guardedRepoSweep('repo-close', [repo])) void closeTab(id);
        },
      }),
      item({
        id: 'close-others',
        label: t('shell.closeOthers'),
        disabled: repos.length <= 1,
        onSelect: () => {
          // Refused means refused *entirely*: no partial sweep, and no activation
          // either -- the click asked for a sweep that did not happen, and quietly
          // switching tabs from a refused action would be its own small lie.
          if (!guardedRepoSweep('repo-others', repos.filter((entry) => tabId(entry) !== id))) return;
          for (const entry of repos) if (tabId(entry) !== id) void closeTab(tabId(entry));
          // Awaiting would serialise a tab switch behind the snapshot replay of a
          // parked repository, and the menu must close the moment it is clicked.
          void activateTab(id);
        },
      }),
      item({
        id: 'close-right',
        label: t('shell.closeToRight'),
        disabled: index === repos.length - 1,
        onSelect: () => {
          const swept = repos.slice(index + 1);
          // Same sweep rule as 「Close Other Tabs」; `repo-others` is the honest
          // lane name -- what goes is a subset of "the other repositories", and
          // every repository request answers the same way (lib/editGuard).
          if (!guardedRepoSweep('repo-others', swept)) return;
          for (const entry of swept) void closeTab(tabId(entry));
          void activateTab(id);
        },
      }),
      separator(),
      // Submenu rather than one flat row because several closes can be pending
      // and the row must say which tab each entry brings back (2.12.2). Newest
      // first, matching Ctrl+Shift+T: the most recent close is the one an
      // accidental click-away wants back, and a scan of the list runs backwards
      // in time from the top.
      item({
        id: 'reopen-closed',
        label: t('shell.reopenClosedTab'),
        shortcut: 'Ctrl+Shift+T',
        disabled: closedTabs.length === 0,
        hint: closedTabs.length === 0 ? t('shell.noClosedTabs') : undefined,
        children: closedTabs.map((tab) =>
          item({
            id: `reopen-${tab.path}`,
            // Label = the tab name (what the user saw). The full path goes in
            // `hint`: the menu renderer maps it to the row's `title` attribute,
            // which is the only hover surface it offers for enabled rows -- two
            // repos can share a directory name and the path tells them apart.
            label: tab.name,
            hint: tab.path,
            onSelect: () => reopen(tab.path),
          }),
        ),
      }),
    ];
  };

  const plusMenu = () => {
    // 2.12.2 标签条空白: Open Repository… / Clone Repository… / New Window /
    // Settings. 「New Window」 parks no payload (Launch::NoTarget), so the window
    // restores its session like a cold start -- the blank-window reading of the
    // item; a specific repository goes through the tab menu's Open in New Window.
    // Settings matches the title-bar gear (TitleBar) rather than a second key.
    return [
      item({ id: 'open', label: t('app.openRepository'), onSelect: () => setOpenRepoDialog(true) }),
      item({ id: 'clone', label: t('clone.title'), onSelect: () => openDialog({ kind: 'clone' }) }),
      // 2.10.4: a folder that is not a repository yet becomes one from the same
      // menu that opens and clones them -- the three ways to get a repository are
      // one decision ("where is my code?") and belong side by side.
      item({ id: 'init', label: t('app.initRepository'), onSelect: () => openDialog({ kind: 'initRepo' }) }),
      separator(),
      item({
        id: 'new-window',
        label: t('shell.newWindow'),
        disabled: !isTauri(),
        hint: !isTauri() ? t('app.tauriOnlyAction') : undefined,
        onSelect: () => openNewWindow(),
      }),
      item({ id: 'settings', label: t('shell.settings'), onSelect: () => openDialog({ kind: 'settings' }) }),
    ];
  };

  return (
    <div className="ag-tabstrip" role="tablist" aria-label={t('shell.openRepository')}>
      <div className="ag-tabstrip-tabs">
        {repos.map((repo) => {
          const id = tabId(repo);
          const active = id === activeTabId;
          const open = isOpenTab(repo);
          // A restored tab that has not answered yet reads as loading, and one that
          // answered with a refusal as invalid; an open tab is still "loading" if
          // its first snapshot has not arrived, so its rows cannot be empty by
          // accident. The class decides the avatar treatment and the tooltip.
          const loading = repo.loading || (open && repo.snapshot === null);
          const invalid = !open && !loading;
          // 2.13.3 标签上显示「有草稿」标记. A tab that never opened has no draft
          // entry to read -- its repository id is unknown -- so the marker is
          // skipped rather than guessed at from the path.
          const draft = open && hasDraft(repo.repoId);
          // 4.7 挂起. Only an open tab can be parked, and the badge follows the
          // engine's word rather than the selection so a tab left behind by a
          // failed wake is still marked.
          const suspended = open && tabStates[repo.repoId] === 'suspended' && repo.repoId !== restoring;
          // One `title` per fact the tab is asserting, in the order the eye meets
          // them: the path identifies, then the states qualify. A single ternary
          // chain cannot express "parked and holding a draft", and both are
          // reachable -- parking keeps the draft store untouched by design.
          const title = [
            repo.path,
            ...(invalid ? [t('shell.invalidHint')] : []),
            ...(suspended ? [t('shell.suspendedHint')] : []),
            ...(draft ? [t('shell.draftHint')] : []),
          ].join('\n');
          return (
            <div
              key={id}
              role="tab"
              aria-selected={active}
              className={[
                'ag-repo-tab',
                active ? 'is-active' : '',
                invalid ? 'is-invalid' : '',
                loading ? 'is-loading' : '',
                suspended ? 'is-suspended' : '',
                draft ? 'has-draft' : '',
              ]
                .filter(Boolean)
                .join(' ')}
              title={title}
              onClick={() => void activateTab(id)}
              onContextMenu={(event) => openMenuForEvent(event, tabMenu(id))}
              onAuxClick={(event) => {
                // The middle-click is the fastest way in the whole app to lose a tab
                // without looking at it, which is precisely the case row ⑨ guards: the
                // engine session behind this tab may hold a diff tab with unsaved text.
                if (event.button === 1 && guardedRepoSweep('repo-close', [repo])) void closeTab(id);
              }}
            >
              <span className={`ag-tab-avatar ${invalid ? 'is-invalid' : ''}`} aria-hidden="true">
                {monogram(repo.name)}
              </span>
              <span className="ag-tab-name">{repo.name}</span>
              {suspended ? (
                // `aria-label` carries the meaning because the glyph is the only
                // node: a screen reader must not announce a bare icon, and the
                // `title` already holds the path plus the other states.
                <span
                  className="ag-tab-suspended"
                  title={t('shell.suspendedHint')}
                  aria-label={t('shell.suspendedHint')}
                >
                  <PauseCircleOutlined />
                </span>
              ) : null}
              {draft ? (
                <span
                  className="ag-tab-draft"
                  title={t('shell.draftHint')}
                  aria-label={t('shell.draftHint')}
                />
              ) : null}
              <button
                type="button"
                className="ag-tab-close"
                aria-label={t('shell.closeTab')}
                title={t('shell.closeTab')}
                onClick={(event) => {
                  event.stopPropagation();
                  // Stays on this lane even though it sits on a tab that may also be
                  // middle-clicked: the ✕ is a deliberate aim at one named repository,
                  // and a refusal must not be confused with the accidental close the
                  // middle-click guard above exists for (both ask the same question --
                  // lib/editGuard just records which widget asked).
                  if (guardedRepoSweep('repo-close', [repo])) void closeTab(id);
                }}
              >
                ×
              </button>
            </div>
          );
        })}
      </div>
      <div className="ag-tabstrip-actions">
        <IconButton
          title={t('app.openRepository')}
          icon={<PlusOutlined />}
          onClick={(event) => {
            openMenuForAnchor(event.currentTarget, plusMenu());
          }}
        />
      </div>
      <OpenRepoDialog open={openRepoDialog} onClose={() => setOpenRepoDialog(false)} />
    </div>
  );
}
