/**
 * Builds the input edit menu (DESIGN.md 2.12.1 「输入框：使用自定义编辑菜单
 * （Undo/Redo/Cut/Copy/Paste/Select All），按选区与剪贴板状态启停；密码框不提供
 * Copy」).
 *
 * Deliberately pure — no DOM, no store, no IPC — because 2.12.9 asks for a menu
 * snapshot test (项、顺序、禁用原因) per context. Availability comes in already
 * measured by {@link ./editCommands#editAvailability}; this file only decides how
 * that state is *presented*: which rows exist, in what order, and what a disabled
 * row says about itself.
 */

import { separator, type MenuEntry } from '../components/common/ContextMenu';
import { type EditAvailability, type EditCommand, type EditTarget } from './editCommands';
import type { PasteProbe } from './editCommands';

/**
 * Accelerators, in the platform-neutral `Ctrl` spelling that
 * {@link ./platform#displayShortcut} renders per OS — the same convention every
 * other menu in the app uses, so one table serves Windows, Linux and macOS.
 *
 * These are labels only: undo/redo/selectAll are handled by the engine's own
 * editing shortcuts (verified in the shipped Chromium family) and cut/copy/paste
 * are the platform's. Nothing here registers a key binding, which is what keeps
 * 2.12.1 「菜单只展示，不重复注册」 true for inputs too.
 */
export const EDIT_SHORTCUTS: Record<EditCommand, string> = {
  undo: 'Ctrl+Z',
  redo: 'Ctrl+Shift+Z',
  cut: 'Ctrl+X',
  copy: 'Ctrl+C',
  paste: 'Ctrl+V',
  selectAll: 'Ctrl+A',
};

/** Menu group boundaries: history, then the clipboard, then the selection. */
const EDIT_GROUPS: readonly (readonly EditCommand[])[] = [
  ['undo', 'redo'],
  ['cut', 'copy', 'paste'],
  ['selectAll'],
];

export type Translate = (key: string) => string;

export interface EditMenuContext {
  target: EditTarget;
  availability: EditAvailability;
  /** Result of {@link ./editCommands#probePaste}, captured before the menu opened. */
  paste: PasteProbe;
}

export interface EditMenuHandlers {
  run: (command: EditCommand) => void;
  t: Translate;
}

/**
 * Why a row is greyed out, as a translation key, or null when there is nothing to
 * explain.
 *
 * Only the cases the user cannot infer get a reason. "Undo" being dead needs no
 * footnote — there is obviously nothing to undo — whereas "Copy" being dead in a
 * password box, or "Paste" being dead because the app cannot see the clipboard, look
 * like bugs without one. That is also the line the reasons are drawn on: everything
 * here is a property of the field or of the app, never a property of a selection the
 * user is one drag away from making.
 *
 * The engine owns every answer this explains; nothing below decides enablement, it
 * only names it. Where two causes could apply, the one about the field wins over the
 * one about the clipboard, because the field is what the user is looking at.
 */
function disabledReason(command: EditCommand, context: EditMenuContext): string | null {
  const { target, availability, paste } = context;
  if (availability[command]) return null;

  // Masked first: the engine refuses cut and copy there for a security reason, and
  // 「密码框不提供 Copy」 would be invisible if it were reported as "select text first"
  // in a field whose text is plainly highlighted.
  if (target.masked && (command === 'copy' || command === 'cut')) return 'edit.passwordNoClipboard';
  if (target.read_only && command !== 'copy' && command !== 'selectAll') return 'edit.readOnly';

  switch (command) {
    case 'cut':
    case 'copy':
      return 'edit.needSelection';
    case 'paste':
      return paste.enabled ? null : paste.reason === 'empty' ? 'edit.clipboardEmpty' : 'edit.clipboardBlocked';
    default:
      // Undo/redo with nothing in the history, and selectAll with nothing to
      // select: self-evident, so a footnote would be noise.
      return null;
  }
}

/**
 * The rows, in spec order, grouped so the menu can put a rule between the history
 * pair, the clipboard trio and the selection row.
 *
 * Returns no rows when every command is unavailable, which suppresses the menu
 * rather than opening a panel of six grey items. That case is a *disabled* field, and
 * only that one: a readonly field still answers Copy and Select All, and an unfocused
 * editable field still answers Select All. A panel with nothing in it to choose reads
 * as a broken feature, while no panel at all reads as the field declining — which is
 * exactly what it is.
 */
export function buildEditMenu(context: EditMenuContext, handlers: EditMenuHandlers): MenuEntry[] {
  if (!EDIT_GROUPS.some((group) => group.some((command) => context.availability[command]))) return [];

  const entries: MenuEntry[] = [];
  for (const [groupIndex, group] of EDIT_GROUPS.entries()) {
    for (const command of group) {
      const reason = disabledReason(command, context);
      entries.push({
        type: 'item',
        id: command,
        label: handlers.t(`edit.${command}`),
        shortcut: EDIT_SHORTCUTS[command],
        disabled: !context.availability[command],
        hint: reason ? handlers.t(reason) : undefined,
        onSelect: () => handlers.run(command),
      });
    }
    // A separator only *between* groups: a leading or trailing rule reads as a
    // rendering artifact rather than as a boundary.
    if (groupIndex < EDIT_GROUPS.length - 1) entries.push(separator());
  }
  return entries;
}
