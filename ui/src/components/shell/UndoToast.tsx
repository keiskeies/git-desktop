import { App as AntApp, Button } from 'antd';
import { useTranslation } from 'react-i18next';
import { copyTextSafe } from '../../lib/format';
import { useUiStore } from '../../store/uiStore';
import { useUndoStore } from '../../store/undoStore';
import { item, openMenuForEvent } from '../common/ContextMenu';

/**
 * 30-second undo affordance after checkout / reset / drop / reword / amend
 * (DESIGN.md 2.9.4). Rendered from the shell so any panel can offer it.
 */
export function UndoToast() {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const openDialog = useUiStore((state) => state.openDialog);
  const offer = useUndoStore((state) => state.offer);
  const busy = useUndoStore((state) => state.busy);
  const dismiss = useUndoStore((state) => state.dismiss);
  const undo = useUndoStore((state) => state.undo);

  if (!offer) return null;

  const action = t(`undo.${offer.kind}`, { defaultValue: offer.kind });
  const text = t('undo.toast', { action });

  const run = async () => {
    const result = await undo();
    if (result.ok) message.success(t('undo.done'));
    else {
      const key = result.messageKey ?? 'undo.failed';
      message.error(t(key, { defaultValue: key }));
    }
  };

  /**
   * Toast context menu (DESIGN.md 2.12.7 「Toast：Copy Message；Open Log；
   * Dismiss」). Every row re-runs an action that already exists (D52 ③ one-path
   * rule): Dismiss calls the same store action as the × button, and "Open Log"
   * runs the same `operationHistory` command as the palette.
   *
   * "Open Log" here is the Operation History, not the diagnostic log file that
   * the task center and the git console now reveal (`api.settingsOpenLog`). That
   * is a reading of the spec row, not an oversight: this toast appears directly
   * after checkout / reset / drop / reword / amend, so the person reading it is
   * asking "what just happened to my repository" — a question the record view
   * answers and a rotating `tracing` file does not. The file is what you reach
   * for when something *broke*, which is why it sits on the failure surfaces
   * instead. The earlier version of this comment justified the choice by claiming
   * no log file exists at all (`src-tauri/src/main.rs` installing the plugin with
   * no file target); that stopped being true when `src-tauri/src/logging.rs`
   * landed, and the reasoning stands without the false premise.
   *
   * All three rows are live whenever the toast is on screen, so nothing here
   * needs a disabled state.
   */
  const menu = (event: React.MouseEvent<HTMLDivElement>) => {
    openMenuForEvent(event, [
      item({ id: 'copy-message', label: t('undo.copyMessage'), onSelect: () => void copyTextSafe(text) }),
      item({
        id: 'open-log',
        label: t('palette.operationHistory'),
        onSelect: () => openDialog({ kind: 'operationHistory' }),
      }),
      item({ id: 'dismiss', label: t('undo.dismiss'), onSelect: dismiss }),
    ]);
  };

  return (
    <div className="ag-undo-toast" role="status" aria-live="polite" onContextMenu={menu}>
      <span className="ag-undo-toast-text">{text}</span>
      <Button size="small" type="primary" loading={busy} onClick={() => void run()}>
        {t('undo.button')}
      </Button>
      <button
        type="button"
        className="ag-undo-toast-close"
        aria-label={t('undo.dismiss')}
        title={t('undo.dismiss')}
        onClick={dismiss}
      >
        ×
      </button>
    </div>
  );
}
