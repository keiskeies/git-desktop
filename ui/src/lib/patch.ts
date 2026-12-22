import { invoke } from '@tauri-apps/api/core';
import { isTauri } from '../api/commands';

/** Native save dialog for patches; returns null outside Tauri or on cancel. */
export async function pickSavePath(defaultName: string): Promise<string | null> {
  if (!isTauri()) return null;
  try {
    const dialog = await import('@tauri-apps/plugin-dialog');
    const selected = await dialog.save({
      defaultPath: defaultName,
      filters: [{ name: 'Patch', extensions: ['patch', 'diff'] }],
    });
    return typeof selected === 'string' ? selected : null;
  } catch {
    return null;
  }
}

export type SaveOutcome = 'saved' | 'downloaded' | 'failed';

/**
 * Writes text where the user asked for it. The desktop shell ships without an
 * fs plugin, so the plugin command is attempted first and a browser download is
 * the honest fallback; callers report which path was taken instead of claiming
 * a file was written when it was not.
 */
export async function saveTextFile(path: string | null, text: string, fallbackName: string): Promise<SaveOutcome> {
  if (path) {
    try {
      await invoke('plugin:fs|write_text_file', {
        path,
        data: Array.from(new TextEncoder().encode(text)),
        options: {},
      });
      return 'saved';
    } catch {
      // Plugin unavailable: fall through to the download fallback.
    }
  }
  try {
    const blob = new Blob([text], { type: 'text/x-patch' });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = fallbackName;
    document.body.appendChild(anchor);
    anchor.click();
    anchor.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 2000);
    return 'downloaded';
  } catch {
    return 'failed';
  }
}
