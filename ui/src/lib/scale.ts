import { isTauri } from '../api/commands';
import { UI_SCALE_MAX, UI_SCALE_MIN } from '../store/appStore';

let applied = 1;

/**
 * UI zoom (DESIGN.md 4.9): 80%-200%, applied to the webview so custom surfaces
 * and AntD stay aligned. Outside Tauri (vite preview) CSS zoom is the fallback.
 */
export function applyUiScale(scale: number): void {
  const clamped = Math.min(UI_SCALE_MAX, Math.max(UI_SCALE_MIN, Number.isFinite(scale) ? scale : 1));
  if (Math.abs(clamped - applied) < 0.001) return;
  applied = clamped;
  if (isTauri()) {
    void (async () => {
      try {
        const webview = await import('@tauri-apps/api/webview');
        await webview.getCurrentWebview().setZoom(clamped);
        return;
      } catch {
        /* older shell without zoom support: fall through to CSS */
      }
      document.documentElement.style.zoom = String(clamped);
    })();
    return;
  }
  document.documentElement.style.zoom = String(clamped);
}
