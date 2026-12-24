/**
 * Launch requests addressed to this window (DESIGN.md 2.13.4).
 *
 * Two transports, both required, mirrored from `src-tauri/src/launch.rs`:
 *
 * * a **pull** on mount, because a cold start (`git-desktop .` with nothing running)
 *   reads argv before any listener exists — an event would be lost;
 * * a **push** afterwards, because a second launch must not wait for a remount.
 *
 * Both funnels call the same handlers, so "opened from the CLI" and "dropped a
 * folder on the window" cannot drift apart in behaviour — they differ only in how
 * the path arrived.
 *
 * `open-path` is shared with the drag-drop handler in App.tsx: the drop path calls
 * the same `openPath` handler directly rather than going through an event, because
 * the drop already knows the path and an event would make the ordering of drop vs.
 * CLI open unobservable.
 */
import { api, isTauri } from '../api/commands';
import type { ApiError, DetachDto } from '../api/types';

export interface LaunchHandlers {
  /** Open a local path (already absolute; the shell resolved the relative form). */
  openPath: (path: string) => void;
  /** Show the clone dialog pre-filled (2.13.4 `git-desktop clone <url>`). */
  cloneUrl: (url: string) => void;
  /**
   * This window *is* a detached Diff pane: open the repository and the one tab the
   * user pulled out of the main window (DESIGN.md 缺口二).
   *
   * Pull-only, with no push counterpart on purpose. `launch.rs` states the reason:
   * the sender already displays that pane, so re-delivering it as an event would
   * duplicate a tab the user can see. A detach that arrives at an *existing* window
   * therefore cannot exist — the shell always builds a new one.
   *
   * The pull is a *peek*: unlike the path and clone requests, the parked payload is
   * not cleared, because this window's content *is* the request and a reload
   * (browser Ctrl+R, which 4.7 deliberately leaves unbound here) must still be able
   * to answer "which pane am I?" — see `PendingLaunches::peek_detach`.
   */
  detach?: (detach: DetachDto) => void;
  /**
   * A launch could not be honoured as asked — currently only `--new-window`
   * hitting the window bound (4.7). The useful part of the request still ran, so
   * this is a notice.
   */
  notice?: (error: ApiError) => void;
}

/** Reads the request parked for this window, if any. */
async function readParked(handlers: LaunchHandlers): Promise<void> {
  // All three are read, not "path, else URL, else detach": one launch can only
  // carry one payload today (see `cmdline::path_event_payload` /
  // `clone_event_payload`), but reading all of them keeps this correct if a future
  // launch kind adds a second field, and the extra calls are free when nothing is
  // parked.
  //
  // Each Rust command claims only its own payload kind (`PendingLaunches::take_where`)
  // precisely because these three run concurrently: a kind-blind take would let this
  // one `Promise.all` consume a request and discard it. The detach read is the one
  // that does not clear (`cli_peek_detach`), for the reason recorded on the handler.
  const [path, url, detach] = await Promise.all([
    api.cliTakeOpenPath().catch(() => null),
    api.cliTakeCloneUrl().catch(() => null),
    api.cliPeekDetach().catch(() => null),
  ]);
  if (path) handlers.openPath(path);
  if (url) handlers.cloneUrl(url);
  // Last, and only when the window knows what to do with it: a main window has no
  // detach handler, and ignoring a payload it cannot act on beats opening a
  // half-understood pane in the wrong window.
  if (detach) handlers.detach?.(detach);
}

/**
 * Installs the listeners and collects any parked request. Returns the cleanup
 * function; call it from the effect that owns window-level concerns.
 *
 * Returns `undefined` when there is no desktop bridge, so a plain-browser preview
 * keeps working — the commands simply do not exist there.
 */
export function installLaunchRequests(handlers: LaunchHandlers): (() => void) | undefined {
  if (!isTauri()) return undefined;
  let disposed = false;
  const unlisten: Array<() => void> = [];

  void (async () => {
    const { listen } = await import('@tauri-apps/api/event');
    if (disposed) return;
    const pushes = await Promise.all([
      listen<string>('open-path', (event) => {
        if (event.payload) handlers.openPath(event.payload);
      }),
      listen<string>('clone-request', (event) => {
        if (event.payload) handlers.cloneUrl(event.payload);
      }),
      listen<ApiError>('launch-error', (event) => {
        if (event.payload) handlers.notice?.(event.payload);
      }),
    ]);
    if (disposed) {
      pushes.forEach((stop) => stop());
      return;
    }
    unlisten.push(...pushes);
    // Pulled after the listeners exist, so a second launch that lands during the
    // mount window is delivered by event rather than also being pulled here.
    await readParked(handlers);
  })().catch(() => {
    // No bridge commands available (browser preview or an older shell build):
    // launching still works, only the CLI hand-off is inert.
  });

  return () => {
    disposed = true;
    unlisten.forEach((stop) => stop());
  };
}
