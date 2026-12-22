/**
 * Mapping between a live Diff tab and the wire target a detached window opens
 * (DESIGN.md 缺口二 「在独立窗口中打开」, D75 缺口二 对盘更正).
 *
 * Both directions live in one module on purpose. The send side (the tab menu's
 * 「在独立窗口中打开」) and the receive side (a `main-d*` window turning the parked
 * [`DetachDto`] back into a tab) must agree on what "the same diff, in another
 * window" means; the day they disagree, the detached pane shows a *different
 * comparison* under the same filename — the one outcome that is worse than not
 * opening the window, because the user has no way to notice it.
 *
 * The mapping is total, not partial: every `DiffTab` kind has a `DiffTarget` arm and
 * every arm has a `diffStore` action. That is why `targetOfTab` returns the target
 * rather than an `Option` — adding a fifth scope becomes a compile error in this
 * file instead of a menu row that silently does nothing.
 *
 * Note what does *not* travel: the tab's session-local `id` (meaningless across
 * webviews — `diffStore` mints ids from a per-process counter), its exclusions
 * (a per-tab selection over lines the new pane has not rendered yet) and its place
 * in the back/forward trail (the trail is per-repository *state*, and two panes
 * stepping through one trail would fight over it).
 */
import type { DetachDto, DiffTarget } from '../api/types';
import type { DetachMenuState } from '../components/diff/diffMenus';
import type { BaselineFields } from './diffBaseline';
import type { Translate } from './editGuard';
import type { DiffTab } from '../store/diffStore';
import { create } from 'zustand';
import { api, toApiError, isTauri } from '../api/commands';
import { useAppStore, isOpenTab, samePath } from '../store/appStore';
import { useDiffStore } from '../store/diffStore';
import { isDetachedWindow } from './windowRole';

/**
 * The toast surface a detach reports through — AntD's `message`, structurally.
 *
 * Wider than `editClose.NotifyHost` because this lane has two answers that need a
 * sentence and they are not the same severity: "nothing was on screen to pull out"
 * is a warning about the click, while "the shell could not build the window" is an
 * error about a request that failed. Keeping the interface local (rather than
 * widening that module's) also keeps the close-guard host from growing a method its
 * eleven lanes never call.
 */
export interface DetachNotifyHost {
  warning: (content: string) => unknown;
  error: (content: string) => unknown;
}

/**
 * The read this tab performs, as a wire target.
 *
 * A `worktree` tab's baseline travels with it (and its display label) because the
 * user re-aimed that tab on purpose; detaching it to HEAD would put a different
 * comparison under the filename they clicked — the same argument
 * `diffStore`'s persisted-tab writer makes about a restart.
 */
export function targetOfTab(tab: DiffTab): DiffTarget {
  switch (tab.kind) {
    case 'worktree':
      return { type: 'worktree', baseline: tab.baseline, baselineLabel: tab.baselineLabel };
    case 'staged':
      return { type: 'staged' };
    case 'commit':
      return { type: 'commit', commitId: tab.commitId };
    case 'stash':
      return {
        type: 'stash',
        stashId: tab.stashId,
        untracked: tab.untracked,
        changeKind: tab.changeKind,
      };
  }
}

/**
 * Ask the shell for a window of its own showing the Diff tab this window is
 * looking at (2.12.2 tab menu, 2.12.5 file/blank menus, 2.9 commit options).
 *
 * Returns `null` when there is nothing to detach — no repository tab is selected
 * (Welcome screen, or a path that failed to open, which has no engine session), or
 * that repository has no Diff tab open. The menus report that with their own
 * sentence rather than inventing a disabled reason: with no Diff pane on screen,
 * 「在独立窗口显示 Diff」 is not a thing the user asked for, so the answer is a toast
 * about the click, not a hint on a row they could not rule out themselves.
 *
 * A detached window resolves the same subject and may detach again
 * ({@link detachMenuState} records why that is allowed); this function deliberately
 * knows nothing about roles — it resolves the subject for *any* window, and the
 * environment gate lives one level up where the menu reads it.
 *
 * The window is scoped to the selected repository, exactly like `DiffArea`'s
 * `visibleTabs`. `activeTabId` is global across repositories, and the two normally
 * agree because DiffArea re-points it at the visible repository — but a detach that
 * used the raw global pointer could ship a tab of a *different* repository into the
 * new window during the render in which the user switched tabs. Same argument, same
 * fix as the viewer's: filter first, then read the pointer.
 */
function detachSubject(): DetachDto | null {
  const app = useAppStore.getState();
  const tab = app.activeTab();
  if (!isOpenTab(tab)) return null;
  const diffStore = useDiffStore.getState();
  const visible = diffStore.tabs.filter((entry) => entry.repoId === tab.repoId);
  const active = visible.find((entry) => entry.id === diffStore.activeTabId) ?? visible[0];
  if (!active) return null;
  return { repoPath: tab.path, path: active.path, target: targetOfTab(active) };
}

/**
 * Whether this window may ask for a detached pane at all.
 *
 * One refusal, and it is about the *environment*: the browser preview has no shell to
 * build a webview. Every other window-backed row in the app (Welcome's 「在新窗口打开」,
 * RepoTabStrip's) uses the same refusal and the same sentence (`app.tauriOnlyAction`),
 * so an environment refusal reads identically wherever it appears.
 *
 * There is deliberately **no** refusal for "this window is already a detached pane".
 * A detached window holds one Diff tab, and the user who pulled it out to compare may
 * want a second comparison beside it; the alternative — refusing because "you are
 * already detached" — would strand them with one pane and no way out except hunting
 * for the main window. `launch::open_new_window` builds a fresh labelled window for
 * every request, so the nesting is structurally sound, and the window cap
 * (`cmdline::MAX_EXTRA_WINDOWS`) is what bounds it.
 */
export function detachMenuState(host: {
  notify: DetachNotifyHost | null;
  translate: Translate;
}): DetachMenuState {
  const blocked = !isTauri();
  return {
    enabled: !blocked,
    ...(blocked ? { blockedReason: host.translate('app.tauriOnlyAction') } : {}),
    onDetach: () => void runDetach(host.notify, host.translate),
  };
}

/**
 * Performs the detach and reports every answer, including the two that change
 * nothing on screen.
 *
 * Returns whether a window was actually requested — useful for a caller with
 * follow-up work of its own; the menus ignore it because their feedback is the toast.
 */
export async function runDetach(
  notify: DetachNotifyHost | null,
  translate: Translate,
): Promise<boolean> {
  const subject = detachSubject();
  if (!subject) {
    notify?.warning(translate('diff.separateNoTab'));
    return false;
  }
  try {
    await api.tabDetach(subject);
    return true;
  } catch (error) {
    const apiError = toApiError(error);
    const key = apiError.messageKey || apiError.code;
    // `context` carries what the shell measured (the cap, or the label plus the
    // webview error), which is the part the user can act on. Interpolated the same
    // way RepoTabStrip's 「在新窗口打开」 reports the identical failures.
    notify?.error(translate(key, { defaultValue: key, context: apiError.context }));
    return false;
  }
}

/**
 * Opens `detach`'s tab in *this* window's Diff store, after its repository is open.
 *
 * The repository is opened first and its engine id read back, because the tab union
 * is keyed by `repoId` and the request only carries a path — spelling it by hand
 * would risk a tab whose repo id differs from the live session's (case, symlinks,
 * `\\?\` prefixes), which every `find by repoId` path in `diffStore` then misses
 * silently.
 *
 * The file comes from `detach.path`, never from the repository path: the four
 * `open*Diff` actions all take a repository-relative file, and handing them the
 * repository root would open a tab titled with a directory that no read answers.
 *
 * Returns whether the repository opened. When it did not, the caller shows its own
 * card: the pane must not fall back to some *other* repository's content.
 */
export async function openDetachedTarget(detach: DetachDto): Promise<boolean> {
  const app = useAppStore.getState();
  if (!(await app.openRepository(detach.repoPath))) return false;
  const repoId = useAppStore.getState().activeRepoId;
  if (!repoId) return false;
  const { path } = detach;
  const diff = useDiffStore.getState();
  switch (detach.target.type) {
    case 'worktree':
      // Absent baseline = "freshly opened tab", so `DEFAULT_BASELINE` — which is
      // what `openWorktreeDiff` does with `undefined` (diffStore's doc on why a new
      // tab never inherits another tab's baseline).
      diff.openWorktreeDiff(repoId, path, baselineFieldsOf(detach.target));
      break;
    case 'staged':
      diff.openStagedDiff(repoId, path);
      break;
    case 'commit':
      diff.openCommitDiff(repoId, detach.target.commitId, path);
      break;
    case 'stash':
      diff.openStashDiff(repoId, detach.target.stashId, path, {
        untracked: detach.target.untracked,
        changeKind: detach.target.changeKind,
      });
      break;
  }
  return true;
}

/** Pull the baseline pair out of a worktree target, keeping "absent" absent. */
function baselineFieldsOf(target: Extract<DiffTarget, { type: 'worktree' }>): BaselineFields | undefined {
  // `undefined` rather than a defaulted `{ baseline: head }`: `openWorktreeDiff`
  // documents that a fresh tab starts at `DEFAULT_BASELINE`, and passing an
  // explicit HEAD would say "the user picked HEAD" — which the header's selector
  // would then render as a choice they never made.
  if (target.baseline === undefined) return undefined;
  return { baseline: target.baseline, baselineLabel: target.baselineLabel };
}

/**
 * What a detached pane shows while it settles, derived — never stored (缺口二).
 *
 * * `waiting` — the request is known (or still arriving) and its repository is not
 *   open yet. A spinner, no buttons: there is nothing the user could do faster than
 *   the open already running, and a disabled affordance they cannot use is noise.
 * * `empty` — the repository *is* open and no tab of it is on screen. Reached by the
 *   one action this window cannot forbid: closing the Diff tab (the tab's own close
 *   button, its middle click, or the tab menu's 「关闭」 — all of which run
 *   `DiffArea`'s guarded close, which knows nothing about windows). Without this
 *   fourth state the pane would fall back to `waiting`, i.e. a spinner promising a
 *   tab that is never coming — and with no tab strip, no header and no palette action
 *   that re-opens it, that spinner would be the window's permanent state and its
 *   title bar the only way out. So the screen says what happened and offers the two
 *   real answers: put the comparison back, or close.
 * * `failed` — the repository behind the request could not be opened, so no tab can
 *   ever appear. Retry and close are both meaningful here.
 * * `ready` — the Diff tab this window was built to show is on screen.
 */
export type DetachPaneState = 'waiting' | 'empty' | 'failed' | 'ready';

/**
 * The one thing a detached window remembers about itself: the request that made it.
 *
 * This is a *fact*, not a state machine, and that choice is the whole design of this
 * store. The shell parks the [`DetachDto`] under the window's label and the webview
 * reads it on mount (`launchRequests.ts` → {@link acceptDetachedTarget}). The pane must
 * not model "waiting / empty / failed / ready" as stored transitions that delivery
 * drives — it has to answer those four questions at any render from state it can
 * *re-read*, because:
 *
 * * the open is asynchronous and can fail (the repository moved, the drive is gone),
 *   and a payload that only ever said "detach this" would leave the pane stuck on a
 *   spinner forever with no way to say so;
 * * the user can retry, and a retry re-runs the *local* open, not {@link runDetach}
 *   (which would ask the shell for a *second* window — the wrong answer to "this
 *   window could not open the folder");
 * * the tab can be closed from inside the pane, which is an event this store never
 *   hears — only `diffStore` does — and readiness has to follow that;
 * * a reload can happen at any moment (browser Ctrl+R, which 4.7 leaves unbound
 *   here). The shell keeps the payload for exactly that reason
 *   (`PendingLaunches::peek_detach`), but the pane must still not *depend* on it: the
 *   repository may already be open and its tab already live, and deriving from store
 *   state is what makes a reload land on `ready` instead of regressing to a state the
 *   window was never given.
 *
 * `failed` is the one genuinely stored bit, and it has to be: "this path could not be
 * opened" is a real event with no durable home in `diffStore` (there is no tab to hang
 * it on) and re-deriving it would mean re-attempting the open on every render.
 */
interface DetachWindowState {
  /** The request this window was built for, once the pull has landed. */
  detach: DetachDto | null;
  /** The remembered request failed to open (see the field's paragraph above). */
  failed: boolean;
  /** Records `detach` and starts the open. Ignored after the first call. */
  accept: (detach: DetachDto) => void;
  /** Re-runs the local open of the remembered request. */
  retry: () => void;
}

export const useDetachWindowStore = create<DetachWindowState>((set, get) => ({
  detach: null,
  failed: false,
  accept: (detach) => {
    // First request wins. There is only ever one parked payload, but `accept` runs
    // from an effect that can double-fire under StrictMode's dev double-invoke; a
    // second call must not stamp a fresh `failed: false` over a real failure or
    // re-open the repository a moment after it succeeded.
    if (get().detach) return;
    set({ detach, failed: false });
    void runOpen(detach, set);
  },
  retry: () => {
    const { detach } = get();
    if (!detach) return;
    // A retry is the same open, not a fresh detach: `openRepository` is idempotent
    // (an already-open path just activates) and `diffStore` dedupes by tab identity,
    // so re-running is safe. It is deliberately NOT {@link runDetach} — the user is
    // in the window they asked for; the failure was opening the folder, and asking
    // the shell for yet another window would multiply the very window that failed.
    set({ failed: false });
    void runOpen(detach, set);
  },
}));

/** Runs the open once and records only its failure; success is derived elsewhere. */
async function runOpen(
  detach: DetachDto,
  set: (partial: Partial<DetachWindowState>) => void,
): Promise<void> {
  if (!(await openDetachedTarget(detach))) set({ failed: true });
}

/** Hands the pulled request to this window's detached-pane store. */
export function acceptDetachedTarget(detach: DetachDto): void {
  useDetachWindowStore.getState().accept(detach);
}

/**
 * Which of the four states {@link DetachPaneState} this detached window is in.
 *
 * Reads live store state rather than a stored flag, and — load-bearing — matches the
 * repository by *path*, not through `activeRepoId`. A detached window shares the
 * process-global active-repo pointer with every other window (the pointer is per
 * webview, but the tab that makes it "the detached pane's repo" is opened
 * asynchronously); keying readiness off that pointer would let another lane activate a
 * different repository in the meantime and report `ready` for the wrong pane.
 *
 * Readiness asks for *a* tab of that repository, not for the one `detach.path` names.
 * `path` is the address the pane was told to open first, not a claim about what stays
 * open: inside the pane the user can open another file's diff (from the Log's
 * 「在 Log 中打开」 or a tab menu), and a check pinned to the original path would then
 * report `waiting` — a spinner over a pane that is displaying a real comparison, and
 * the more confusing for appearing exactly when the user did something useful.
 */
export function useDetachPaneState(): DetachPaneState {
  const detach = useDetachWindowStore((state) => state.detach);
  const failed = useDetachWindowStore((state) => state.failed);
  const repoId = useAppStore((state) => {
    if (!detach) return null;
    const tab = state.repos.find(
      (entry) => isOpenTab(entry) && samePath(entry.path, detach.repoPath),
    );
    return tab && isOpenTab(tab) ? tab.repoId : null;
  });
  const hasTab = useDiffStore((state) => {
    if (!repoId) return false;
    return state.tabs.some((tab) => tab.repoId === repoId);
  });
  // `failed` is checked before the tab answers: they cannot both be true (a failed
  // open adds no tab), but ordering them this way keeps the answer single even if a
  // partial open ever landed a tab and then reported a failure.
  if (failed) return 'failed';
  if (hasTab) return 'ready';
  // The repository is open, so the open settled — and nothing of it is on screen.
  // Gated on `repoId`, not on `detach`: a pane whose request has not arrived yet has
  // no open repository either, and must stay on `waiting` rather than announcing an
  // empty state for a request it has not been told about.
  if (repoId) return 'empty';
  return 'waiting';
}

/**
 * Whether this render belongs to a detached Diff pane (缺口二).
 *
 * Thin re-export of {@link isDetachedWindow} living here so the shell branch in
 * `App.tsx` reads one detach concept, and so this module owns the whole detach surface
 * (send, receive, and "am I the pane") in one place. It also makes the module's own
 * import of `isDetachedWindow` load-bearing: the role gate in `lib/storage` and the
 * restore gates are the *other* half of the guarantee, and this is the half a reader
 * following "how does a detached pane behave" arrives at first.
 */
export function isDetachedPaneWindow(): boolean {
  return isDetachedWindow();
}

