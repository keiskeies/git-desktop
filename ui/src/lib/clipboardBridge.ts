/**
 * Clipboard access for the input edit menu's Paste row (DESIGN.md 2.12.1).
 *
 * Two routes exist and they are not equivalent:
 *
 * - **Desktop shell.** A native command reads the system clipboard with no web
 *   permission. This is what the app uses, and it is the reason the app does not ask
 *   for the web `clipboard-read` permission at all: a permission that lets a page
 *   read the clipboard silently is the wrong trade for a Git client, where the
 *   clipboard regularly holds tokens and passphrases copied out of a password
 *   manager (DESIGN.md 4.10 隐私: 数据只在需要它的生命周期内存在). The native read
 *   happens only on an explicit Paste click; the pre-click probe asks only "is there
 *   text?", never "what is it?".
 * - **Browser.** `navigator.clipboard.readText()` resolves only behind a permission
 *   prompt — measured: `permissions.query({name:'clipboard-read'})` reports `prompt`
 *   and the read then blocks until the prompt is answered. Kept as a path so the
 *   browser build stays usable when a user has granted it, and gated on
 *   `'granted'` by {@link ./editCommands#probePaste} so a right-click can never raise
 *   a modal.
 */

import { api, isTauri } from '../api/commands';
import type { ClipboardBridge } from './editCommands';

export function clipboardBridge(): ClipboardBridge {
  const native = isTauri();
  return {
    native,
    hasText: async () => {
      if (!native) return webClipboardAvailable();
      return api.clipboardProbeText();
    },
    read: async () => {
      if (!native) return (await webClipboardAvailable()) ? readWebClipboard() : null;
      return api.clipboardReadText();
    },
  };
}

/**
 * The browser path answers both questions with the same permission state, because
 * the only way to learn the text is to read it — and reading is the thing that must
 * not happen behind a menu. So `hasText` reports "yes" whenever the read is
 * permitted, and a genuinely empty clipboard then pastes nothing, which is the
 * honest answer for a build that cannot look without asking.
 */
async function webClipboardAvailable(): Promise<boolean> {
  try {
    const status = await navigator.permissions.query({ name: 'clipboard-read' as PermissionName });
    return status.state === 'granted';
  } catch {
    return false;
  }
}

async function readWebClipboard(): Promise<string | null> {
  try {
    return await navigator.clipboard.readText();
  } catch {
    return null;
  }
}
