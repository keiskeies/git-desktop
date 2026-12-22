/**
 * Typed localStorage helpers. Storage failures (private mode, quota) are non-fatal.
 *
 * Writes are refused in a detached Diff window (DESIGN.md 缺口二 「在独立窗口中打开」,
 * 4.7 「每窗口 = 独立 webview」), and the refusal lives *here* rather than at the
 * ~20 call sites on purpose:
 *
 * Every webview of this app is same-origin, so all of them share one localStorage.
 * Each of those writers describes *a whole window* — `ai-git.session` is one tab
 * strip, `ai-git.diffTabs` one Diff strip per repository, the layout/theme keys one
 * workspace. A detached pane is not a whole window: it displays one borrowed tab. If
 * it wrote any of those documents it would overwrite the user's real session with a
 * description of a one-pane window, and the *next* start would faithfully restore
 * that. The symptom appears tomorrow, in a different process, with nothing on screen
 * pointing at the cause — the worst failure shape this product can ship.
 *
 * Gating at the door makes the guarantee structural: a new persisted key is
 * automatically detached-safe, whereas a per-call-site check has to be remembered
 * nineteen times and then again by whoever adds the twentieth. Reads are *not*
 * gated — a detached pane still shows the user's theme, density and diff settings;
 * it just contributes nothing to them.
 *
 * The gate is the same role check the restore paths use (`lib/windowRole`), read
 * synchronously at module load, because the first write can happen in a store's
 * import-time subscription.
 */
import { isDetachedWindow } from './windowRole';

export function readJson<T>(key: string, fallback: T): T {
  try {
    const raw = window.localStorage.getItem(key);
    if (!raw) return fallback;
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

export function writeJson(key: string, value: unknown): void {
  if (isDetachedWindow()) return;
  try {
    window.localStorage.setItem(key, JSON.stringify(value));
  } catch {
    /* quota or disabled storage: settings stay in memory for this session */
  }
}

export function readString(key: string, fallback: string): string {
  try {
    return window.localStorage.getItem(key) ?? fallback;
  } catch {
    return fallback;
  }
}

export function writeString(key: string, value: string): void {
  if (isDetachedWindow()) return;
  try {
    window.localStorage.setItem(key, value);
  } catch {
    /* ignore */
  }
}
