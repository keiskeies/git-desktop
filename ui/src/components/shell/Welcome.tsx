import { useEffect, useMemo, useState } from 'react';
import { App as AntApp, Button } from 'antd';
import { BranchesOutlined, CloudDownloadOutlined, CompassOutlined, FolderAddOutlined, FolderOpenOutlined, HistoryOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { api, isTauri, toApiError } from '../../api/commands';
import { useAppStore } from '../../store/appStore';
import { useOpenStore } from '../../store/openStore';
import { useUiStore } from '../../store/uiStore';
import { useTourStore } from '../../store/tourStore';
import { openMenuForEvent, item, separator } from '../common/ContextMenu';
import { copyTextSafe } from '../../lib/format';
import { decideGitGuidance, gitNeedsGuidance, type GitGuidance } from '../../lib/gitGuidance';
import { hostPlatform } from '../../lib/platform';
import { useTauriFolderDrop } from '../../lib/tauriDrop';
import { OpenRepoDialog } from '../common/OpenRepoDialog';
import { CloneDialog } from '../clone/CloneDialog';

export function Welcome() {
  const { t } = useTranslation();
  // Welcome mounts inside `AntApp` (App.tsx), so failures that no other surface
  // already explains can be toasted like everywhere else in the shell.
  const { message } = AntApp.useApp();
  const recent = useAppStore((state) => state.recent);
  const removeRecent = useAppStore((state) => state.removeRecent);
  // Same open flow as the drop and the CLI (2.13.4): a stale recent entry or a
  // folder dropped on Welcome gets the same chooser/error treatment as every
  // other entry point, instead of the old silent `openRepository` failure.
  const openPath = useOpenStore((state) => state.openPath);
  const openDialog = useUiStore((state) => state.openDialog);
  const [dialogOpen, setDialogOpen] = useState(false);
  const [cloneOpen, setCloneOpen] = useState(false);

  const openFolder = useMemo(() => (path: string) => void openPath(path), [openPath]);
  const dragging = useTauriFolderDrop(openFolder);

  // 2.13.2-1: detect Git once on entry and, if it is missing/too old/broken,
  // say so above the actions — without disabling them (a wrong gitPath in
  // Settings stays a working path, so blocking Open/Clone would seal off the
  // route the banner itself points at). The decision logic lives in the pure
  // gitGuidance module; the probe is one-shot by design (no polling, no timer)
  // and the engine caches `git --version` per executable, so re-entry is cheap.
  const [gitGuide, setGitGuide] = useState<GitGuidance | null>(null);
  useEffect(() => {
    if (!isTauri()) return;
    let cancelled = false;
    void (async () => {
      try {
        const probe = await api.gitProbe();
        if (cancelled || !gitNeedsGuidance(probe)) return;
        // The WSL note is required exactly when git is missing, so capabilities
        // is fetched even on the error arm: with no executable, capabilities()
        // answers from wsl.exe and never spawns git (core adapters/cli.rs
        // config_scope short-circuits on the failed spawn), and only wslDistro
        // is read. Non-Windows hosts skip the call entirely.
        const windows = hostPlatform() === 'windows';
        const distro = windows ? ((await api.gitCapabilities()).wslDistro ?? null) : null;
        if (cancelled) return;
        setGitGuide(decideGitGuidance({ probe, windows, wslDistro: distro }));
      } catch {
        // A probe call that never answered says nothing about git: no toast, no
        // banner (the design bans claiming "Git is missing" from a transport
        // failure, and a toast would say this twice once the probe does answer).
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  /* 2.13.5 「界面导览」: first run starts on step one, unprompted. Deferred a beat so
     the welcome card paints first — a tour that spotlights a still-empty window points
     at nothing (the same rule that drops steps whose anchor is missing) — and guarded
     by `seen`, which is written by dismiss as well as finish: a user who closed the
     tour once is not asked again, only offered the door back (「关闭不是承诺」 cuts both
     ways). */
  useEffect(() => {
    if (useTourStore.getState().seen) return;
    const timer = setTimeout(() => {
      const tour = useTourStore.getState();
      if (!tour.seen && !tour.active) tour.open(0);
    }, 700);
    return () => clearTimeout(timer);
  }, []);

  // Toasts a rejection carrying engine error copy (error.window_*,
  // error.invalid_path); `context` is the engine's unlocalisable detail and the
  // en/zh copies interpolate it -- same contract as the launch-error notice.
  const toastError = useMemo(
    () => (error: unknown) => {
      const apiError = toApiError(error);
      const key = apiError.messageKey || apiError.code;
      message.error(t(key, { defaultValue: key, context: apiError.context }));
    },
    [message, t],
  );

  // 2.12.2 欢迎页最近仓库 menu, spec order (Open / Open in New Window / Update /
  // Reveal / Copy Path | Remove from Recents). Every row action runs without a
  // session: the engines behind them take an absolute path (window_new parks an
  // OpenPathNewWindow request, path_reveal validates and hands the path to the
  // file manager), which is all a recents row has.
  const recentsMenu = (path: string) => [
    // The row names the repository already, so the action label is the spec's
    // bare 「Open」; the plus-menu item that opens a *dialog* keeps 「Open
    // Repository…」 (2.12.2).
    item({ id: 'open', label: t('app.openRecent'), onSelect: () => void openPath(path) }),
    item({
      id: 'open-new-window',
      label: t('shell.openInNewWindow'),
      disabled: !isTauri(),
      hint: !isTauri() ? t('app.tauriOnlyAction') : undefined,
      onSelect: () => api.windowNew(path).catch(toastError),
    }),
    item({
      id: 'update',
      label: t('shell.update'),
      // Update needs a live session (the Update dialog resolves remote, branch
      // and the configured pull strategy through the repository). The honest
      // reading of the row is "update *this* repository", so the action opens it
      // first -- the same flow as clicking the row -- and opens the established
      // Update dialog once the repository is the active tab. A non-'opened'
      // outcome (chooser, error, dismissed) stops there: the open flow already
      // shows what stopped it, and guessing a merge/rebase strategy to dispatch
      // a raw pull would invent a decision the Update dialog exists to ask.
      onSelect: () =>
        void openPath(path).then((outcome) => {
          if (outcome === 'opened') openDialog({ kind: 'update' });
        }),
    }),
    item({
      id: 'reveal',
      label: t('shell.revealRepo'),
      // Session-free reveal (main.rs `path_reveal`): read-only, and the path is
      // the one the row already shows. A stale entry -- folder gone since it was
      // recorded -- answers with the engine's invalid-path copy.
      disabled: !isTauri(),
      hint: !isTauri() ? t('app.tauriOnlyAction') : undefined,
      onSelect: () => api.pathReveal(path).catch(toastError),
    }),
    item({ id: 'copy', label: t('context.copyPath'), onSelect: () => void copyTextSafe(path) }),
    separator(),
    item({ id: 'remove', label: t('app.removeRecent'), danger: true, onSelect: () => removeRecent(path) }),
  ];

  return (
    <div className={`ag-welcome ${dragging ? 'is-dragging' : ''}`}>
      <div className="ag-welcome-card">
        <div className="ag-welcome-brand">
          <BranchesOutlined />
          <span>{t('app.name')}</span>
        </div>
        <h1>{t('app.welcomeTitle')}</h1>
        <p className="ag-welcome-sub">{t('app.welcomeSubtitle')}</p>

        {!isTauri() ? (
          <div className="ag-tauri-banner">
            <strong>{t('app.runOutsideTauri')}</strong>
            <span>{t('app.runOutsideHint')}</span>
          </div>
        ) : null}

        {/* 2.13.2-1 guidance banner: the same in-card banner shape as the
            run-outside-Tauri notice above (the repo's banner idiom, per
            TrustBanner/ConflictBanner class naming — icon/text/actions); reuses
            the card's existing styled class instead of a new unstyled one.
            role=alert mirrors both banners. */}
        {gitGuide ? (
          <div className="ag-tauri-banner" role="alert">
            <strong>{t(gitGuide.titleKey)}</strong>
            <span>{t(gitGuide.bodyKey, gitGuide.bodyArgs)}</span>
            <span>{gitGuide.version ? t('app.gitGuide.versionLine', { version: gitGuide.version }) : t('app.gitGuide.versionUnknown')}</span>
            {gitGuide.wslDistro ? <span>{t('app.gitGuide.wslNote', { distro: gitGuide.wslDistro })}</span> : null}
            <Button size="small" style={{ alignSelf: 'flex-start' }} onClick={() => openDialog({ kind: 'settings', section: 'git' })}>
              {t('app.gitGuide.openSettings')}
            </Button>
          </div>
        ) : null}

        <Button type="primary" size="large" icon={<FolderOpenOutlined />} onClick={() => setDialogOpen(true)} block>
          {t('app.openRepository')}
        </Button>
        <Button size="large" icon={<CloudDownloadOutlined />} onClick={() => setCloneOpen(true)} block>
          {t('clone.title')}
        </Button>
        {/* 2.10.4: the folder that failed to open (or was never a repo) is one
            `git init` away from being a repository, so the empty state offers the
            fix next to the two ways in. Through the shared dialog slot rather than
            a local instance: the palette and the tab-strip menu run the same one
            handler, and a second mount would be a second copy to keep in sync. */}
        <Button size="large" icon={<FolderAddOutlined />} onClick={() => openDialog({ kind: 'initRepo' })} block>
          {t('app.initRepository')}
        </Button>

        {/* 2.13.5 「界面导览」: the tour's other door. 2.13.2 says a user who skipped
            it should be able to come back 「之后可从设置页重新进入」, and settings is a
            journey for someone who has not opened a repository yet — this window *is*
            the thing the tour explains, so the way back is on its face. */}
        <Button
          className="ag-welcome-tour"
          icon={<CompassOutlined />}
          onClick={() => useTourStore.getState().open(0)}
          size="large"
          type="text"
        >
          {t('tour.launch')}
        </Button>

        <div className="ag-recent">
          <div className="ag-recent-title">
            <HistoryOutlined />
            <span>{t('app.recent')}</span>
          </div>
          {recent.length === 0 ? (
            <div className="ag-recent-empty">{t('app.noRecent')}</div>
          ) : (
            <ul className="ag-recent-list">
              {recent.map((entry) => (
                <li key={entry.path}>
                  <button
                    type="button"
                    className="ag-recent-item"
                    title={entry.path}
                    onClick={() => void openPath(entry.path)}
                    onContextMenu={(event) => openMenuForEvent(event, recentsMenu(entry.path))}
                  >
                    <span className="ag-recent-name">{entry.name}</span>
                    <span className="ag-recent-path">{entry.path}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>

        <div className="ag-welcome-hint">{t('app.dropHint')}</div>
      </div>
      <OpenRepoDialog open={dialogOpen} onClose={() => setDialogOpen(false)} />
      <CloneDialog open={cloneOpen} onClose={() => setCloneOpen(false)} />
    </div>
  );
}
