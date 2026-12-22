import type { ReactNode } from 'react';

export interface DialogBodyProps {
  children: ReactNode;
  /** Enter confirms (DESIGN.md 2.8); textareas and buttons keep native keys. */
  onSubmit?: () => void;
  className?: string;
}

export function DialogBody({ children, onSubmit, className }: DialogBodyProps) {
  return (
    <div
      className={['ag-dialog-body', className ?? ''].filter(Boolean).join(' ')}
      onKeyDown={(event) => {
        if (!onSubmit || event.key !== 'Enter' || event.shiftKey || event.nativeEvent.isComposing) return;
        const target = event.target as HTMLElement;
        if (target.tagName === 'TEXTAREA' || target.tagName === 'BUTTON') return;
        if (target.closest('[data-enter-skip]')) return;
        event.preventDefault();
        onSubmit();
      }}
    >
      {children}
    </div>
  );
}

export function Field({
  label,
  hint,
  children,
  error,
}: {
  label: string;
  hint?: string;
  children: ReactNode;
  error?: string | null;
}) {
  return (
    <div className="ag-field">
      <div className="ag-field-label">
        {label}
      </div>
      {children}
      {hint ? <div className="ag-field-hint">{hint}</div> : null}
      {error ? <div className="ag-form-error">{error}</div> : null}
    </div>
  );
}

export interface OptionRowProps {
  checked: boolean;
  label: string;
  description?: string;
  disabled?: boolean;
  disabledReason?: string;
  onToggle: (checked: boolean) => void;
}

/** Magit-style transient option row (DESIGN.md 2.9.6): label + explanation. */
export function OptionRow({ checked, label, description, disabled, disabledReason, onToggle }: OptionRowProps) {
  return (
    <button
      type="button"
      role="checkbox"
      aria-checked={checked}
      aria-disabled={disabled || undefined}
      className={['ag-option-row', checked ? 'is-checked' : '', disabled ? 'is-disabled' : '']
        .filter(Boolean)
        .join(' ')}
      disabled={disabled}
      title={disabled ? disabledReason : undefined}
      onClick={() => onToggle(!checked)}
    >
      <span className="ag-option-box" aria-hidden="true">
        {checked ? '✓' : ''}
      </span>
      <span className="ag-option-text">
        <span className="ag-option-label">{label}</span>
        {description ? <span className="ag-option-desc">{description}</span> : null}
        {disabled && disabledReason ? <span className="ag-option-desc">{disabledReason}</span> : null}
      </span>
    </button>
  );
}

/**
 * Inline failure note for a dialog.
 *
 * `detail` is the engine's unlocalisable half of the answer (see
 * `messageDetailOf`): the path, selector or value the refusal named. It is a
 * separate line rather than interpolated into the sentence because the engine
 * joins multi-path details with commas — inline, they would break the localised
 * sentence's punctuation in every locale, and they need to stay selectable so a
 * path can be copied.
 */
export function DialogError({ text, detail }: { text: string | null; detail?: string | null }) {
  if (!text) return null;
  return (
    <div className="ag-form-error" role="alert">
      {text}
      {detail ? <div className="ag-form-error-detail">{detail}</div> : null}
    </div>
  );
}
