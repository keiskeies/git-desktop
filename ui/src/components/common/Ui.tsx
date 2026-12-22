import type { ReactNode } from 'react';
import { Tooltip } from 'antd';
import { displayShortcut } from '../../lib/platform';

export interface IconButtonProps {
  title: string;
  icon: ReactNode;
  onClick?: (event: React.MouseEvent<HTMLButtonElement>) => void;
  disabled?: boolean;
  active?: boolean;
  danger?: boolean;
  shortcut?: string;
  className?: string;
  ariaLabel?: string;
  id?: string;
  /** Extra tooltip text for disabled affordances (milestone notes). */
  hint?: string;
  /** Short badge (e.g. "S") marks an icon whose options are non-default. */
  badge?: string;
  /**
   * Roving-tabindex slot for toolbars (DESIGN.md 2.9.3 「Tab 在面板间移动焦点」):
   * a toolbar is one tab stop, so exactly one member carries 0 and the rest -1.
   * A plain button gets 0 from the browser; only the toolbar host knows which
   * member is the current stop, so the value stays a prop.
   */
  tabIndex?: number;
  onFocus?: () => void;
}

export function IconButton({
  title,
  icon,
  onClick,
  disabled,
  active,
  danger,
  shortcut,
  className,
  ariaLabel,
  id,
  hint,
  badge,
  tabIndex,
  onFocus,
}: IconButtonProps) {
  const tooltip = (
    <span className="ag-tooltip-content">
      {title}
      {shortcut ? <span className="ag-tooltip-shortcut">{displayShortcut(shortcut)}</span> : null}
      {hint ? <span className="ag-tooltip-hint">{hint}</span> : null}
    </span>
  );
  const button = (
    <button
      type="button"
      id={id}
      className={[
        'ag-icon-btn',
        active ? 'is-active' : '',
        danger ? 'is-danger' : '',
        className ?? '',
      ]
        .filter(Boolean)
        .join(' ')}
      aria-label={ariaLabel ?? title}
      aria-pressed={active}
      disabled={disabled}
      tabIndex={tabIndex}
      onFocus={onFocus}
      onClick={onClick}
    >
      {icon}
      {badge ? <span className="ag-icon-badge">{badge}</span> : null}
    </button>
  );
  return (
    <Tooltip title={tooltip} mouseEnterDelay={0.35} placement="bottom">
      {disabled ? <span className="ag-icon-btn-shell">{button}</span> : button}
    </Tooltip>
  );
}

export interface EmptyStateProps {
  icon?: ReactNode;
  title: string;
  /**
   * `ReactNode` rather than `string` because a refusal card sometimes has to
   * stack two kinds of text — its own sentence and one line the engine
   * measured — and joining them into a single string would lose the styling
   * difference that keeps the numbers from reading like part of the sentence.
   */
  hint?: ReactNode;
  action?: ReactNode;
  compact?: boolean;
}

export function EmptyState({ icon, title, hint, action, compact }: EmptyStateProps) {
  return (
    <div className={`ag-empty ${compact ? 'is-compact' : ''}`}>
      {icon ? <div className="ag-empty-icon">{icon}</div> : null}
      <div className="ag-empty-title">{title}</div>
      {hint ? <div className="ag-empty-hint">{hint}</div> : null}
      {action ? <div className="ag-empty-action">{action}</div> : null}
    </div>
  );
}

export function Kbd({ children }: { children: ReactNode }) {
  return <kbd className="ag-kbd">{children}</kbd>;
}

/**
 * The app's one expand/collapse glyph: IDEA's stacked chevron pair (D221).
 * It was once shared by the diff toolbar toggle and every tree caret
 * (D228); since round 165 the two change trees mount no caret at all —
 * clicking a folder row folds it — so the diff toolbar toggle is the only
 * mount left, and the tree history below is kept as provenance.
 *
 * Size: v4 (round 163) had stretched the arms to ~88% of the em box, but
 * that box-bleeding geometry mounted in the 16px tree caret column printed
 * 18x18 ink against the neighbouring AntD folder's 13x11 and the user read
 * the tree carets as "huge" (D242). The geometry is back to the v3
 * proportions — arms x 2..14, tips y 2/14 (75% of the em, the ratio AntD
 * outlined glyphs carry), 1.8-unit stroke — and "too small" is now
 * fixed where it actually lives: the toolbar `size` prop below, while the
 * tree caret keeps its 1em and matches its folder icon again.
 *
 * Toolbar balance: the user's two "too small" rounds were both about the
 * DIFF VIEWER's toolbar toggle, but every size bump so far landed on the
 * shared geometry, so what actually grew was the tree caret — and once v4
 * filled the em box the tree carets read "huge" next to their 13px folder
 * glyphs while the toolbar pair, pinned by the button's 16px font-size,
 * never left 16px. The fix therefore splits the two consumers instead of
 * moving one number: the toolbar call site pins `size` = 20px. The 75%
 * geometry then spans a 15px box — AntD's measured ink on that same toolbar
 * is 14-15px, so the pair matches the neighbours on ink while its 20px box
 * carries the presence a thin diagonal lacks; two rounds said 16px there
 * simply does not read. (The user's 2x capture measured every glyph on the
 * toolbar row: the boxed toggle printed 30x32 where its neighbours print
 * 28-30 — it was never the toolbar icon that had grown.)
 * the tree carets keep 1em = 16px, which on this geometry prints the ~13px
 * pair the user accepted from D229 through D240.
 *
 * Meaning: the states were reversed. The glyph says what the click DOES, as
 * every other toolbar toggle does: while content is folded it points OUTWARD
 * (⌃ over ⌄ — "spread it open"), while content is open the arms fold INWARD
 * until their vertices nearly touch, closing into a diamond — "squeeze it
 * back". That is the reading the user asked for, and every call site passes
 * `collapsed` so the glyph states it, never the row's open set.
 *
 * Round 165 removed it from ChangeTree and CommitDetailsPane entirely
 * (D243): `.ag-row-caret` now only serves RollbackDialog's text marker.
 */
export function ChevronPairIcon({ collapsed, size }: { collapsed: boolean; size?: number }) {
  const arms = collapsed
    ? ['M2 6.5L8 2 14 6.5', 'M2 9.5L8 14 14 9.5']
    : ['M2 2L8 6.5 14 2', 'M2 14L8 9.5 14 14'];
  return (
    <svg
      width={size ?? '1em'}
      height={size ?? '1em'}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {arms.map((d) => (
        <path key={d} d={d} />
      ))}
    </svg>
  );
}

export function StatusBadge({
  badge,
  className,
  title,
  ariaLabel,
}: {
  badge: string;
  className: string;
  title?: string;
  /**
   * Accessible name override. A `title` alone is not reliably announced, and
   * for the partial-staging badge (TASK-dual-counts §2.2) the tooltip carries
   * the whole message -- colour must never be the only channel (2.12, D52③),
   * so the badge states its meaning in words for assistive tech too.
   */
  ariaLabel?: string;
}) {
  return (
    <span
      className={`ag-status-badge ${className}`}
      title={title}
      // A `generic` span carrying only `aria-label` is dropped by some screen
      // readers; `role="img"` is the standard way to make a text alternative
      // stick. Only set when a label exists, so every other badge keeps the
      // exact DOM it had before.
      role={ariaLabel ? 'img' : undefined}
      aria-label={ariaLabel}
    >
      {badge}
    </span>
  );
}
