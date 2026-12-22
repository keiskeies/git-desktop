import { useCallback, useRef } from 'react';

/** Arrow-key resize step = one grid unit (token `--ag-space-4` = 16px, DESIGN.md 5.2 spacing scale). */
const KEYBOARD_STEP = 16;

/**
 * The direction a drag (or an arrow key) must travel for the sized value to
 * GROW — the handle's one geometric declaration (D213). The old API took an
 * `invert` boolean, which describes a sign, not a side: call sites copied it
 * from a neighbour without checking which side of the handle the sized region
 * sits on, and the details-pane divider dragged backwards (D212 shipped it,
 * D213 replaced it). The value's far edge is anchored, so the handle — the
 * region's near edge — travels away from the region as it grows, and that is
 * the direction to declare:
 *   'up'    region BELOW the handle (its top edge)  — the log under a row splitter, and
 *                                          the commit-message box under its top-border handle (D214)
 *   'down'  region ABOVE the handle (its bottom edge) — the details file list, whose
 *                                          bottom edge the details-pane divider is
 *   'left'  region RIGHT of the handle (its left edge) — the details column at the right
 *   'right' region LEFT of the handle (its right edge) — the branch tree at the left
 */
export type GrowthDirection = 'up' | 'down' | 'left' | 'right';

export interface ResizeHandleProps {
  /** Fixes the handle's orientation AND every sign; see GrowthDirection (D213). */
  growsTowards: GrowthDirection;
  value: number;
  min: number;
  max: number;
  onChange: (value: number) => void;
  onReset: () => void;
  label: string;
}

/** Screen coordinates grow toward the bottom-right, so each direction has a
 * fixed sign. The pointer delta and the arrow keys read this one vocabulary —
 * while `invert` existed the key handler ignored it entirely, so the pointer
 * and the keyboard could disagree about which way is bigger on one handle. */
const GROWTH_SIGN: Record<GrowthDirection, number> = { down: 1, right: 1, up: -1, left: -1 };

/** 'vertical' is the column splitter (dragged along X), 'horizontal' the row
 * splitter (dragged along Y) — the axis vocabulary the CSS classes use. */
const AXIS: Record<GrowthDirection, 'vertical' | 'horizontal'> = {
  left: 'vertical',
  right: 'vertical',
  up: 'horizontal',
  down: 'horizontal',
};

const OPPOSITE: Record<GrowthDirection, GrowthDirection> = { up: 'down', down: 'up', left: 'right', right: 'left' };

/** The growth side's arrow key, derived from the same word as the sign (D213). */
const KEY: Record<GrowthDirection, string> = {
  up: 'ArrowUp',
  down: 'ArrowDown',
  left: 'ArrowLeft',
  right: 'ArrowRight',
};

export function ResizeHandle({ growsTowards, value, min, max, onChange, onReset, label }: ResizeHandleProps) {
  const orientation = AXIS[growsTowards];
  const sign = GROWTH_SIGN[growsTowards];
  const drag = useRef<{ start: number; startValue: number } | null>(null);

  const onPointerDown = useCallback(
    (event: React.PointerEvent<HTMLDivElement>) => {
      if (event.button !== 0) return;
      event.preventDefault();
      event.currentTarget.setPointerCapture(event.pointerId);
      drag.current = {
        start: orientation === 'vertical' ? event.clientX : event.clientY,
        startValue: value,
      };
      document.body.classList.add(orientation === 'vertical' ? 'ag-resizing-col' : 'ag-resizing-row');
    },
    [orientation, value],
  );

  const onPointerMove = useCallback(
    (event: React.PointerEvent<HTMLDivElement>) => {
      if (!drag.current) return;
      const current = orientation === 'vertical' ? event.clientX : event.clientY;
      const delta = current - drag.current.start;
      const raw = drag.current.startValue + delta * sign;
      onChange(Math.min(max, Math.max(min, Math.round(raw))));
    },
    [max, min, onChange, orientation, sign],
  );

  const stop = useCallback(() => {
    drag.current = null;
    document.body.classList.remove('ag-resizing-col', 'ag-resizing-row');
  }, []);

  const onKeyDown = useCallback(
    (event: React.KeyboardEvent<HTMLDivElement>) => {
      // The increase key IS the growth direction's arrow and the decrease key
      // its opposite — the same single source as the pointer table (D213).
      const increase = KEY[growsTowards];
      const decrease = KEY[OPPOSITE[growsTowards]];
      if (event.key === decrease) {
        event.preventDefault();
        onChange(Math.max(min, value - KEYBOARD_STEP));
      } else if (event.key === increase) {
        event.preventDefault();
        onChange(Math.min(max, value + KEYBOARD_STEP));
      } else if (event.key === 'Home') {
        event.preventDefault();
        onChange(min);
      } else if (event.key === 'End') {
        event.preventDefault();
        onChange(max);
      } else if (event.key === 'Enter') {
        event.preventDefault();
        onReset();
      }
    },
    [growsTowards, max, min, onChange, onReset, value],
  );

  return (
    <div
      className={`ag-split-handle is-${orientation}`}
      role="separator"
      aria-orientation={orientation}
      aria-label={label}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={Math.round(value)}
      tabIndex={0}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={stop}
      onPointerCancel={stop}
      onDoubleClick={onReset}
      onKeyDown={onKeyDown}
    >
      <span className="ag-split-grip" aria-hidden="true" />
    </div>
  );
}
