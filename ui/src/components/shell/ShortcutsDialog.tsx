import { Modal } from 'antd';
import { useTranslation } from 'react-i18next';
import { formatCombo, shortcutGroups, type ShortcutGroup } from '../../lib/shortcuts';

/**
 * The `?` reference dialog (DESIGN.md 2.3 「? | 帮助 / 快捷键参考」, and 572
 * 「快捷键：由命令注册表统一提供并按平台显示」). It renders lib/shortcuts.ts
 * verbatim — every row that table holds, grouped, with platform glyphs from
 * `formatCombo` — and that directness is the point: the dialog cannot advertise
 * a dead key or a drifted chord, because there is no second list to drift.
 *
 * Read-only, so no row needs focus: keyboard operation is the modal contract
 * itself (the palette's own focus trap keeps arrow keys for the list-scroll
 * container, Esc closes through `onCancel`, and the dialog is reachable by
 * keyboard because `?` is). Styling reuses the palette overlay-list tokens via
 * the `.ag-shortcuts-*` block in app.css; no new values.
 */

export interface ShortcutsDialogProps {
  open: boolean;
  onClose: () => void;
}

/** Static literals (not `t(`shortcuts.group${g}`)`) so check-i18n's literal scan sees every key. */
const GROUP_KEYS: Record<ShortcutGroup, string> = {
  global: 'shortcuts.groupGlobal',
  view: 'shortcuts.groupView',
  zoom: 'shortcuts.groupZoom',
  diff: 'shortcuts.groupDiff',
  commit: 'shortcuts.groupCommit',
};

export function ShortcutsDialog({ open, onClose }: ShortcutsDialogProps) {
  const { t } = useTranslation();
  return (
    <Modal
      open={open}
      title={t('shortcuts.title')}
      onCancel={onClose}
      footer={null}
      // 540 is the command palette's modal width (CommandPalette.tsx): this is
      // its read-only sibling — same label-left/key-right rows, same kbd chips
      // — so it takes the same geometry instead of minting a new number.
      width={540}
      destroyOnHidden
      className="ag-shortcuts-modal"
    >
      <div className="ag-shortcuts-list" tabIndex={0}>
        {shortcutGroups().map((section) => (
          <section key={section.group} className="ag-shortcuts-group" aria-label={t(GROUP_KEYS[section.group])}>
            <div className="ag-shortcuts-heading">{t(GROUP_KEYS[section.group])}</div>
            {section.bindings.map((binding) => (
              <div key={binding.id} className="ag-shortcuts-row">
                <span className="ag-shortcuts-label">{t(binding.labelKey)}</span>
                <kbd className="ag-kbd">{formatCombo(binding.combo)}</kbd>
              </div>
            ))}
          </section>
        ))}
      </div>
      <div className="ag-shortcuts-footer">{t('shortcuts.escToClose')}</div>
    </Modal>
  );
}
