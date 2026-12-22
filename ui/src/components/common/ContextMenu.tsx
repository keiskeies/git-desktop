import { useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { displayShortcut } from '../../lib/platform';

export interface MenuItemEntry {
  type: 'item';
  id: string;
  label: string;
  icon?: ReactNode;
  shortcut?: string;
  disabled?: boolean;
  danger?: boolean;
  checked?: boolean;
  /** Disabled reason, appended to the label and exposed to screen readers. */
  hint?: string;
  /** Nested panel, rendered as a flyout. Such an item never fires `onSelect`. */
  children?: MenuEntry[];
  onSelect?: () => void;
}

export interface MenuSeparatorEntry {
  type: 'separator';
}

export type MenuEntry = MenuItemEntry | MenuSeparatorEntry;

export function item(entry: Omit<MenuItemEntry, 'type'>): MenuItemEntry {
  return { type: 'item', ...entry };
}

export function separator(): MenuSeparatorEntry {
  return { type: 'separator' };
}

interface MenuState {
  open: boolean;
  x: number;
  y: number;
  entries: MenuEntry[];
  returnFocus: HTMLElement | null;
}

const CLOSED: MenuState = { open: false, x: 0, y: 0, entries: [], returnFocus: null };

let state: MenuState = CLOSED;
const listeners = new Set<() => void>();

function emit(next: MenuState): void {
  state = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function getSnapshot(): MenuState {
  return state;
}

/** Opens the DOM menu at viewport coordinates (cursor + 2px per 2.12.1). */
export function openMenuAt(x: number, y: number, entries: MenuEntry[], returnFocus?: HTMLElement | null): void {
  if (entries.length === 0) return;
  emit({
    open: true,
    x,
    y,
    entries,
    returnFocus: returnFocus ?? (document.activeElement instanceof HTMLElement ? document.activeElement : null),
  });
}

/** Opens below an anchor element (toolbar dropdown), flipping handled by host. */
export function openMenuForAnchor(anchor: HTMLElement, entries: MenuEntry[]): void {
  const rect = anchor.getBoundingClientRect();
  openMenuAt(rect.left, rect.bottom + 2, entries, anchor);
}

export function openMenuForEvent(event: { clientX: number; clientY: number; preventDefault: () => void }, entries: MenuEntry[]): void {
  event.preventDefault();
  openMenuAt(event.clientX + 2, event.clientY + 2, entries);
}

export function closeMenu(): void {
  const focus = state.returnFocus;
  emit(CLOSED);
  if (focus && document.contains(focus)) focus.focus({ preventScroll: true });
}

/** Keep panels off the window edge (2.12.1). */
const VIEWPORT_MARGIN = 8;
/** Letter-match window for jump-to-label typing; matches the shell convention of ~half a second. */
const TYPEAHEAD_MS = 500;
/**
 * Gap between a parent panel and its flyout, same 2px seam as the anchor/cursor
 * offsets above so nested panels read as one surface.
 */
const SUBMENU_GAP = 2;

interface PanelProps {
  entries: MenuEntry[];
  /** Requested top-left in viewport coordinates; flipped if it would overflow. */
  x: number;
  y: number;
  /** Root only: paints through the portal and owns global dismiss listeners. */
  isRoot?: boolean;
  /**
   * Nested panels only: the parent panel's left edge. A flyout that does not
   * fit to the right of its row opens clear of the parent panel, hanging to
   * its LEFT — pressing it against the parent (or letting it poke out below)
   * reads as one smeared blob, which is how the title-bar language flyout
   * looked at the window's right edge.
   */
  flipAgainst?: number;
  onDismiss?: () => void;
}

function enabledIndexes(items: MenuItemEntry[]): number[] {
  return items.map((entry, index) => ({ entry, index })).filter(({ entry }) => !entry.disabled).map(({ index }) => index);
}

function MenuPanel({ entries, x, y, isRoot = false, flipAgainst, onDismiss }: PanelProps): ReactNode {
  const panelRef = useRef<HTMLDivElement | null>(null);
  const itemRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const [position, setPosition] = useState({ x, y });
  const [activeIndex, setActiveIndex] = useState(-1);
  const [openChild, setOpenChild] = useState<number | null>(null);
  const typeahead = useRef<{ buffer: string; at: number }>({ buffer: '', at: 0 });

  const items = entries.filter((entry): entry is MenuItemEntry => entry.type === 'item');

  const dismiss = useCallback(() => {
    if (isRoot) closeMenu();
    else onDismiss?.();
  }, [isRoot, onDismiss]);

  const closeChild = useCallback(
    (refocusParent: boolean) => {
      setOpenChild(null);
      if (refocusParent) panelRef.current?.focus({ preventScroll: true });
    },
    [],
  );

  const openChildAt = useCallback((itemIndex: number) => {
    setActiveIndex(itemIndex);
    setOpenChild(itemIndex);
  }, []);

  useLayoutEffect(() => {
    const node = panelRef.current;
    if (!node) return;
    const rect = node.getBoundingClientRect();
    let nextX = x;
    let nextY = y;
    if (nextX + rect.width > window.innerWidth - VIEWPORT_MARGIN) {
      // A nested panel hangs clear of the parent's LEFT edge (not on top of
      // it — see flipAgainst); the root pulls leftwards from the pointer,
      // which is where the user expects the anchor.
      nextX =
        flipAgainst !== undefined
          ? Math.max(VIEWPORT_MARGIN, flipAgainst - rect.width - SUBMENU_GAP * 2)
          : Math.max(VIEWPORT_MARGIN, x - rect.width - 4);
    }
    if (nextY + rect.height > window.innerHeight - VIEWPORT_MARGIN) {
      nextY = Math.max(VIEWPORT_MARGIN, window.innerHeight - rect.height - VIEWPORT_MARGIN);
    }
    setPosition({ x: nextX, y: nextY });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [x, y, entries]);

  useEffect(() => {
    panelRef.current?.focus({ preventScroll: true });
  }, []);

  useEffect(() => {
    if (!isRoot) return;
    const onPointerDown = (event: PointerEvent) => {
      // Nested panels are DOM descendants, so one containment check covers them.
      if (panelRef.current && !panelRef.current.contains(event.target as Node)) closeMenu();
    };
    const onBlur = () => closeMenu();
    const onResize = () => closeMenu();
    const onScroll = () => closeMenu();
    window.addEventListener('pointerdown', onPointerDown, true);
    window.addEventListener('blur', onBlur);
    window.addEventListener('resize', onResize);
    window.addEventListener('scroll', onScroll, true);
    return () => {
      window.removeEventListener('pointerdown', onPointerDown, true);
      window.removeEventListener('blur', onBlur);
      window.removeEventListener('resize', onResize);
      window.removeEventListener('scroll', onScroll, true);
    };
  }, [isRoot]);

  const run = useCallback(
    (entry: MenuItemEntry, itemIndex: number) => {
      if (entry.disabled) return;
      if (entry.children && entry.children.length > 0) {
        openChildAt(itemIndex);
        return;
      }
      if (isRoot) closeMenu();
      else dismiss();
      entry.onSelect?.();
    },
    [dismiss, isRoot, openChildAt],
  );

  const move = useCallback(
    (direction: 1 | -1) => {
      const enabled = enabledIndexes(items);
      if (enabled.length === 0) return;
      const current = enabled.indexOf(activeIndex);
      const next = enabled[(current + direction + enabled.length) % enabled.length];
      setActiveIndex(next);
      if (openChild !== null) {
        const entry = items[next];
        if (entry?.children && entry.children.length > 0) setOpenChild(next);
        else closeChild(false);
      }
    },
    [activeIndex, closeChild, items, openChild],
  );

  const onKeyDown = useCallback(
    (event: React.KeyboardEvent<HTMLDivElement>) => {
      if (event.target !== panelRef.current) return;
      // A nested panel owns its own keys; the parent must not also act on them.
      event.stopPropagation();
      const active = items[activeIndex];
      if (event.key === 'Escape') {
        event.preventDefault();
        if (openChild !== null) closeChild(true);
        else dismiss();
        return;
      }
      if (event.key === 'ArrowDown') {
        event.preventDefault();
        move(1);
        return;
      }
      if (event.key === 'ArrowUp') {
        event.preventDefault();
        move(-1);
        return;
      }
      if (event.key === 'ArrowRight') {
        if (active?.children && active.children.length > 0 && !active.disabled) {
          event.preventDefault();
          openChildAt(activeIndex);
        }
        return;
      }
      if (event.key === 'ArrowLeft') {
        if (openChild !== null) {
          event.preventDefault();
          closeChild(true);
        } else if (!isRoot) {
          event.preventDefault();
          dismiss();
        }
        return;
      }
      if (event.key === 'Home') {
        event.preventDefault();
        const first = enabledIndexes(items)[0];
        if (first !== undefined) setActiveIndex(first);
        return;
      }
      if (event.key === 'End') {
        event.preventDefault();
        const enabled = enabledIndexes(items);
        const last = enabled[enabled.length - 1];
        if (last !== undefined) setActiveIndex(last);
        return;
      }
      if (event.key === 'Enter' || event.key === ' ') {
        event.preventDefault();
        if (active) run(active, activeIndex);
        return;
      }
      if (event.key === 'Tab') {
        event.preventDefault();
        closeMenu();
        return;
      }
      if (event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey) {
        const now = Date.now();
        const buffer = now - typeahead.current.at > TYPEAHEAD_MS ? event.key : typeahead.current.buffer + event.key;
        typeahead.current = { buffer, at: now };
        const needle = buffer.toLowerCase();
        const match = items.findIndex((entry) => !entry.disabled && entry.label.toLowerCase().startsWith(needle));
        if (match >= 0) setActiveIndex(match);
      }
    },
    [activeIndex, closeChild, dismiss, isRoot, items, move, openChild, openChildAt, run],
  );

  const childEntry = openChild === null ? null : items[openChild];
  const childAnchor = openChild === null ? null : itemRefs.current[openChild]?.getBoundingClientRect();

  return (
    <div
      ref={panelRef}
      className="ag-menu"
      role="menu"
      aria-orientation="vertical"
      tabIndex={-1}
      style={{ left: position.x, top: position.y }}
      onKeyDown={onKeyDown}
      onContextMenu={(event) => event.preventDefault()}
    >
      {entries.map((entry, index) => {
        if (entry.type === 'separator') return <div key={`sep-${index}`} className="ag-menu-sep" role="separator" />;
        const itemIndex = items.indexOf(entry);
        const active = itemIndex === activeIndex;
        const hasChildren = Boolean(entry.children && entry.children.length > 0);
        return (
          <button
            key={entry.id}
            ref={(node) => {
              itemRefs.current[itemIndex] = node;
            }}
            type="button"
            role={entry.checked === undefined || hasChildren ? 'menuitem' : 'menuitemcheckbox'}
            aria-checked={!hasChildren && entry.checked !== undefined ? entry.checked : undefined}
            aria-haspopup={hasChildren ? 'true' : undefined}
            aria-expanded={hasChildren ? openChild === itemIndex : undefined}
            aria-disabled={entry.disabled || undefined}
            title={entry.hint}
            tabIndex={-1}
            className={[
              'ag-menu-item',
              hasChildren ? 'is-submenu' : '',
              entry.danger ? 'is-danger' : '',
              active ? 'is-active' : '',
              entry.disabled ? 'is-disabled' : '',
            ]
              .filter(Boolean)
              .join(' ')}
            onPointerEnter={() => {
              setActiveIndex(itemIndex);
              // Hover never OPENS a flyout — opening is a click (or Enter/→).
              // But once one panel is open, sweeping the pointer along the rows
              // moves it with the pointer, which is how shell menus behave
              // inside an open menu.
              if (openChild !== null && openChild !== itemIndex) {
                if (hasChildren && !entry.disabled) setOpenChild(itemIndex);
                else setOpenChild(null);
              }
            }}
            onClick={() => run(entry, itemIndex)}
          >
            <span className="ag-menu-check" aria-hidden="true">
              {entry.checked ? '✓' : entry.icon ?? ''}
            </span>
            <span className="ag-menu-label">
              {entry.label}
              {entry.disabled && entry.hint ? <span className="ag-menu-hint"> ({entry.hint})</span> : null}
            </span>
            {entry.shortcut ? <span className="ag-menu-shortcut">{displayShortcut(entry.shortcut)}</span> : null}
          </button>
        );
      })}
      {childEntry && childAnchor ? (
        <MenuPanel
          key={childEntry.id}
          entries={childEntry.children ?? []}
          x={childAnchor.right + SUBMENU_GAP}
          y={childAnchor.top}
          flipAgainst={panelRef.current?.getBoundingClientRect().left}
          onDismiss={() => closeChild(true)}
        />
      ) : null}
    </div>
  );
}

export function ContextMenuHost(): ReactNode {
  const snapshot = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  if (!snapshot.open) return null;
  return createPortal(
    <MenuPanel entries={snapshot.entries} x={snapshot.x} y={snapshot.y} isRoot />,
    document.body,
  );
}
