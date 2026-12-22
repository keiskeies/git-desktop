import { Component, useState, type ErrorInfo, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from 'antd';
import { copyTextSafe } from '../../lib/format';
import { reportUiCrash, type UiCrashReport } from '../../lib/uiCrash';
import '../../styles/failure.css';

interface UiCrashBoundaryProps {
  children: ReactNode;
  /**
   * Render the fallback as a full-window layer instead of filling the boundary's
   * own slot. Needed wherever the boundary is not a content region: a dialog host
   * sits in the shell grid's trailing implicit row — outside the `height: 100%`
   * window that `overflow: hidden` clips — and the Welcome branch is block flow,
   * where a zero-height flex parent puts the card at the top edge instead of in
   * front of the user. Both are places a crash must still be *seen*, so the card
   * takes the window. See `.ag-crash-overlay` for the layer's own justification.
   */
  overlay?: boolean;
}

interface UiCrashBoundaryState {
  /** Set by the render-phase hook; flips the tree to the fallback. */
  crashed: boolean;
  /** Set afterwards by `componentDidCatch`; seeds copy-diagnostics. */
  report: UiCrashReport | null;
}

/**
 * UiCrashBoundary — the render-phase half of the crash story (uiCrash.ts is the
 * reporting half). Without a boundary anywhere in `ui/src`, the incident render loop
 * unmounted `#root` and the app was a blank WebView2 in intact chrome.
 *
 * Placement (this is the decision map; both halves below are wired):
 * - **main.tsx (wired)**: one boundary around the whole `<App />` — the last line of
 *   defense, the one that guarantees the app can never render blank again.
 * - **App.tsx, per region (wired)**. The sites, in tree order: the detached window's
 *   workspace content, the restoring shell, the invalid-tab card, `<Welcome />`, the
 *   main `.ag-workspace`, and each `<DialogHost />` (five render paths). A wrap is
 *   `overlay` exactly where the boundary is not a content row — the dialog host and
 *   the welcome branch, per the `overlay` prop above — and in-slot everywhere else, so
 *   a crashed pane leaves the header and status bar alive. The wraps are wrap-only and
 *   invisible while healthy: a boundary with no error renders its children with no
 *   wrapper element, so no grid or flex row changes. Regions deliberately *not* given
 *   their own boundary (palette, shortcuts, context menu, update notice, undo toast,
 *   status bar, header) fall through to the root boundary; each of those is either
 *   already inside a wrapped region's subtree or small enough that a crash there
 *   should take the window rather than leave a half-alive shell.
 *
 * The fallback says three things in the order a Git user needs them: the crash is
 * in *this screen* (not the operation), the repository is untouched (the work is on
 * disk and git is the source of truth — a renderer crash cannot write to either),
 * and reloading is safe but loses whatever this screen had not saved. Copying
 * diagnostics goes through `copyTextSafe` exactly like the failure dialog's details.
 * An "open log" affordance is deliberately *not* offered: reaching the log file is a
 * shell command, and this component will not invent an IPC name — the Rust sink is
 * wired at the main.tsx seam, so if such a button is ever wanted, it belongs there
 * rather than in a component that knows nothing about IPC.
 *
 * Reporting: `getDerivedStateFromError` may only set state, so the report rides in
 * from `componentDidCatch`, where React's component stack is available and merging
 * state is allowed. StrictMode double-invocation in dev duplicates the report, which
 * uiCrash's dedup cap already absorbs.
 */
export class UiCrashBoundary extends Component<UiCrashBoundaryProps, UiCrashBoundaryState> {
  state: UiCrashBoundaryState = { crashed: false, report: null };

  static getDerivedStateFromError(): Partial<UiCrashBoundaryState> {
    return { crashed: true };
  }

  componentDidCatch(error: Error, info: ErrorInfo): void {
    // React types `componentStack` as `string | null | undefined` (null on the
    // server renderer); uiCrash's contract is "a string or nothing", so null
    // collapses to undefined here rather than widening the report type.
    this.setState({ report: reportUiCrash('render', error, info.componentStack ?? undefined) });
  }

  render(): ReactNode {
    if (this.state.crashed) {
      return <UiCrashFallback report={this.state.report} overlay={this.props.overlay === true} />;
    }
    return this.props.children;
  }
}

/** The full report as one clipboard blob: header line, then message, then stack. */
function diagnosticsText(report: UiCrashReport): string {
  const stack = report.stack.trim().length > 0 ? `\n${report.stack}` : '';
  return `[ui-crash] ${report.kind} @ ${report.at}\n${report.message}${stack}`;
}

/**
 * The recovery screen, a sibling of the failure dialog's chrome: `.ag-open-error*`
 * is the app's centered-card shape for "this region cannot show its content"
 * (DESIGN.md 5.10), and `.ag-failure-details*` is the existing disclosure for
 * raw text worth copying, so the crash screen reuses both instead of inventing a
 * third visual. It is a function component because the class boundary may not use
 * hooks — the fallback does, for the copy feedback and the disclosure like
 * `FailureDialog` renders them.
 */
function UiCrashFallback({ report, overlay }: { report: UiCrashReport | null; overlay: boolean }) {
  const { t } = useTranslation();
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [copied, setCopied] = useState<'idle' | 'copied' | 'failed'>('idle');
  // `null` means reportUiCrash itself failed to normalize — vanishingly rare, and
  // the only case where there is nothing to copy and the copy verb is hidden.
  const diagnostics = report ? diagnosticsText(report) : '';

  const copyDiagnostics = async () => {
    setCopied((await copyTextSafe(diagnostics)) ? 'copied' : 'failed');
  };

  return (
    <div className={overlay ? 'ag-open-error ag-crash-overlay' : 'ag-open-error'}>
      <div className="ag-open-error-card" role="alert">
        <div className="ag-open-error-title">{t('failure.crashTitle')}</div>
        <div className="ag-open-error-reason">{t('failure.crashSafe')}</div>
        <div className="ag-dialog-hint">{t('failure.crashReloadHint')}</div>
        <div className="ag-open-error-actions">
          <Button type="primary" onClick={() => window.location.reload()}>
            {t('failure.crashReload')}
          </Button>
          {diagnostics ? (
            <Button onClick={() => void copyDiagnostics()}>{t('failure.crashCopy')}</Button>
          ) : null}
        </div>
        {copied === 'copied' ? (
          <span className="ag-failure-details-state" role="status">
            {t('failure.crashCopied')}
          </span>
        ) : null}
        {copied === 'failed' ? (
          <span className="ag-failure-details-state ag-failure-details-state-warn" role="status">
            {t('failure.crashNotCopied')}
          </span>
        ) : null}
        {diagnostics ? (
          <div className="ag-failure-details">
            <Button
              type="link"
              size="small"
              className="ag-failure-details-toggle"
              onClick={() => setDetailsOpen((open) => !open)}
            >
              {detailsOpen ? t('failure.detailsHide') : t('failure.details')}
            </Button>
            {detailsOpen ? (
              <div className="ag-failure-details-body">
                <pre className="ag-failure-details-text">{diagnostics}</pre>
              </div>
            ) : null}
          </div>
        ) : null}
      </div>
    </div>
  );
}
