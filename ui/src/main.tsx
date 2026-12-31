import React from 'react';
import ReactDOM from 'react-dom/client';
import './i18n';
import './theme/tokens.css';
import './styles/app.css';
import './styles/loading.css';
import './styles/panels.css';
import './styles/suspend.css';
import './styles/stash.css';
import './styles/open-flow.css';
import './styles/diff-hover.css';
import './styles/diff-conflict.css';
import './styles/diff-threeway.css';
import './styles/diff-image.css';
import './styles/list-nav.css';
import './styles/inline-edit.css';
import './styles/lfs.css';
import './styles/dialogs.css';
import './styles/console.css';
import './styles/diff-breadcrumbs.css';
import './styles/diff-syntax.css';
import './styles/tour.css';
import './styles/push-dialog.css';
import { App } from './App';
import { api } from './api/commands';
import { bootstrapHighContrast } from './lib/contrast';
import { installGlobalErrorReporting, setUiCrashSink } from './lib/uiCrash';
import { UiCrashBoundary } from './components/error/UiCrashBoundary';

/** Apply the persisted theme before React paints to avoid a light/dark flash. */
function bootstrapTheme(): void {
  let mode = 'system';
  try {
    mode = window.localStorage.getItem('ai-git.theme') ?? 'system';
  } catch {
    /* storage unavailable */
  }
  const dark =
    mode === 'dark' ||
    (mode !== 'light' && window.matchMedia('(prefers-color-scheme: dark)').matches);
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
}

// High contrast gets the same pre-paint treatment as the theme: without it, a
// machine whose `prefers-contrast: more` is on — or a session whose stance is
// `high` — would paint one frame of standard tokens before App.tsx's effect
// writes `[data-contrast]`, the exact flash this file exists to prevent for
// light/dark. Asserted by `bootstrapHighContrast paints the frame App.tsx will
// keep` in __tests__/contrast.test.ts (the flash is invisible to a type check).
bootstrapTheme();
bootstrapHighContrast();

// Crash visibility, installed BEFORE the first render so a failure during mount is
// already reportable: `window.onerror`/`unhandledrejection` capture what no boundary
// can reach, and the boundary below is the last line against the blank-WebView2
// failure mode (an uncaught render error unmounting #root). lib/uiCrash deliberately
// knows no IPC — the seam is wired here, next to the other boot-time seams: every
// report crosses to the Rust log through `api.uiError` (fire-and-forget by contract,
// so a refused or failing write can never surface as an unhandled rejection inside
// the crash handler itself).
// The sink is a static import, not a lazy one: a crash during the first render must
// already have the Rust log behind it, and a chunk that could fail to load is exactly
// what a crash reporter cannot depend on.
setUiCrashSink((report) => api.uiError(report.kind, report.message, report.stack));
installGlobalErrorReporting();

ReactDOM.createRoot(document.getElementById('root') as HTMLElement).render(
  <React.StrictMode>
    <UiCrashBoundary>
      <App />
    </UiCrashBoundary>
  </React.StrictMode>,
);
