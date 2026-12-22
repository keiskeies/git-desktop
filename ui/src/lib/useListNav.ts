import { useCallback, useEffect, useId, useRef, useState, type KeyboardEvent, type MouseEvent } from 'react';
import { edgeFor, edgeIndex, rowStepFor, stepList, viewportRows } from './listNav';

/**
 * The one tab stop + arrow-key highlight that DESIGN.md 2.12.8 requires of every
 * list («树/列表方向键 + Enter；Esc 逐层退出；Tab 在面板间移动焦点»).
 *
 * Why a hook and not a component: the lists in this app are structurally different
 * (a virtualized tree, a grid table with a header row, a card list with inline
 * buttons), and a shared `<AgList>` would have to grow a prop for every one of
 * those differences. What they *can* share is the keyboard contract, so that is
 * what lives here; each host keeps its own markup and spreads `containerProps` /
 * `rowProps` onto it.
 *
 * The arithmetic is `listNav.ts` — this file only decides *when* to call it:
 *
 * - **One tab stop, on the container.** Rows are reachable through
 *   `aria-activedescendant`, so a 300-row list is one Tab press rather than 300.
 *   This is the only reading of 「Tab 在面板间移动焦点」 that survives contact with a
 *   real listing, and it is the shape the repo chooser already used by hand.
 * - **Keys the list cannot answer are left un-prevented.** A `null` from
 *   `stepList` / `edgeIndex` means "not mine" — Escape in particular is never
 *   claimed here, because the dialog behind the list has to be able to close.
 * - **The page length and the row height are measured, never imported.** The
 *   height is read off the first destination row (`offsetHeight`), so the page
 *   stays correct under the density setting and the zoom setting, both of which
 *   this app exposes. The single TS row-height constant that exists
 *   (`CHANGE_ROW_HEIGHT`) is there because the virtualizer needs a number before
 *   paint; importing it here would make a CSS change silently lie to the Page keys.
 * - **The pointer moves the highlight without taking focus.** Clicking a row to
 *   open it must not blur the field the user was typing in; only the container
 *   itself is focused, and only when focus is not already inside the list.
 */
export interface UseListNavOptions {
  /** Physical row count, including any header/footnote rows the keys skip. */
  count: number;
  /** Rows the keys may stop on. Defaults to all of them. */
  isDestination?: (index: number) => boolean;
  /** Enter on the highlighted row. Omit for a list whose rows have no verb. */
  onActivate?: (index: number) => void;
  /**
   * Whether the row at `index` actually has a verb. Defaults to true.
   *
   * This exists because "navigable" and "actionable" are different questions: an
   * operation-history row is worth reading and therefore worth stepping to, but only
   * the newest one can be undone. Without this gate, Enter on a row with nothing to
   * do would consume the keystroke and the dialog behind the list could no longer be
   * dismissed with it — the same bubble-don't-swallow rule the arrow keys follow.
   */
  canActivate?: (index: number) => boolean;
  /**
   * Disable the bindings while the host is busy (loading, or an inline editor owns
   * the keys). The container stays focusable so Tab order does not shift.
   */
  disabled?: boolean;
}

export interface ListNavRowProps {
  id: string;
  /**
   * The highlight, which for a highlight-only list *is* the AT-level selection: a
   * single-select listbox moves its selection with `aria-activedescendant`, so this
   * default is the honest value.
   *
   * A surface with its own selection (the stash viewer's chosen file, the file
   * history's multi-pick) spreads `rowProps` first and then writes its own
   * `aria-selected` — with a later spread the host's value wins, and the two
   * meanings stay separate: this attribute is the user's selection, the
   * container's `aria-activedescendant` is where the arrow keys are, and the
   * `is-active` ring is the visual half of the second one.
   */
  'aria-selected': boolean;
  onMouseDown: (event: MouseEvent) => void;
}

export interface ListNav {
  /** Highlighted physical row, or `-1` when nothing is highlighted yet. */
  active: number;
  /** Move the highlight from the host (a mouse handler on a non-row target, a filter). */
  setActive: (index: number) => void;
  /** Spread on the scrolling container. Owns the single tab stop. */
  containerProps: {
    ref: (node: HTMLDivElement | null) => void;
    tabIndex: number;
    'aria-activedescendant': string | undefined;
    'data-ag-row-nav': '';
    onKeyDown: (event: KeyboardEvent<HTMLDivElement>) => void;
  };
  /** Spread on each row; `isActive` is the returned `active`, passed back for the class name. */
  rowProps: (index: number) => ListNavRowProps;
  /** True when `index` is the highlighted row. */
  isActive: (index: number) => boolean;
}

/** Every row is a destination — the flat-list default. */
const allRows = (): boolean => true;

/**
 * The keys that must reach a control inside a row untouched.
 *
 * Rows in this app contain real controls (the reflog and stash rows each carry a
 * menu button), and a container-level `onKeyDown` fires for events targeted at a
 * descendant too. Space on a focused button is a button press; stealing it would
 * mean the row's checkbox-style highlight silently wins over the widget the user
 * deliberately tabbed into. Arrow keys are *not* in this list: the pointer or Tab
 * may have landed on a button while the user is still walking the list, and the
 * listing has to stay walkable from there.
 */
const CONTROL_KEYS = new Set([' ', 'Enter']);

/** Focus sits in a place that owns text editing or its own keystrokes. */
function ownsKeys(node: EventTarget | null): boolean {
  if (!(node instanceof HTMLElement)) return false;
  if (node.isContentEditable) return true;
  const tag = node.tagName;
  return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT';
}

export function useListNav({
  count,
  isDestination = allRows,
  onActivate,
  canActivate = allRows,
  disabled,
}: UseListNavOptions): ListNav {
  const [active, setActive] = useState(-1);
  const containerRef = useRef<HTMLDivElement | null>(null);
  // ARIA ids must be unique in the document, and dialogs in this app can stack
  // (the stash viewer opens the file-history dialog). `useId` is React's answer
  // and it survives remounts, so no per-instance counter is needed.
  const idBase = useId();
  const rowId = (index: number): string => `${idBase}-row-${index}`;

  // A refresh, a filter or a page can shrink the listing under the highlight; an
  // index that now points past the end has no row to render, so the highlight
  // starts over rather than pointing at nothing.
  useEffect(() => {
    setActive((current) => (current >= count ? -1 : current));
  }, [count]);

  // Keep the highlighted row inside the scroll box. `block: 'nearest'` means a key
  // that lands on an already-visible row does not move the viewport at all — the
  // listing must not jump while the user is reading it.
  useEffect(() => {
    if (active < 0) return;
    const row = containerRef.current?.children[active] as HTMLElement | undefined;
    row?.scrollIntoView({ block: 'nearest' });
  }, [active]);

  /** Read the page length from the element that actually scrolls. */
  const pageRows = (): number => {
    const container = containerRef.current;
    if (!container) return 1;
    // The first destination row is the representative one: a leading header row is
    // not the height a page key advances past.
    let first = -1;
    for (let index = 0; index < count; index += 1) {
      if (isDestination(index)) {
        first = index;
        break;
      }
    }
    const rowHeight = first >= 0 ? ((container.children[first] as HTMLElement | undefined)?.offsetHeight ?? 0) : 0;
    return viewportRows(container.clientHeight, rowHeight);
  };

  const onKeyDown = useCallback(
    (event: KeyboardEvent<HTMLDivElement>) => {
      // A menu, nested dialog or the palette already owns the keystroke.
      if (disabled || event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
      // `target` and not `activeElement`: React's synthetic event carries the
      // element the keystroke is actually addressed to, which is what distinguishes
      // "the list has focus" from "a widget inside a row has focus".
      const target = event.target;
      if (ownsKeys(target)) return;
      const onControl = target instanceof HTMLElement && target !== containerRef.current && CONTROL_KEYS.has(event.key);
      if (onControl) return;
      const step = rowStepFor(event.key, pageRows());
      if (step !== null) {
        const next = stepList(count, isDestination, active, step);
        if (next === null) return;
        event.preventDefault();
        setActive(next);
        return;
      }
      const edge = edgeFor(event.key);
      if (edge !== null) {
        const next = edgeIndex(count, isDestination, edge);
        if (next === null) return;
        event.preventDefault();
        setActive(next);
        return;
      }
      if (event.key === 'Enter' && onActivate) {
        if (active < 0 || !isDestination(active)) return;
        if (!canActivate(active)) return;
        event.preventDefault();
        onActivate(active);
      }
      // Escape, Tab and the horizontal arrows fall through on purpose: the row
      // stepper has no claim on them and the host (or the dialog behind the list)
      // does.
    },
    // `pageRows` and `isDestination` are read fresh on every key press rather than
    // captured, so a host may pass an inline closure without re-binding the handler.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [active, canActivate, count, disabled, isDestination, onActivate],
  );

  const rowProps = useCallback(
    (index: number): ListNavRowProps => ({
      id: rowId(index),
      'aria-selected': index === active,
      // `onMouseDown` rather than `onClick`: the highlight should follow the
      // pointer the moment the row is pressed, so the arrow keys that follow
      // continue from the row the user just touched.
      onMouseDown: (event: MouseEvent) => {
        setActive(index);
        const tree = containerRef.current;
        // `contains` guard: a click inside a menu or dialog rendered into the
        // list's subtree must not drag focus back into the list. No
        // `preventDefault`, so a click never blurs the field being typed in.
        if (tree && !tree.contains(document.activeElement) && event.button === 0) {
          tree.focus({ preventScroll: true });
        }
      },
    }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [active, idBase],
  );

  return {
    active,
    setActive,
    containerProps: {
      ref: (node: HTMLDivElement | null) => {
        containerRef.current = node;
      },
      // A focusable container is the whole point of the contract, so `disabled`
      // suppresses the keys and not the tab stop: removing it would shift Tab order
      // out from under a keyboard user mid-flow.
      tabIndex: 0,
      'aria-activedescendant': active >= 0 && active < count ? rowId(active) : undefined,
      'data-ag-row-nav': '',
      onKeyDown,
    },
    rowProps,
    isActive: (index: number) => index === active,
  };
}
