import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { DownOutlined } from '@ant-design/icons';

/**
 * One filter in the log toolbar, in the reference's shape (D177).
 *
 * The reference never shows a filter's *count*: a chip reads 「分支」 while it
 * narrows nothing, and 「分支: master ×」 once it does. The count ("2") was the
 * earlier answer and it named nothing — a reader could see that two branches were
 * in scope and still not know which, so the value had to be restated somewhere
 * else on screen (a second bar below the toolbar), which then contradicted the
 * chip whenever the two were built from different state.
 *
 * What the states mean here:
 *  - `value === null` — inert filter: label + caret, the caret promising a menu.
 *  - `value !== null` — live filter: `label：value` plus a × that clears *this*
 *    filter only. No caret: with the value on screen the chip already says it is
 *    set, and the reference spends the width on the value instead of the arrow.
 *
 * The label and the value are separate spans because the pane folds the label
 * away when it runs out of room (D172) — and it must fold the label, never the
 * value: 「⑂ main ×」 still answers "narrowed to what", while 「⑂」 alone would
 * drop the one fact the chip exists for.
 */
export interface FilterChipProps {
  icon: ReactNode;
  /** The filter's own name: 分支 / 用户 / 日期 / 路径. */
  label: string;
  /** The current value, or `null` when the filter narrows nothing. */
  value: string | null;
  /** Hover text. Carries the full value when the visible one is elided. */
  title: string;
  /** Accessible name of the × — what clearing this filter will do. */
  clearLabel: string;
  onOpen: (anchor: HTMLElement) => void;
  onClear: () => void;
  /** Set by the popover-owned filters, whose panel is anchored to the chip. */
  expanded?: boolean;
}

export function FilterChip({ icon, label, value, title, clearLabel, onOpen, onClear, expanded }: FilterChipProps) {
  const { t } = useTranslation();
  const set = value !== null;
  return (
    <span className={`ag-filter-chip${set ? ' is-set' : ''}`}>
      <button
        type="button"
        className="ag-toolbar-text-btn"
        onClick={(event) => onOpen(event.currentTarget)}
        title={title}
        aria-expanded={expanded}
      >
        {/* The icon is the label's stand-in, so it is hidden while the label is
            printed and appears when the label folds (D181) — one word, one glyph
            budget, in either state. */}
        <span className="ag-filter-icon">{icon}</span>
        <span className="ag-filter-label">
          {label}
          {/* The separator belongs to the label, so folding the label for width
              takes the colon with it: a chip that kept `：main` would read as a
              fragment. */}
          {set ? t('log.filterSep') : null}
        </span>
        {set ? (
          <span className="ag-filter-value" title={title}>
            {value}
          </span>
        ) : null}
        {set ? null : <DownOutlined className="ag-caret" />}
      </button>
      {set ? (
        <button
          type="button"
          className="ag-filter-clear"
          // The × must clear and nothing else. Two of these chips are the trigger
          // of a popover anchored to their wrapper, so an un-stopped click would
          // also toggle that panel open — clearing a filter and being handed an
          // empty panel for it.
          onClick={(event) => {
            event.stopPropagation();
            onClear();
          }}
          title={clearLabel}
          aria-label={clearLabel}
        >
          ×
        </button>
      ) : null}
    </span>
  );
}
