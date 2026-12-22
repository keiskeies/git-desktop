export const IS_MAC =
  typeof navigator !== 'undefined' && /mac|iphone|ipad/i.test(`${navigator.platform} ${navigator.userAgent}`);

/** Renders shortcuts per platform habit (DESIGN.md 2.12.1). */
export function displayShortcut(shortcut: string): string {
  return IS_MAC ? shortcut.replace(/\bCtrl\b/g, 'Cmd') : shortcut;
}

/**
 * Where the user is running: the installer targets Windows, but the same bundle
 * is what a developer runs on macOS/Linux during development, and file-system
 * assumptions must not leak there (DESIGN.md 4.10).
 */
export type HostPlatform = "windows" | "posix";

export const IS_WINDOWS =
  typeof navigator !== "undefined" && /win/i.test(`${navigator.platform} ${navigator.userAgent}`);

export function hostPlatform(): HostPlatform {
  return IS_WINDOWS ? "windows" : "posix";
}
