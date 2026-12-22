import { useEffect, useRef } from 'react';
import type { RefObject } from 'react';

/**
 * Scroll synchronization for the split side-by-side view (DESIGN.md 2.3,
 * supersedes D33's one-shared-container premise). The view stacks three
 * viewport-height scrollers — left pane (blame/gutter/marker/code, DiffArea's
 * `scrollRef`), the band strip, and the right pane — so each code pane shows
 * its OWN bottom scrollbar, pinned to the pane's edge, sized by ITS OWN
 * content: the longer file gets the shorter thumb. That thumb inequality is
 * the requested signal, not a bug.
 *
 * Horizontal: offset identity, then clamp. "Left scrolls by N, right scrolls
 * by N" is the byte-offset identity the user asked for — the same offset lines
 * up the same column family of the two files, which is what makes the linked
 * scroll readable. A narrower lane simply stops at its own end
 * (`clampSyncedScroll`); the reverse direction is the same law.
 *
 * Vertical: all three strips hold the SAME row list at the same row height, so
 * their scroll ranges match and the vertical law is plain identity.
 *
 * The echo loop: writing a driven strip's scroll position fires ITS OWN
 * `scroll` event, whose handler would drive the source back. `lock` names the
 * strip currently DRIVING; an event from any other strip while the lock is
 * held is our own echo and is dropped. The lock clears on the next frame
 * (after the native writes settle) so a genuine follow-up drag re-acquires it.
 */
export interface ScrollLaneSync {
  /** Attach to the band strip (include checkboxes / change colours). */
  bandRef: RefObject<HTMLDivElement>;
  /** Attach to the right code pane. */
  rightRef: RefObject<HTMLDivElement>;
}

/**
 * Wire the band strip and the right pane to the spine (the left pane, which is
 * DiffArea's `scrollRef` — the element whose `scrollTop` the panel memoizes and
 * restores across refetches). Attach the returned refs and nothing else: the
 * effect binds the native `scroll` listeners itself, which keeps the React
 * render free of per-frame work and lets the browser coalesce the writes.
 *
 * `key` names the layout that produced the elements (wrap mode renders one
 * shared grid instead and attaches none of these refs); the effect re-binds
 * when it changes because the refs themselves keep their identity.
 */
export function useScrollLaneSync(
  spineRef: RefObject<HTMLDivElement>,
  key: 'split' | 'wrap',
): ScrollLaneSync {
  const bandRef = useRef<HTMLDivElement>(null);
  const rightRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const spine = spineRef.current;
    const band = bandRef.current;
    const right = rightRef.current;
    if (key !== 'split' || !spine || !band || !right) return;
    const strips: HTMLDivElement[] = [spine, band, right];
    let driver: EventTarget | null = null;

    const drive = (src: EventTarget) => {
      // This event is the echo of a write we just made; ignore it so handlers
      // cannot ping-pong.
      if (driver && driver !== src) return;
      driver = src;
      const top = (src as HTMLElement).scrollTop;
      for (const other of strips) {
        // Identical row stacks → identical scroll ranges: this is identity,
        // not a clamp.
        if (other !== src) other.scrollTop = top;
      }
      if (src === spine || src === right) {
        const lane = src === spine ? right : spine;
        const max = lane.scrollWidth - lane.clientWidth;
        lane.scrollLeft = clampSyncedScroll((src as HTMLElement).scrollLeft, max);
      }
      requestAnimationFrame(() => {
        if (driver === src) driver = null;
      });
    };

    const dispose = strips.map((strip) => {
      const handler = () => drive(strip);
      strip.addEventListener('scroll', handler, { passive: true });
      return () => strip.removeEventListener('scroll', handler);
    });
    return () => {
      for (const off of dispose) off();
    };
  }, [spineRef, key]);

  return { bandRef, rightRef };
}

/**
 * The whole horizontal law: offset identity, clamped at the driven lane's own
 * end. Exposed so a test can assert the mapping without a live layout.
 */
export const clampSyncedScroll = (source: number, dstNeed: number): number =>
  Math.min(source, Math.max(0, dstNeed));
