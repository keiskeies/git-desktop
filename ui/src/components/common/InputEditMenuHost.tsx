/**
 * Custom edit menu for text inputs (DESIGN.md 2.12.1 「输入框：使用自定义编辑菜单
 * （Undo/Redo/Cut/Copy/Paste/Select All），按选区与剪贴板状态启停；密码框不提供
 * Copy；输入法组合期间不弹菜单」).
 *
 * Sits next to {@link ContextMenuHost} rather than inside it: that host owns menus
 * the app *opens for* a region (files, branches, tabs), while this one exists to
 * intercept a menu the engine would otherwise open for itself. The two never
 * collide because this component claims only events whose target is a text field,
 * and no app menu is anchored inside one.
 *
 * `App.tsx` already cancels every native `contextmenu` in capture phase, so this
 * component cannot produce a double menu no matter where it registers — cancelling
 * a default never stops an earlier capture listener from running. What it owns is
 * the input case: claim the event, answer it, and leave everything else alone.
 */
import { useEffect, useRef } from 'react';
import { App as AntApp } from 'antd';
import type { MessageInstance } from 'antd/es/message/interface';
import { useTranslation } from 'react-i18next';
import { openMenuAt } from './ContextMenu';
import { messageKeyOf } from '../../lib/repoOps';
import { buildEditMenu } from '../../lib/editMenu';
import {
  editAvailability,
  editTargetOf,
  insertClipboardText,
  probePaste,
  runEditCommand,
  type EditCommand,
  type EditTarget,
} from '../../lib/editCommands';
import { clipboardBridge } from '../../lib/clipboardBridge';

/**
 * Live composition state. An open `contextmenu` mid-composition is asking the field
 * to do something with text the IME still owns: committing or discarding that
 * composition is platform-dependent, so the user can lose characters they were
 * still choosing. Suppressing the menu is the spec's 「输入法组合期间不弹菜单」.
 *
 * Tracked from the composition events rather than from the mouse event: Chromium
 * carries a composition flag on some mouse events, but it is non-standard and the
 * spec's `contextmenu` event has none. The event pair is reliable everywhere, and
 * an engine that fires `compositionend` before `contextmenu` — the sequence that
 * ends a composition with Escape — correctly reports false, because by then there
 * is nothing left to lose.
 */
let composing = false;

export function InputEditMenuHost(): null {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  // The listener is registered once; the ref lets it read current copy and the
  // current toast API instead of re-binding document on every language switch.
  const handlers = useRef({ t, message });
  handlers.current = { t, message };

  useEffect(() => {
    const onCompositionStart = () => {
      composing = true;
    };
    const onCompositionEnd = () => {
      composing = false;
    };
    // Composition events bubble, so one capture pair on document covers every field.
    document.addEventListener('compositionstart', onCompositionStart, true);
    document.addEventListener('compositionend', onCompositionEnd, true);
    return () => {
      document.removeEventListener('compositionstart', onCompositionStart, true);
      document.removeEventListener('compositionend', onCompositionEnd, true);
      composing = false;
    };
  }, []);

  useEffect(() => {
    const onContextMenu = (event: MouseEvent) => {
      const target = editTargetOf(event.target);
      // Not an input: whatever the shell's own capture handler decides stands.
      if (!target) return;
      // An input always gets an answer, even when the answer is "no menu": letting
      // the event through here would hand the field back to the engine's menu.
      event.preventDefault();
      if (composing) return;

      const { t: translate, message: toast } = handlers.current;
      const bridge = clipboardBridge();
      const element = target.element;
      const selection = { start: element.selectionStart, end: element.selectionEnd };

      // Sampled *before* the menu opens: the panel focuses itself on mount, and
      // availability must describe the field, not the menu. Paste is the one row
      // that cannot be sampled synchronously, so it arrives via the probe below.
      const availability = editAvailability(target, false);

      void probePaste(bridge).then((paste) => {
        if (!element.isConnected) return;
        const live = { ...availability, paste: paste.enabled };
        const run = (command: EditCommand) => {
          if (command === 'paste') {
            void runPaste(target, bridge, selection, translate, toast);
            return;
          }
          runEditCommand(target, command);
        };
        openMenuAt(
          event.clientX + 2,
          event.clientY + 2,
          buildEditMenu({ target, availability: live, paste }, { run, t: translate }),
          // The field is passed explicitly rather than left to `openMenuAt`'s
          // fallback: focus may already have moved by the time the menu mounts, and
          // the field is the only sane focus return either way. A command that acts
          // on the text refocuses it and re-applies the selection itself, so a
          // dismissed menu still leaves the caret where the user left it.
          element,
        );
      });
    };

    document.addEventListener('contextmenu', onContextMenu, true);
    return () => document.removeEventListener('contextmenu', onContextMenu, true);
  }, []);

  return null;
}

/**
 * Paste, reading the clipboard only on this click.
 *
 * No second probe: the read itself is authoritative, and on the desktop route it
 * answers "the clipboard lost its text in between" and "another app owns the
 * clipboard" with two different codes whose copy says exactly that. Probing first
 * would ask the same question twice, get a staler answer the first time, and still
 * have to handle the race. A failure is reported rather than swallowed — a menu row
 * that silently does nothing is what gets reported as "paste is broken"
 * (2.12.1 无障碍: 失败有反馈).
 */
async function runPaste(
  target: EditTarget,
  bridge: ReturnType<typeof clipboardBridge>,
  selection: { start: number | null; end: number | null },
  t: (key: string) => string,
  message: MessageInstance,
): Promise<void> {
  let text: string | null = null;
  let failureKey: string | null = null;
  try {
    text = await bridge.read();
  } catch (error) {
    failureKey = messageKeyOf(error);
  }
  if (text === null) {
    // Desktop: the engine names the cause. Browser: null means the read was never
    // permitted, which is the one thing the shell could not have reported.
    message.warning(t(failureKey ?? 'edit.clipboardBlocked'));
    return;
  }
  // Re-apply the selection captured before the menu opened. The panel steals focus
  // when it mounts; the range survives that but the selection is no longer *active*,
  // so a paste issued straight from the menu would land in the wrong place.
  // `selectionStart` is null for `type=email` and throws on `type=number`, which is
  // exactly why the null check gates the call instead of defaulting to 0.
  if (selection.start !== null && selection.end !== null) {
    target.element.focus({ preventScroll: true });
    target.element.setSelectionRange(selection.start, selection.end);
  }
  if (!insertClipboardText(target, text)) {
    message.warning(t('edit.clipboardBlocked'));
  }
}
