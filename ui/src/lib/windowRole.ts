/**
 * What this window *is* (DESIGN.md 4.7 「每窗口 = 独立 webview」, 缺口二 「在独立窗口中打开」).
 *
 * The role is read from the window **label**, synchronously, at module load — and
 * that specificity is the whole design, not an optimisation:
 *
 * * Every persisted document in this app is keyed to *the whole window*, not to a
 *   tab: `ai-git.session` (one tab strip), `ai-git.diffTabs` (one Diff strip per
 *   repository), the layout/theme/appearance keys. All webviews of this app are
 *   same-origin, so they share those keys outright. A detached pane that ran the
 *   normal bootstrap would therefore *overwrite the user's real session* with a
 *   description of a one-pan window — and, on the next start, the main window would
 *   faithfully restore that. That is a silent data-loss failure whose only symptom
 *   is "my tabs are wrong tomorrow", which is the worst class of bug this product
 *   can ship. The gate has to exist before the first effect of the first store, so
 *   it cannot be an async `invoke`.
 * * The label is the only role signal that is cheap enough for that. It is set by
 *   the shell when it builds the window (`launch::open_new_window` picks the
 *   namespace), it is available synchronously through
 *   `getCurrentWindow().label`, and its capability grant already covers it
 *   (`capabilities/default.json` allows `main` and `main-*`).
 *
 * The three roles differ in exactly one respect the UI cares about: **how much of
 * the persisted world a window owns.** `primary` owns every document; `extra`
 * (「在新窗口打开」) owns only its own geometry, because it is a full workspace with
 * its own tab strip; `detached` owns none, because it is one pane borrowed from the
 * primary window's repository.
 */
import { getCurrentWindow } from '@tauri-apps/api/window';
import { isTauri } from '../api/commands';

/**
 * Prefix of a plain extra window (`main-1`, `main-2`, …). Mirrors
 * `cmdline::next_window_label`, which builds it from `cmdline::MAIN_WINDOW_LABEL`
 * plus a dash; the startup window itself carries the bare label and is classified by
 * the fallback below.
 */
const EXTRA_WINDOW_PREFIX = 'main-';

/**
 * Prefix of a detached-pane window (`main-d1`, …). Mirrors
 * `cmdline::DETACH_WINDOW_PREFIX`, and the two must agree exactly: the shell picks
 * the label and the webview interprets it, so a drift here would silently make
 * every detached pane behave like a full window — i.e. resurrect the data loss the
 * paragraph above describes.
 *
 * There is no compile-time link between the two, because there cannot be one (the
 * webview is TypeScript and the shell is Rust). `cmdline.rs`'s unit tests pin the
 * Rust side and `__tests__/window-role.test.ts` pins this string against the same
 * spelling, so drift fails a test rather than shipping.
 */
const DETACH_WINDOW_PREFIX = 'main-d';

/** One of the three kinds of window this app can open. */
export type WindowRole = 'primary' | 'extra' | 'detached';

/**
 * Classifies a label without touching the bridge — the part worth unit-testing.
 *
 * The detach prefix is checked **first**, and that order is load-bearing rather
 * than stylistic: `main-d1` also starts with `main-`, so a naive prefix scan would
 * read a detached pane as a plain extra window and hand it session ownership.
 *
 * A label that matches neither prefix is treated as `primary`. That is the honest
 * fallback, not a guess: the only window built without one of these labels is the
 * startup window itself, and defaulting the other way would make an unrecognised
 * window refuse to restore the user's session — trading a silent corruption for a
 * silent amnesia, and amnesia is both visible and recoverable.
 */
export function roleOfLabel(label: string): WindowRole {
  const lower = label.toLowerCase();
  if (lower.startsWith(DETACH_WINDOW_PREFIX)) return 'detached';
  if (lower.startsWith(EXTRA_WINDOW_PREFIX)) return 'extra';
  return 'primary';
}

/**
 * This window's role, resolved once.
 *
 * Cached in a module constant rather than recomputed per render: the answer cannot
 * change during the window's lifetime, and every caller needs it during the *first*
 * render (the stores gate their own bootstrap on it), where an async lookup would
 * race. Outside the desktop bridge there is one window and no shell to name it, so
 * it is `primary` — which keeps the plain-browser preview behaving like the app.
 */
const cachedRole: WindowRole = (() => {
  if (!isTauri()) return 'primary';
  try {
    return roleOfLabel(getCurrentWindow().label);
  } catch {
    // An unreachable bridge means the same thing as `isTauri()` being false.
    return 'primary';
  }
})();

export function windowRole(): WindowRole {
  return cachedRole;
}

/**
 * This window's raw label (`main`, `main-3`, `main-d10`, …), read synchronously.
 *
 * The role above collapses labels into three capability classes; some callers need
 * the label itself. The request-id minter in `api/commands.ts` (DESIGN.md 4.12.4)
 * is the only one today: the shell logs `request_id=` per dispatch and support
 * greps one id across every window's lines, so the id's prefix has to be the
 * window's own name — two windows minting `1`, `2`, `3` in parallel would collide
 * in the log the moment both fail in the same second.
 *
 * Read per call rather than cached like {@link cachedRole}: the label cannot change
 * in a window's lifetime, but caching it here would freeze whatever the bridge
 * seam said at import time, and the seam is exactly what the request-id tests
 * re-point between cases. The read itself is a plain property access.
 *
 * Off the bridge — or with a bridge too partial to answer — the fallback is
 * `cmdline::MAIN_WINDOW_LABEL` spelled literally: the only window without a shell
 * to name it is a browser preview showing the primary window, which is the same
 * honesty as `cachedRole`'s `primary` fallback above, for the same reason (a
 * guessed fallback would mislabel log lines nobody can correct after the fact).
 */
export function windowLabel(): string {
  if (!isTauri()) return 'main';
  try {
    return getCurrentWindow().label;
  } catch {
    return 'main';
  }
}

/**
 * True in a detached pane: this window displays one borrowed Diff tab and owns no
 * persisted document.
 *
 * Named for what callers are deciding ("may this window write the session?") rather
 * than for the label shape, so a reader at a `writeSession` call site does not have
 * to know the label scheme to check the gate.
 */
export function isDetachedWindow(): boolean {
  return windowRole() === 'detached';
}
