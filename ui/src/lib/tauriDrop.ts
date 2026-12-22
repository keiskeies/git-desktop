import { useEffect, useRef, useState } from 'react';
import { isTauri } from '../api/commands';

/**
 * Tauri v2 drag-drop payloads carry real filesystem paths (HTML5 does not), and
 * every `onDragDropEvent` listener of the webview receives every event — there is
 * no `stopPropagation` at this level. So a surface that wants to own the drop
 * (the open-repository dialog, D209) cannot cancel the window-level handler in
 * App.tsx; it *claims* the drop instead, and the global handler asks
 * `folderDropClaimed()` and stands down. Counting, not a boolean, because two
 * mounted surfaces would otherwise release each other's claim on unmount.
 */
let claims = 0;

/** True while at least one surface has claimed folder drops (see above). */
export function folderDropClaimed(): boolean {
  return claims > 0;
}

export interface TauriFolderDropOptions {
  /** Attach the listener only while true (default true). */
  when?: boolean;
  /** While attached, suppress the window-level drop handler (App.tsx). */
  claim?: boolean;
}

export function useTauriFolderDrop(
  onFolder: (path: string) => void,
  options: TauriFolderDropOptions = {},
): boolean {
  const { when = true, claim = false } = options;
  const [dragging, setDragging] = useState(false);
  // A ref, not a dependency: the callback changes on every render of a component
  // that builds it inline, and re-attaching the listener mid-drag would drop the
  // `enter` that set `dragging` and strand the highlight.
  const handler = useRef(onFolder);
  handler.current = onFolder;
  useEffect(() => {
    if (!when || !isTauri()) return;
    let disposed = false;
    let unlisten: (() => void) | null = null;
    if (claim) claims += 1;
    void (async () => {
      try {
        const webview = await import('@tauri-apps/api/webview');
        const stop = await webview.getCurrentWebview().onDragDropEvent((event) => {
          // Payload is a Tauri-tagged union; narrow with a local escape hatch.
          const payload = event.payload as unknown as { type: string; paths?: string[] };
          if (payload.type === 'enter' || payload.type === 'over') setDragging(true);
          if (payload.type === 'leave') setDragging(false);
          if (payload.type === 'drop') {
            setDragging(false);
            const path = payload.paths?.[0];
            if (path) handler.current(path);
          }
        });
        if (disposed) stop();
        else unlisten = stop;
      } catch {
        /* drag-drop listener unavailable in this shell build */
      }
    })();
    return () => {
      disposed = true;
      if (claim) claims -= 1;
      setDragging(false);
      try {
        unlisten?.();
      } catch {
        /* the shell may already be gone */
      }
    };
  }, [when, claim]);
  return dragging;
}
