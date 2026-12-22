import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { App as AntApp, Button, ConfigProvider, Spin } from 'antd';
import { useTranslation } from 'react-i18next';
import { buildAntdTheme } from './theme/antdTheme';
import { selectActiveRepo, selectActiveTab, tabId, useAppStore } from './store/appStore';
import { languageMeta } from './i18n/languageMeta';
import { useLogStore } from './store/logStore';
import { useDiffStore } from './store/diffStore';
import { useJobsStore } from './store/jobsStore';
import { useOpsStore } from './store/opsStore';
import { useIdentityStore } from './store/identityStore';
import { useSettingsStore } from './store/settingsStore';
import { useUiStore } from './store/uiStore';
import { useWatchStore } from './store/watchStore';
import { api, shellEvents } from './api/commands';
import { offerCredentialLogin, offerCredentialLoginForFailed } from './lib/authOps';
import { messageKeyOf, refreshRepoState } from './lib/repoOps';
import { offerRecovery } from './lib/recoveryOps';
import { guardedClose, guardedRepoClose } from './lib/editClose';
import { installLaunchRequests } from './lib/launchRequests';
import {
  acceptDetachedTarget,
  isDetachedPaneWindow,
  useDetachPaneState,
  useDetachWindowStore,
} from './lib/diffDetach';
import { reportFetch } from './lib/fetchOps';
import { applyUiScale } from './lib/scale';
import { applyFontSize } from './lib/fontSize';
import { baseName } from './lib/format';
import { applyHighContrastAttr, resolveContrast } from './lib/contrast';
import { hasScalarOverride, repositoryOverrides } from './lib/settingsScope';
import { DEFAULT_LAYOUT, LAYOUT_BOUNDS, UI_SCALE_MAX, UI_SCALE_MIN } from './store/appStore';
import { RepoTabStrip } from './components/shell/RepoTabStrip';
import { TitleBar } from './components/shell/TitleBar';
import { StatusBar } from './components/shell/StatusBar';
import { SpotlightTour } from './components/shell/SpotlightTour';
import { Welcome } from './components/shell/Welcome';
import { CommandPalette } from './components/shell/CommandPalette';
import { ShortcutsDialog } from './components/shell/ShortcutsDialog';
import { matchShortcut } from './lib/shortcuts';
import { detachedRefusalFor } from './lib/commandRegistry';
import { ConflictBanner } from './components/shell/ConflictBanner';
import { TrustBanner } from './components/shell/TrustBanner';
import { SettingsDocumentBanner, settingsBannerReason } from './components/shell/SettingsDocumentBanner';
import { UndoToast } from './components/shell/UndoToast';
import { UpdateNotice } from './components/shell/UpdateNotice';
import { installUpdateBridge } from './lib/appUpdate';
import { trustBannerVisible, useTrustStore } from './store/trustStore';
import { DialogHost } from './components/shell/DialogHost';
import { OpenRepoDialog } from './components/common/OpenRepoDialog';
import { OpenFlowHost } from './components/open/OpenFlowHost';
import { useOpenStore } from './store/openStore';
import { folderDropClaimed } from './lib/tauriDrop';
import { ResizeHandle } from './components/common/ResizeHandle';
import { ContextMenuHost } from './components/common/ContextMenu';
import { InputEditMenuHost } from './components/common/InputEditMenuHost';
import { CommitPanel } from './components/commit/CommitPanel';
import { DiffArea } from './components/diff/DiffArea';
import { GitLogWindow } from './components/log/GitLogWindow';
import { UiCrashBoundary } from './components/error/UiCrashBoundary';

/**
 * One zoom press = 10 percentage points (4.9: Ctrl+= / Ctrl+- / Ctrl+0, 80%-200%).
 * Additive, not multiplicative: the settings dialogs' own 界面缩放 InputNumber uses
 * step 10, so a press lands exactly where the dialog can also set the value, the
 * steps stay whole percents (a multiplicative ladder lands on 88% / 109.2%), and
 * reset is reachable from either extreme in at most 12 presses. The step chosen
 * against the 13px baseline is a 1.3px text change -- clearly perceptible, one full
 * decipixel class of difference.
 */
const ZOOM_STEP_PERCENT = 10;

/** Ctrl+zoom target: the current effective scale one step up or down, whole percents. */
function zoomStep(scale: number, direction: 1 | -1): number {
  const percent = Math.round(scale * 100) + direction * ZOOM_STEP_PERCENT;
  return clampZoomPercent(Math.round(percent)) / 100;
}

function clampZoomPercent(percent: number): number {
  return Math.min(UI_SCALE_MAX * 100, Math.max(UI_SCALE_MIN * 100, percent));
}

/**
 * Closes a detached Diff pane window (缺口二).
 *
 * `close()` runs the OS close — which is where an unsaved editor's `beforeunload`
 * would get its say — and is the right call while the primary window is still up.
 * `destroy()` is the fallback for the last window: with `close()` a lone webview
 * could leave the process alive with nothing on screen (Tauri only exits when its
 * last window closes *and* nothing keeps the loop), so when the detached pane is the
 * only window left it is torn down outright. Dynamic-imported so a browser preview
 * never touches the bridge — the same reason the drag-drop handler imports lazily.
 */
async function closeDetachedWindow(): Promise<void> {
  const { getCurrentWindow, getAllWindows } = await import('@tauri-apps/api/window');
  const windows = await getAllWindows();
  const self = getCurrentWindow();
  if (windows.length > 1) await self.close();
  else await self.destroy();
}

function useSystemDark(): boolean {
  const [dark, setDark] = useState(() =>
    typeof window !== 'undefined' ? window.matchMedia('(prefers-color-scheme: dark)').matches : true,
  );
  useEffect(() => {
    const media = window.matchMedia('(prefers-color-scheme: dark)');
    const listener = (event: MediaQueryListEvent) => setDark(event.matches);
    media.addEventListener('change', listener);
    return () => media.removeEventListener('change', listener);
  }, []);
  return dark;
}

/**
 * 同 useSystemDark：`prefers-contrast: more` 是高对比档 `system` 的**取值来源**
 * （O6 / DESIGN.md 11）。档位本身是引擎真相（settings.json 的
 * `appearance.contrast`），这里只提供系统偏好那一路，且随系统设置实时跟随。
 */
function usePrefersContrast(): boolean {
  const [prefers, setPrefers] = useState(() =>
    typeof window !== 'undefined' ? window.matchMedia('(prefers-contrast: more)').matches : false,
  );
  useEffect(() => {
    const media = window.matchMedia('(prefers-contrast: more)');
    const listener = (event: MediaQueryListEvent) => setPrefers(event.matches);
    media.addEventListener('change', listener);
    return () => media.removeEventListener('change', listener);
  }, []);
  return prefers;
}

export function App() {
  const themeMode = useAppStore((state) => state.themeMode);
  const language = useAppStore((state) => state.language);
  const density = useAppStore((state) => state.density);
  const uiScale = useAppStore((state) => state.uiScale);
  const fontSize = useAppStore((state) => state.fontSize);
  // Engine-held stance (settings.json) once applyAppearance has run; before that
  // it is the appStore bootstrap value read from the ai-git.contrast pre-paint
  // cache, so the first painted frame matches main.tsx. The stance — not the
  // resolved switch — is what the store holds, which is what lets an explicit
  // `standard` beat an OS `prefers-contrast: more` on the very next frame.
  const contrastMode = useAppStore((state) => state.contrastMode);
  const systemDark = useSystemDark();
  const prefersContrast = usePrefersContrast();
  const dark = themeMode === 'dark' || (themeMode === 'system' && systemDark);
  const highContrast = resolveContrast(contrastMode, prefersContrast);
  const themeConfig = useMemo(
    () => buildAntdTheme(dark, density, fontSize, highContrast),
    [dark, density, fontSize, highContrast],
  );

  useEffect(() => {
    document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  }, [dark]);

  useEffect(() => {
    // Off removes the attribute (see lib/contrast): the default cascade stays
    // the single documented state; `="high"` is the only value tokens.css keys.
    applyHighContrastAttr(document.documentElement, highContrast);
  }, [highContrast]);

  useEffect(() => {
    document.documentElement.dataset.density = density;
  }, [density]);

  useEffect(() => {
    document.documentElement.lang = language;
  }, [language]);

  useEffect(() => {
    applyUiScale(uiScale);
  }, [uiScale]);

  useEffect(() => {
    applyFontSize(fontSize);
  }, [fontSize]);

  useEffect(() => {
    // settings.json is the source of truth for appearance (2.13.1).
    void useSettingsStore.getState().load();
  }, []);

  // Software updates (DESIGN.md 4.11): one listener for the `update-progress`
  // event and one silent startup check, both outside any panel so a download
  // keeps reporting while Settings is closed. The policy is re-read when the
  // check fires — see `installUpdateBridge` for why a captured value is wrong.
  useEffect(() => {
    return installUpdateBridge(() => {
      const state = useSettingsStore.getState();
      return { settingsLoaded: state.loaded, check: state.settings.softwareUpdate.check };
    });
  }, []);

  return (
    <ConfigProvider theme={themeConfig} locale={languageMeta(language)?.antd}>
      <AntApp>
        <Shell />
        {/* One instance for every surface: the listener lives on `document`, so it
            covers the welcome screen, the workspace and the modals — which render
            through React portals and would each need their own host otherwise.
            Inside `AntApp` because its toast API is the one the rest of the shell
            uses (2.12.1 失败有反馈). */}
        <InputEditMenuHost />
      </AntApp>
    </ConfigProvider>
  );
}

function Shell() {
  const { t } = useTranslation();
  // Reachable here because `App` wraps `Shell` in AntD's `AntApp` provider — which is why
  // the fetch handler lives in this component rather than in a plain hook module.
  // `modal` and `message` beyond the two this component already used: the `close-innermost`
  // chord is a close lane like the ten others (DESIGN.md 2.3 row ⑨), so it drives the
  // discard dialog through `modal` and reports a repository refusal through `message`
  // (lib/editClose).
  const { message, notification, modal } = AntApp.useApp();
  const activeTab = useAppStore((state) => selectActiveTab(state));
  const repo = useAppStore((state) => selectActiveRepo(state));
  const restored = useAppStore((state) => state.restored);
  const activeRepoId = useAppStore((state) => state.activeRepoId);
  // The tab whose parked snapshot is replaying (4.7). Compared against
  // `activeRepoId` rather than used raw: the veil belongs to the visible
  // workspace, so a restore that the user navigated away from must not veil the
  // repository they switched to.
  const restoring = useAppStore((state) => state.restoring);
  const restoreSession = useAppStore((state) => state.restoreSession);
  const refreshActive = useAppStore((state) => state.refreshActive);
  const layout = useAppStore((state) => state.layout);
  const setLayout = useAppStore((state) => state.setLayout);
  const setLogTab = useLogStore((state) => state.setTab);
  const closeDiff = useDiffStore((state) => state.closeTab);
  const opsState = useOpsStore((state) => (activeRepoId ? state.states[activeRepoId] ?? null : null));
  const trustReport = useTrustStore((state) => (activeRepoId ? state.reports[activeRepoId] ?? null : null));
  const trustDismissed = useTrustStore((state) => (activeRepoId ? state.dismissed[activeRepoId] ?? false : false));
  const settingsLoaded = useSettingsStore((state) => state.loaded);
  const settingsError = useSettingsStore((state) => state.error);
  const settingsBannerDismissedFor = useSettingsStore((state) => state.bannerDismissedFor);
  // 缺口二. The detached pane's own content and its one stored bit. Both are read
  // unconditionally (hooks cannot be conditional) and cost nothing in a normal
  // window: the store stays empty there because `launchRequests` routes the payload
  // to `openRepository` instead, and `useDetachPaneState` answers `ready` from the
  // same stores the workspace already subscribes to.
  const detachedPane = isDetachedPaneWindow();
  const detachState = useDetachPaneState();
  const detachRequest = useDetachWindowStore((state) => state.detach);
  const retryDetach = useDetachWindowStore((state) => state.retry);

  const [paletteOpen, setPaletteOpen] = useState(false);
  const [openDialog, setOpenDialog] = useState(false);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const opTimer = useRef<number | null>(null);
  // The keydown hub needs "is an overlay on screen right now?" to guard the
  // printable `?` binding (lib/shortcuts). The store-held overlays it reads at
  // event time; these three live in App-local state, so a ref written every
  // render gives the handler the current value without re-arming the listener
  // on every overlay toggle — the same reason Ctrl+W reads the stores directly.
  const localOverlayRef = useRef(false);
  localOverlayRef.current = paletteOpen || openDialog || shortcutsOpen;
  // Identity-stable on purpose: the palette keeps `onRequestOpen` in its
  // executor-memo deps, so an inline arrow here would rebuild all 44 commands
  // on every App render for a function that only closes over a setState.
  const openPalette = useCallback(() => setPaletteOpen(true), []);

  useEffect(() => {
    const unsubscribe = shellEvents.subscribe((event) => {
      const state = useAppStore.getState();
      if (event.type === 'snapshot') {
        // A `snapshot` event is a notice, not a payload (DESIGN.md 4.10 「事件只带
        // oid / 路径，UI 按需拉取」): it patches head and counters and asks the pull
        // coordinator for the rows. The rows themselves land through
        // `applySnapshot`, which the coordinator calls.
        state.applyNotice(event);
        // Coalesce operation-state probes when the watcher bursts (4.4).
        //
        // Driven off the notice rather than off the rows: which operation is in
        // progress is a property of the state change the notice announces, and it
        // changes at the same instant. Waiting for the pull would delay the CHANGELOG
        // / rebase banners by a framed fetch, and for a tab whose rows the shell
        // already holds at that generation — where the coordinator correctly skips
        // the fetch — it would never run at all.
        if (opTimer.current !== null) window.clearTimeout(opTimer.current);
        opTimer.current = window.setTimeout(() => {
          opTimer.current = null;
          void useOpsStore.getState().refresh(event.repoId);
        }, 250);
      } else if (event.type === 'jobProgress') {
        useJobsStore.getState().applyJob(event);
      } else if (event.type === 'watchChanged') {
        useWatchStore.getState().apply(event);
      } else if (event.type === 'tabChanged') {
        // Engine-side truth about one tab: parked, woken, or closed by the LRU cap.
        // It arrives for tabs the user is not looking at, which is why the event hub
        // does not filter it by the active tab.
        state.applyTabState(event);
      }
    });
    return () => {
      unsubscribe();
      if (opTimer.current !== null) window.clearTimeout(opTimer.current);
    };
  }, []);

  useEffect(() => {
    if (!activeRepoId) return;
    void useOpsStore.getState().refresh(activeRepoId);
    // So is how the repository is being watched. The open answer and the pushed
    // transitions cover this window's own tabs, but a repository another window
    // opened has only ever been *emitted* — and a push cannot reach a subscriber
    // that did not exist yet, so the indicator for it has to be asked for
    // (DESIGN.md 4.4 降级提示 / 4.12.3 事件与查询双通道).
    void useWatchStore.getState().refresh(activeRepoId);
    // Trust is audited once per activation (2.13.2).
    void useTrustStore.getState().refresh(activeRepoId);
    // So is the commit identity: it is read from the repository's own config
    // layers, so the Log's `User ▸ me` and the identity wizard must not carry the
    // previous repository's answer (DESIGN.md 5.5).
    void useIdentityStore.getState().load(activeRepoId);
    // And so are the change rows. This is the wake half of 4.7
    // 「切回标签：先渲染快照再后台刷新」: the tab the user landed on already shows the
    // rows it last painted, and this pull is the background refresh behind them.
    //
    // Asked unconditionally, on every activation, for one reason: the shell cannot
    // tell whether the rows it holds are still the engine's. A parked session
    // releases its change cache, a live one keeps it, and nothing visible in the
    // shell distinguishes them — `tabStates` is what the engine last *chose* to
    // report, and an LRU eviction or a pin change can move it after this render.
    // The engine can: `RepoSession::fetch_snapshot` answers a warm session from the
    // cached rows, so for a tab that never parked this costs a clone and one framed
    // message with no git spawn at all, and only a released session pays for the
    // single real scan the tab needs.
    //
    // One call site rather than one per activation gesture: activation reaches this
    // effect whether it came from a tab click, session restore, or the neighbour
    // selection after a close, and the last two are exactly the cases where the tab
    // being shown was parked while something else had focus.
    useAppStore.getState().pullRows(activeRepoId);
  }, [activeRepoId]);
  // Scope-aware appearance (2.13.1 作用域): the repository theme/zoom override
  // belongs to the active tab, so switching tabs re-resolves through the one
  // merge point in settingsStore. With no repository tab the effective view is
  // exactly the global document.
  const activeRoot = repo?.root ?? null;
  useEffect(() => {
    // Wait for the settings document to settle before syncing: on mount the
    // first load() has not answered yet, and pushing the default document here
    // would clobber the pre-paint cache frame main.tsx applied. The bootstrap
    // push is settingsStore.load()'s job (it resolves the restored session's
    // scope itself); this effect owns everything after that -- tab switches
    // and closings. An unreadable document settles the guard via `error`: the
    // defaults are then all there is, exactly as the restore effect below
    // reasons. `loaded`/`error` are read through getState() on purpose --
    // making them deps would re-run this effect when settings settle and undo
    // the scoped bootstrap push with a null-root global sync.
    const { loaded, error } = useSettingsStore.getState();
    if (!loaded && error === null) return;
    useSettingsStore.getState().syncAppearanceForScope(activeRoot);
  }, [activeRoot]);
  // Session restore (2.13.3). Waits for settings.json because that document owns
  // whether the session is restored at all and how many tabs it may open (2.13.1
  // 行为) -- restoring on the default would reopen repositories against a setting
  // the user deliberately turned off, on a machine that is not theirs.
  //
  // A settings file that cannot be read is the exception (`settingsError`): then
  // there is no recorded answer to honour, and holding the window on a spinner
  // because of a corrupt preferences document would lock the user out of their own
  // repositories. The defaults are used, and nothing is written back (settingsStore
  // refuses to save over a document it failed to read).
  useEffect(() => {
    if (restored || (!settingsLoaded && settingsError === null)) return;
    const { settings } = useSettingsStore.getState();
    void restoreSession({
      enabled: settings.behavior.restoreSession,
      maxTabs: settings.behavior.restoreOpenTabs,
    });
  }, [restored, settingsLoaded, settingsError, restoreSession]);

  // Diff tabs come back with their repository (2.13.1 行为: 恢复 Diff 标签). The
  // limit lives in settings.json, so restoration waits for that document
  // instead of trusting the default; restoreTabs() ignores repositories that
  // already have tabs, which keeps re-activation harmless. Same fallback as the
  // session restore above: an unreadable settings document uses the default limit
  // rather than silently dropping the user's diff tabs.
  useEffect(() => {
    if (!activeRepoId || (!settingsLoaded && settingsError === null)) return;
    const { settings } = useSettingsStore.getState();
    useDiffStore.getState().restoreTabs(activeRepoId, settings.behavior.restoreDiffTabs);
  }, [activeRepoId, settingsLoaded, settingsError]);

  useEffect(() => {
    const fetchAll = () => {
      const repoId = useAppStore.getState().activeRepoId;
      if (!repoId) return;
      // Named so the login dialog's retry re-runs this exact behaviour — report
      // and refresh included — instead of a guessed re-dispatch.
      const run = () => {
        void api
          .dispatch({ type: 'fetchAll', repoId })
          .then(
            // The sentence comes from the engine: a fetch-all that stalled on the third of
            // five remotes is not a completed fetch.
            (result) => {
              reportFetch(result, { t, message, notification });
              // A run that completed *around* a refused remote reports it as a value,
              // not a throw — the login dialog still owns that case.
              offerCredentialLoginForFailed(result.failed, run);
            },
            (failure: unknown) => {
              if (offerCredentialLogin(failure, run)) return;
              // No `successKey`: the retry reports the fetch itself, so the engine's
              // own sentence appears instead of a generic one from the dialog.
              if (
                offerRecovery(failure, {
                  repoId,
                  operation: 'failure.op.fetchAll',
                  retry: async () => {
                    const result = await api.dispatch({ type: 'fetchAll', repoId });
                    reportFetch(result, { t, message, notification });
                    await refreshRepoState(repoId);
                  },
                })
              ) {
                return;
              }
              const key = messageKeyOf(failure);
              message.error(t(key, { defaultValue: key }));
            },
          )
          .finally(() => refreshRepoState(repoId));
      };
      run();
    };
    window.addEventListener('ag:fetch-all', fetchAll);
    return () => window.removeEventListener('ag:fetch-all', fetchAll);
  }, [t, message, notification]);

  // CLI / single-instance launch requests and OS folder drops (2.13.4).
  useEffect(() => {
    // A detached pane has no tab strip, so an open request has nowhere to land: see
    // the drop handler below for the rule and its wording. Routing it here too —
    // rather than letting it reach `openStore` with no host mounted to show the
    // chooser or the error card it would set — keeps the pane from holding invisible
    // flow state. In practice the shell delivers a second launch to the primary
    // window (`launch.rs` targets `cmdline::MAIN_WINDOW_LABEL`), so this is the
    // guard that makes that invariant unnecessary rather than relied upon.
    const refuseOpen = () => message.info(t('palette.detachedSingleComparison'));
    const stop = installLaunchRequests({
      // The open flow (2.13.4): discover first, open directly when the path
      // *is* a repository, choose when it contains several, explain otherwise.
      openPath: (path) =>
        detachedPane ? refuseOpen() : void useOpenStore.getState().openPath(path),
      cloneUrl: (url) =>
        detachedPane ? refuseOpen() : useUiStore.getState().openDialog({ kind: 'clone', url }),
      // A detached Diff pane's whole content (缺口二). Handed to the pane's store
      // rather than opened here: this window's role decides whether the request is
      // *its* content or a request for a tab in a normal window, and `diffDetach`
      // owns that answer along with the four states the pane can be in.
      detach: acceptDetachedTarget,
      // `--new-window` could not be honoured; the repository still opened in this
      // window, so this is a notice explaining why there is no second window.
      notice: (error) => {
        const key = messageKeyOf(error);
        message.warning(t(key, { defaultValue: key, context: error.context }));
      },
    });
    let disposed = false;
    let cleanup: (() => void) | undefined;
    void (async () => {
      const { isTauri } = await import('./api/commands');
      if (!isTauri()) return;
      try {
        const { getCurrentWebview } = await import('@tauri-apps/api/webview');
        const unlistenDrop = await getCurrentWebview().onDragDropEvent((event) => {
          const payload = event.payload as { type: string; paths?: string[] };
          if (payload.type !== 'drop') return;
          // D209: a surface that renders its own drop zone (the open-repository
          // dialog) claims the drop for itself. Every webview listener sees every
          // drop event, so without this the same folder would open twice — and the
          // window-level one would open it *under* a dialog still waiting for input.
          if (folderDropClaimed()) return;
          const path = payload.paths?.[0];
          if (!path) return;
          if (detachedPane) {
            // A detached pane owns no tab strip, so it has nowhere to *put* a newly
            // opened repository: the open would activate it, leave the comparison this
            // window's title bar names with nothing on screen, and give the user no way
            // back except finding the main window themselves. The refusal is the same
            // sentence the palette prints for 「打开仓库」 in this window
            // (`palette.detachedSingleComparison`) — one rule, one wording — and it
            // beats the silent no-op the drop would otherwise be (D32).
            message.info(t('palette.detachedSingleComparison'));
            return;
          }
          // Same handler as a CLI open: a drop is the same request, only the
          // transport differs.
          void useOpenStore.getState().openPath(path);
        });
        cleanup = unlistenDrop;
        if (disposed) unlistenDrop();
      } catch {
        // Running without the desktop bridge (plain browser preview).
      }
    })();
    return () => {
      disposed = true;
      cleanup?.();
      stop?.();
    };
  }, [t, message, detachedPane]);

  useEffect(() => {
    const prevent = (event: Event) => event.preventDefault();
    const preventWheel = (event: WheelEvent) => {
      if (event.ctrlKey) event.preventDefault();
    };
    // 2.12.1 去浏览器化 kills the browser's own zoom ("禁用浏览器缩放快捷键，统一由
    // 应用缩放（4.9）处理"). The zone keeps swallowing Ctrl +/-/0 even at the clamp
    // bounds and with no repository open -- letting one through would re-arm exactly
    // the browser zoom 2.12.1 bans.
    // No input-focus guard, following the Ctrl+K handler below: zoom is desired
    // wherever the key arrives (a browser zooms while you type, and 2.12.1 makes the
    // app zoom the only zoom there is). `event.key` covers every layout: Shift+=
    // arrives as '+', a bare '=' stays '=' (mapped to zoom in), NumpadAdd arrives
    // as '+' and Numpad0 as '0'.
    const zoomKeys = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey) || !['+', '-', '=', '0'].includes(event.key)) return;
      event.preventDefault();
      const app = useAppStore.getState();
      const settings = useSettingsStore.getState();
      if (event.key === '0') {
        // "Reset" is what the user left: drop the repository's own 缩放 override so
        // the repo returns to the global default (the same move 重置布局 makes, and
        // what 恢复全局 in the settings dialog promises); with no repository or no
        // override, the global itself goes back to 100%.
        const root = settings.activeRepositoryRoot();
        if (root && hasScalarOverride(repositoryOverrides(settings.settings, root), 'uiScale')) {
          // `undefined` tells patchRepositoryOverride to delete the key (恢复全局).
          settings.patchRepositoryOverride(root, { uiScale: undefined });
        } else {
          settings.patchAppearance({ uiScale: 1 });
        }
        return;
      }
      // Read at event time (like the Ctrl+W handler below): a tab switch or an
      // engine reply must never force this listener to re-arm, and the values have
      // to be current -- the scale the step computes against is the effective one
      // the webview is actually showing, incl. this repo's override.
      const step = zoomStep(app.uiScale, event.key === '-' ? -1 : 1);
      const root = settings.activeRepositoryRoot();
      if (root) {
        // A zoom while a repository is open tunes that repository (4.9 按仓库持久化):
        // the same presence-based scope the settings dialog writes, so the 已覆盖
        // marker and 恢复全局 describe what the shortcuts did.
        settings.patchRepositoryOverride(root, { uiScale: step });
      } else {
        settings.patchAppearance({ uiScale: step });
      }
    };
    document.addEventListener('contextmenu', prevent, true);
    document.addEventListener('dragstart', prevent, true);
    document.addEventListener('dragover', prevent, true);
    document.addEventListener('drop', prevent, true);
    window.addEventListener('wheel', preventWheel, { passive: false });
    window.addEventListener('keydown', zoomKeys);
    return () => {
      document.removeEventListener('contextmenu', prevent, true);
      document.removeEventListener('dragstart', prevent, true);
      document.removeEventListener('dragover', prevent, true);
      document.removeEventListener('drop', prevent, true);
      window.removeEventListener('wheel', preventWheel);
      window.removeEventListener('keydown', zoomKeys);
    };
  }, []);

  useEffect(() => {
    // The hub is a dispatcher over lib/shortcuts — the one table ShortcutsDialog
    // renders and commandRegistry displays, so a binding exists exactly once
    // (the hand-written chain this replaces was the second source of truth the
    // help screen could drift from). Rows outside `scope: 'hub'` belong to
    // their owners by design: `reopen-tab` to RepoTabStrip's own listener,
    // `zoom` to the zoomKeys listener above, the diff arrows to DiffArea and
    // Ctrl+Enter to CommitPanel — the hub must not consume those keys.
    // The guard is read at event time (ref + store, never state) so an overlay
    // opening or closing never re-arms this listener.
    const onKeyDown = (event: KeyboardEvent) => {
      const binding = matchShortcut(event, {
        // Every full-screen surface counts: the chooser is a modal AntD renders
        // over the shell, and typing `?` into the palette or a dialog would be
        // the exact accident the printable guard exists to prevent. The
        // open-flow error card is inline chrome, not an overlay, so it does not.
        overlayOpen:
          localOverlayRef.current ||
          useUiStore.getState().dialog !== null ||
          useOpenStore.getState().phase === 'chooser',
      });
      if (!binding || binding.scope !== 'hub') return;
      const action = binding.action;
      // The detached pane's answer to a chord whose target component this window does
      // not mount (缺口二) — the same rule the palette prints as a greyed row, here
      // spoken as a toast because a key has no row to grey. Without it these chords are
      // silent no-ops in this window (`ag:focus-commit`, the expand/collapse-all and
      // grouping events and `#ag-commit-options` all have no host or no element here),
      // and a key that does nothing reads as a broken app rather than as a missing
      // surface; worse, `setGroupMode` would rewrite application state the main window
      // renders, so a keystroke in a side window would visibly change a window the user
      // is not looking at.
      //
      // Keyed by the row's `commandId`, not by a hand-written list of action kinds,
      // because that is the same edge the shortcut-drift fix rides on (lib/shortcuts
      // header): the registry already declares these rows unavailable in a pane, and
      // re-spelling the set here is the second table that drifts. A row whose palette
      // twin stays live in a pane (push, pull, refresh, focus-log-search, palette, `?`)
      // therefore falls through untouched by construction.
      const refusal =
        detachedPane && binding.commandId
          ? detachedRefusalFor(binding.commandId)
          : undefined;
      if (refusal) {
        event.preventDefault();
        message.info(t(refusal));
        return;
      }
      switch (action.kind) {
        case 'toggle-palette':
          event.preventDefault();
          setPaletteOpen((value) => !value);
          break;
        case 'open-shortcuts':
          // The only modifier-less printable row: the matcher only hands it to
          // the hub when no caret owns the keystroke and no overlay is up.
          event.preventDefault();
          setShortcutsOpen(true);
          break;
        case 'focus-commit':
          event.preventDefault();
          window.dispatchEvent(new CustomEvent('ag:focus-commit'));
          break;
        case 'push-dialog':
          event.preventDefault();
          useUiStore.getState().openDialog({ kind: 'push' });
          break;
        case 'pull-dialog':
          event.preventDefault();
          useUiStore.getState().openDialog({ kind: 'update' });
          break;
        case 'focus-log-search':
          event.preventDefault();
          setLogTab('log');
          window.dispatchEvent(new CustomEvent('ag:show-log'));
          requestAnimationFrame(() => window.dispatchEvent(new CustomEvent('ag:focus-log-search')));
          break;
        case 'refresh':
          event.preventDefault();
          void refreshActive();
          break;
        case 'group':
          event.preventDefault();
          useAppStore.getState().setGroupMode(action.mode);
          break;
        case 'commit-options':
          event.preventDefault();
          document.getElementById('ag-commit-options')?.click();
          break;
        case 'close-innermost': {
          // Close the innermost thing, the way an editor does: a diff tab first, and
          // only once the diff area is empty the repository tab that held it. One key
          // for "put this away" beats two near-identical bindings the user has to
          // remember which is which -- and it leaves an invalid tab (no diff area, so
          // no diff to close) closable too. Read from the store at event time so a
          // tab closing does not re-arm the listener. `preventDefault` stays
          // conditional: with nothing to close the key must fall through untouched.
          // Once there IS something to act on it fires before the guard runs: the
          // chord was consumed by a real decision -- a dialog, a refusal toast, or
          // the close itself -- whichever the guard answers.
          const diffId = useDiffStore.getState().activeTabId;
          if (diffId) {
            event.preventDefault();
            // Since DESIGN.md 2.3 row ⑨ the tab can hold text the disk does not have,
            // and this is the lane most likely to close it blind: the chord fires
            // wherever focus is, including with the editor scrolled away or the tab
            // not even selected in the strip. `guardedClose` asks over that text
            // (lib/editGuard) and toasts a refusal it cannot even prompt about
            // (lib/editClose); the close itself runs from `onConfirmed`, because a
            // prompted answer is synchronous `cancelled` and acts later.
            guardedClose({
              request: 'innermost',
              subjectId: diffId,
              ids: [diffId],
              modal,
              notify: message,
              translate: t,
              onConfirmed: (ids) => {
                for (const id of ids) closeDiff(id);
              },
            });
          } else if (detachedPane) {
            // The pane's own answer to "put this away" once its comparison is closed
            // (缺口二). This branch must not fall through to the repository close
            // below: `closeTab` releases the engine session, and that session belongs
            // to the main window's tab as well (DESIGN.md 4.7 keys it by canonical
            // path), so the chord would take the repository away from a window the
            // user is not looking at. With the comparison gone, the only thing this
            // window can put away is itself — which is also the two answers its empty
            // card offers, so the chord and the screen agree.
            event.preventDefault();
            void closeDetachedWindow();
          } else {
            const app = useAppStore.getState();
            const tab = app.activeTabId;
            if (tab) {
              event.preventDefault();
              // This close destroys the engine session behind the tab, so an unsaved
              // editor anywhere in that repository makes it a refusal, never a prompt:
              // one yes here would approve discarding files on screens this chord
              // cannot show and destroy the session that makes them re-readable
              // (`REPOSITORY_REQUESTS` in lib/editGuard). `activeRepoId` is the open
              // tab's engine id and null for an invalid tab -- and an invalid tab has
              // no session and therefore no editor, so the guard lets it close
              // unconditionally, which is exactly right: nothing is at stake.
              if (
                guardedRepoClose({
                  request: 'repo-close',
                  scopeRepo: app.activeRepoId,
                  notify: message,
                  translate: t,
                })
              ) {
                void app.closeTab(tab);
              }
            }
          }
          break;
        }
        case 'reopen-tab':
        case 'zoom':
        case 'diff-nav':
        case 'commit-message-submit':
        case 'save-file':
          // Filtered out above by `scope !== 'hub'` at runtime; the arms exist
          // because the switch is exhaustive over the action union. Their real
          // executors are RepoTabStrip (reopen), the zoomKeys listener (zoom),
          // DiffArea.onNavKeyDown (arrows), CommitPanel's textarea (Ctrl+Enter)
          // and InlineEditSurface's textarea (Ctrl+S).
          break;
        default: {
          // A new ShortcutAction kind without a decision above becomes this
          // compile error rather than a silently swallowed keystroke (the
          // never-check idiom of lib/recoveryOps.ts).
          const unhandled: never = action;
          void unhandled;
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
    // `closeDiff` was already here; `t`, `modal` and `message` join because the close
    // guard now reads them. All three are identity-stable between language switches
    // (a memoized `t`, and `AntApp.useApp()`'s memoized API objects -- measured in
    // antd's useTranslation/useModal/useMessage), so the listener still does not
    // re-arm on a render; it re-arms when the language changes, which is when a
    // dialog's copy has to change with it.
    //
    // `detachedPane` joins the list for the same closure-correctness reason the
    // others do, and cannot cause a re-arm: the role comes from the window label,
    // which lib/windowRole resolves once at module load because it must be available
    // during the first render (its doc names the data loss that requires it).
  }, [setLogTab, refreshActive, closeDiff, t, modal, message, detachedPane]);

  useEffect(() => {
    // Nothing dispatches this in a detached pane any more (the palette's 「打开仓库」
    // row is refused there and the open flow is not mounted), but the state is
    // App-local and feeds `localOverlayRef`, which is the answer the printable `?`
    // binding reads: setting it in a window with no dialog would leave that key
    // silently swallowed by an overlay nobody can see.
    if (detachedPane) return;
    const open = () => setOpenDialog(true);
    window.addEventListener('ag:open-repo', open);
    return () => window.removeEventListener('ag:open-repo', open);
  }, [detachedPane]);

  useEffect(() => {
    // A detached pane owns no tab strip and no header, so the OS title bar is the
    // only surface this window has to say what it is (缺口二). The file answers "which
    // pane" and the window type keeps it apart from the main window in the task
    // switcher — the two together are the whole job, which is why `app.name` is not
    // used: it would name the product, not the window. Before the pull lands there is
    // no file to name, and the type alone is still the honest title.
    if (detachedPane) {
      const type = t('shell.detachedTitle');
      document.title = detachRequest ? `${baseName(detachRequest.path)} — ${type}` : type;
      return;
    }
    document.title = repo ? `${repo.name} — ${t('app.name')}` : t('app.name');
  }, [repo, t, detachedPane, detachRequest]);

  // The two banners, computed once for every branch that can show them. Read before
  // the render branches because the detached pane has the same pair (see below), and
  // each banner component re-derives the same answer from the active repository at
  // mount -- this only decides whether the grid gets an `auto` row for it.
  const banner = !!(
    opsState &&
    (opsState.merge || opsState.rebase || opsState.cherryPick || opsState.revert || opsState.conflicts)
  );
  const trustWarning = trustBannerVisible(trustReport, trustDismissed);
  // The settings-document banner is a window-level warning rather than a repository
  // one (`settings.json` was refused, so nothing the user saved is in force), which is
  // why it gets the first `auto` row wherever it is mounted: when it and the trust
  // banner are both up, the trust row is describing a *consequence* of this cause, and
  // reading the consequence first would blame the repository.
  //
  // `settingsBannerReason` is the component's own answer, read here so the grid cannot
  // reserve a row for a banner that returns null — the dismissal is in the settings
  // store, so deriving `!loaded && error` a second time would leave a permanent empty
  // strip the moment the user dismisses (the failure `trustBannerVisible` exists to
  // prevent). The reason string itself is discarded: the component re-derives it, and a
  // second copy of that sentence here would be a second thing to keep in sync.
  //
  // It is mounted in the detached pane too, which first looks wrong: that window has no
  // settings of its own. But there is one settings document and one engine behind both
  // windows, so a refusal is one fact about the application — and the pane does open a
  // repository and read its hooks and protected-branch list through that engine, which
  // is the failing-open half of the defaults. Hiding the row there would hide a live
  // security condition behind a window that happens to have been opened second.
  //
  // What *is* per-window is the store, so a successful 重试 in one window leaves the
  // other asking until its own retry runs. That is the honest residue of two windows
  // over one document, and it is safe rather than merely tolerable: `settings_reload`
  // re-reads the same file and pushes the same policies, so the second retry is a no-op
  // on the engine whose only visible effect is clearing a banner that was already stale.
  const settingsWarning = settingsBannerReason(settingsLoaded, settingsError, settingsBannerDismissedFor) !== null;

  // Three states, in the order the user meets them (2.13.3):
  //
  // Restoring — the session's tabs are known but not every repository has been
  // opened yet. The strip is already populated (restoreSession publishes the
  // placeholders before touching the engine) and the selected tab shows a
  // spinner, so this branch only covers the window before the *shape* exists,
  // i.e. while settings.json is still resolving. Landing on Welcome here would
  // flash an empty application at a returning user.
  //
  // Welcome — the session is settled and there is genuinely nothing open.
  //
  // Workspace — a repository is selected, or the selected tab is a path that
  // could not be opened (5.10). The invalid case keeps the shell chrome: the
  // user's other tabs are one click away, so replacing the whole window with a
  // modal would be a worse trade than a card in the content region.
  //
  // A detached Diff pane is checked before all three, and the order is the point:
  // that window has no session to restore (appStore's `restoreSession` returns at its
  // role gate, so `restored` stays false for ever), and the one thing it does have is
  // an answer from `lib/diffDetach`. Falling through would show the Welcome screen --
  // an empty application -- inside a window whose title bar names a file.
  if (detachedPane) {
    // The four states are derived, never stored, which is why reading them per
    // render is the design (lib/diffDetach's store doc names the four events that
    // make a stored state machine lie). The frame is the same split the workspace
    // uses -- Diff over Log, one draggable splitter -- because the pane's whole
    // purpose is 「在独立窗口中打开」 a comparison the user was already reading: the
    // same two surfaces at the same proportions is what makes the second window
    // usable as a second copy rather than a different product. It borrows
    // `layout.gitLogHeight` for the same reason, and that is safe: lib/storage's
    // role gate suppresses this window's writes, so dragging the splitter here
    // cannot change the main window's persisted height.
    const detachedRows = [
      ...(settingsWarning ? ['auto'] : []),
      ...(trustWarning ? ['auto'] : []),
      ...(banner ? ['auto'] : []),
      'minmax(0, 1fr)',
      'var(--ag-splitter-size)',
      `${layout.gitLogHeight}px`,
    ].join(' ');
    return (
      <div className="ag-app is-detached">
        {detachState === 'ready' ? (
          // Region boundary (UiCrashBoundary's placement map): a crash inside the
          // detached pane's content replaces only this window's frame — the card
          // fills the `is-detached` single grid row — instead of unmounting the
          // root and blanking the window. The waiting/empty/failed card below is
          // deliberately unwrapped: it is itself a fallback of static markup
          // (Spin/Button/t()), and a crash there belongs at the root boundary.
          <UiCrashBoundary>
            <div className="ag-workspace" style={{ gridTemplateRows: detachedRows }}>
              {settingsWarning ? <SettingsDocumentBanner /> : null}
              {trustWarning ? <TrustBanner /> : null}
              {banner ? <ConflictBanner /> : null}
              {/* One column, and the absence of the commit panel is the whole point of
                  the window: the comparison gets the frame it was pulled out for. */}
              <div className="ag-main-row" style={{ gridTemplateColumns: 'minmax(0, 1fr)' }}>
                <DiffArea />
              </div>
              <ResizeHandle
                growsTowards="up"
                value={layout.gitLogHeight}
                min={LAYOUT_BOUNDS.gitLogHeight.min}
                max={LAYOUT_BOUNDS.gitLogHeight.max}
                onChange={(value) => setLayout({ gitLogHeight: value })}
                onReset={() => setLayout({ gitLogHeight: DEFAULT_LAYOUT.gitLogHeight })}
                label={t('log.logTab')}
              />
              {/* Mounted, not replaced. `GitLogWindow` carries its own tab strip, so the
                  rows the palette offers for it stay true here -- and 「在 Log 中显示」 is
                  the exit the pane's disabled 「关闭仓库」 row points at for a historical
                  version (context.revertHunkHint's reasoning). */}
              <GitLogWindow />
            </div>
          </UiCrashBoundary>
        ) : (
          // Waiting / empty / failed all render the centered card, because a window
          // with no header, no tab strip and no status bar has no other layout --
          // the same conclusion 5.10 reached for an unusable repository, which is
          // what `.ag-open-error*` was built for. Reusing it also keeps the one
          // card width this app chose for a card that must hold a Windows path.
          <div className="ag-open-error">
            <div className="ag-open-error-card">
              {detachState === 'waiting' ? <Spin /> : null}
              <div className="ag-open-error-title">
                {detachState === 'waiting'
                  ? t('shell.detachedOpening', {
                      name: detachRequest ? baseName(detachRequest.path) : t('shell.detachedTitle'),
                    })
                  : detachState === 'failed'
                    ? t('shell.detachedFailed')
                    : t('shell.detachedEmpty')}
              </div>
              {/* The address, wherever there is one to show: the same 5.10 rule that
                  a failure names what it examined. `waiting` shows the file rather
                  than the repository because this window's title names the file too. */}
              {detachRequest ? (
                <div className="ag-open-error-path" title={detachRequest.path}>
                  {detachRequest.path}
                </div>
              ) : null}
              {detachState === 'empty' ? (
                <div className="ag-open-error-reason">{t('shell.detachedEmptyHint')}</div>
              ) : null}
              {detachState === 'failed' || detachState === 'empty' ? (
                <div className="ag-open-error-actions">
                  {/* Two different primaries for two different facts: a failed open is
                      worth one more attempt at the *folder*, while an empty pane needs
                      the *comparison* back. Both are local re-runs -- `retry` calls
                      `openRepository`, never `runDetach`, because asking the shell for
                      another window is the wrong answer to "this window could not open
                      the folder" (lib/diffDetach). */}
                  {detachState === 'failed' ? (
                    <Button type="primary" onClick={retryDetach}>
                      {t('empty.retry')}
                    </Button>
                  ) : (
                    <Button type="primary" onClick={retryDetach}>
                      {t('shell.detachedReopen')}
                    </Button>
                  )}
                  <Button onClick={() => void closeDetachedWindow()}>{t('shell.closeWindow')}</Button>
                </div>
              ) : null}
            </div>
          </div>
        )}
        <CommandPalette open={paletteOpen} onClose={() => setPaletteOpen(false)} onRequestOpen={openPalette} />
        <ShortcutsDialog open={shortcutsOpen} onClose={() => setShortcutsOpen(false)} />
        {/* `OpenRepoDialog` and `OpenFlowHost` are deliberately absent: both belong to
            the flow that attaches a repository, which this window refuses (see the
            palette's `palette.detachedSingleComparison` rows and the drop handler).
            Mounting the flow's chooser/error card here would put a 「选择其他文件夹」
            button on screen whose target dialog this window does not have. */}
        {/* Every `DialogHost` wrap is `overlay` and region-scoped for the same two
            reasons: one crashing dialog must not take the window down, and the host
            is not a content row -- it renders into the grid's trailing implicit row,
            so its fallback has to take the window (UiCrashBoundary's `overlay`). */}
        <UiCrashBoundary overlay>
          <DialogHost />
        </UiCrashBoundary>
        <ContextMenuHost />
        <UpdateNotice />
        <UndoToast />
      </div>
    );
  }

  if (!restored && activeTab === null) {
    return (
      <div className={settingsWarning ? 'ag-app is-restoring is-bannered' : 'ag-app is-restoring'}>
        {settingsWarning ? <SettingsDocumentBanner /> : null}
        {/* Restoring-shell region boundary: session restore runs through enough store
            hydration to deserve its own boundary, and `.ag-empty` is this branch's
            only content row, so the card lands exactly where the spinner was. */}
        <UiCrashBoundary>
          <div className="ag-empty">
            <Spin />
            <div className="ag-empty-hint">{t('shell.restoring')}</div>
          </div>
        </UiCrashBoundary>
        <CommandPalette open={paletteOpen} onClose={() => setPaletteOpen(false)} onRequestOpen={openPalette} />
        <ShortcutsDialog open={shortcutsOpen} onClose={() => setShortcutsOpen(false)} />
        <OpenRepoDialog open={openDialog} onClose={() => setOpenDialog(false)} />
        <OpenFlowHost />
        <UiCrashBoundary overlay>
          <DialogHost />
        </UiCrashBoundary>
        <ContextMenuHost />
      </div>
    );
  }

  if (!repo) {
    const invalid = activeTab && activeTab.kind === 'invalid' ? activeTab : null;
    if (invalid) {
      // One card for both phases of an unusable tab: the placeholder that is still
      // being opened, and the failure it may turn into. Swapping the shell for the
      // Welcome screen mid-open would make the strip disappear and reappear.
      return (
        <div className={settingsWarning ? 'ag-app is-invalid-repo is-bannered' : 'ag-app is-invalid-repo'}>
          <div className="ag-header">
            <RepoTabStrip />
          </div>
          {settingsWarning ? <SettingsDocumentBanner /> : null}
          {/* The invalid-tab card is the one region here whose failure would be the
              worst kind: this branch exists to explain a broken repository, so a
              crash inside the explanation must still leave the header (the other
              tabs, one click away) standing. Non-overlay: the card *is* this
              branch's `minmax(0, 1fr)` row, so the fallback takes its place. */}
          <UiCrashBoundary>
            <div className="ag-open-error">
              <div className="ag-open-error-card">
                {invalid.loading ? <Spin /> : null}
                <div className="ag-open-error-title">
                  {invalid.loading
                    ? t('shell.openingTab', { name: invalid.name })
                    : t('shell.invalidTab', { name: invalid.name })}
                </div>
                <div className="ag-open-error-path" title={invalid.path}>
                  {invalid.path}
                </div>
                {!invalid.loading ? (
                  <div className="ag-open-error-reason">
                    {invalid.error ? t(invalid.error, { defaultValue: invalid.error }) : t('app.openFailed')}
                  </div>
                ) : null}
                {!invalid.loading ? (
                  <div className="ag-open-error-actions">
                    <Button type="primary" onClick={() => void useAppStore.getState().retryTab(tabId(invalid))}>
                      {t('empty.retry')}
                    </Button>
                    <Button onClick={() => useAppStore.getState().removeTab(tabId(invalid))}>
                      {t('shell.removeTab')}
                    </Button>
                  </div>
                ) : null}
              </div>
            </div>
          </UiCrashBoundary>
          <CommandPalette open={paletteOpen} onClose={() => setPaletteOpen(false)} onRequestOpen={openPalette} />
          <ShortcutsDialog open={shortcutsOpen} onClose={() => setShortcutsOpen(false)} />
          <OpenRepoDialog open={openDialog} onClose={() => setOpenDialog(false)} />
          <OpenFlowHost />
          <UiCrashBoundary overlay>
            <DialogHost />
          </UiCrashBoundary>
          <ContextMenuHost />
        </div>
      );
    }
    return (
      <div className={settingsWarning ? 'ag-app is-welcome is-bannered' : 'ag-app is-welcome'}>
        {settingsWarning ? <SettingsDocumentBanner /> : null}
        {/* `is-welcome` is block flow (`display: block`), so a boundary child fills
            nothing -- hence `overlay`: a crash on the face of the app shows the card
            over the window rather than at its top edge. */}
        <UiCrashBoundary overlay>
          <Welcome />
        </UiCrashBoundary>
        <OpenRepoDialog open={openDialog} onClose={() => setOpenDialog(false)} />
        <OpenFlowHost />
        <CommandPalette open={paletteOpen} onClose={() => setPaletteOpen(false)} onRequestOpen={openPalette} />
        <ShortcutsDialog open={shortcutsOpen} onClose={() => setShortcutsOpen(false)} />
        <UiCrashBoundary overlay>
          <DialogHost />
        </UiCrashBoundary>
        <ContextMenuHost />
        <SpotlightTour />
      </div>
    );
  }

  const workspaceRows = [
    ...(settingsWarning ? ['auto'] : []),
    ...(trustWarning ? ['auto'] : []),
    ...(banner ? ['auto'] : []),
    'minmax(0, 1fr)',
    'var(--ag-splitter-size)',
    `${layout.gitLogHeight}px`,
  ].join(' ');

  return (
    <div className="ag-app">
      <div className="ag-header">
        <RepoTabStrip />
        <TitleBar />
      </div>
      {/* The repo view's own boundary (UiCrashBoundary's placement map): a crash
          inside the diff/commit/log regions swaps this grid row for the card and
          keeps the header, the status bar and every dialog host alive -- and the
          other way round, a workspace crash never blanks the welcome screen,
          because Welcome has its own boundary on its branch. The boundary renders
          no element while healthy, so the `.ag-app` grid rows are untouched. */}
      <UiCrashBoundary>
        <div className="ag-workspace" style={{ gridTemplateRows: workspaceRows }}>
          {settingsWarning ? <SettingsDocumentBanner /> : null}
          {trustWarning ? <TrustBanner /> : null}
          {banner ? <ConflictBanner /> : null}
          <div
            className="ag-main-row"
            style={{
              gridTemplateColumns: `${layout.commitWidth}px var(--ag-splitter-size) minmax(0, 1fr)`,
            }}
          >
            <CommitPanel />
            <ResizeHandle
              growsTowards="right"
              value={layout.commitWidth}
              min={LAYOUT_BOUNDS.commitWidth.min}
              max={LAYOUT_BOUNDS.commitWidth.max}
              onChange={(value) => setLayout({ commitWidth: value })}
              onReset={() => setLayout({ commitWidth: DEFAULT_LAYOUT.commitWidth })}
              label={t('commit.title')}
            />
            <DiffArea />
          </div>
          <ResizeHandle
            growsTowards="up"
            value={layout.gitLogHeight}
            min={LAYOUT_BOUNDS.gitLogHeight.min}
            max={LAYOUT_BOUNDS.gitLogHeight.max}
            onChange={(value) => setLayout({ gitLogHeight: value })}
            onReset={() => setLayout({ gitLogHeight: DEFAULT_LAYOUT.gitLogHeight })}
            label={t('log.logTab')}
          />
          <GitLogWindow />
          {restoring && restoring === activeRepoId ? (
            // 4.7 切回挂起仓库: the snapshot below stays painted, the veil only marks
            // that it is being refreshed. `restoring` clears with the `activate_tab`
            // reply, so a repository that was never parked never shows this.
            <div className="ag-restore-veil" role="status" aria-live="polite">
              <div className="ag-restore-veil-card">
                <Spin />
                <div className="ag-restore-veil-label">
                  {t('shell.restoringTab', { name: activeTab?.name ?? '' })}
                </div>
              </div>
            </div>
          ) : null}
        </div>
      </UiCrashBoundary>
      <StatusBar />
      <CommandPalette open={paletteOpen} onClose={() => setPaletteOpen(false)} onRequestOpen={openPalette} />
      <ShortcutsDialog open={shortcutsOpen} onClose={() => setShortcutsOpen(false)} />
      <OpenRepoDialog open={openDialog} onClose={() => setOpenDialog(false)} />
      <OpenFlowHost />
      <UiCrashBoundary overlay>
        <DialogHost />
      </UiCrashBoundary>
      <ContextMenuHost />
      {/* Before UndoToast so an update offer stacks above an undo prompt: both use
          the same corner, and losing the undo window is recoverable while an
          offered update that never shows up is not. */}
      <UpdateNotice />
      <UndoToast />
      {/* Last child: the tour is layered above every overlay this window
          can raise, the toasts included, which would otherwise sit on its card. */}
      <SpotlightTour />
    </div>
  );
}
