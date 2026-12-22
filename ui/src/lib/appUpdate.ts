/**
 * Pure decisions for self-update (DESIGN.md 4.11 「更新与集成」).
 *
 * Every branch the UpdatePanel and UpdateNotice take is decided here, not in JSX,
 * so each one is assertable (the same split as lib/cloneOps). No React, no DOM,
 * no translation: functions return *engine message keys*, never sentences — the
 * engine's `update.*` copy is quoted through `t(key, { defaultValue: key })` at
 * render time, and no threshold from `src-tauri/src/update.rs` (throttle window,
 * progress emit interval) is restated as a number here. A restated constant drifts
 * the moment Rust changes; a quoted key cannot.
 *
 * Contract rules encoded below, each traced to its source:
 *
 * * `checked === false` means no request was sent — the panel must not render a
 *   spinner or a timestamp for it (`UpdateStatusDto.checked`, api/types.ts:3097).
 * * `downloadedVersion` is the ONLY thing that enables 「安装并重启」
 *   (api/types.ts:3127: "verified, awaiting 安装并重启"). Not `offered`, not
 *   `announcedVersion`.
 * * `offered` drives the offer, never `announcedVersion` (api/types.ts:3112).
 * * `nextCheckInSecs` describes only the *automatic* path; `null` means no
 *   countdown may render, and a non-null value beside an enabled 「检查更新」 is
 *   honest because a manual press bypasses the throttle (api/types.ts:3104).
 * * A manual press bypasses the throttle but NOT the `policy_disabled` /
 *   delivery refusals (`update_check(manual)`, src-tauri/src/update.rs), which is
 *   why `canCheck` follows the policy and the delivery mode rather than the
 *   throttle clock — the deliberate asymmetry between startup trigger and button.
 * * Every progress event carries the version it is about and consumers MUST
 *   compare it against the version on screen (api/types.ts:3065); `progressOf`
 *   below is where that comparison lives.
 *
 * Startup-trigger note (contract overlap): `Lane::startup` (update.rs:685)
 * already registers the updater plugin, so the automatic cadence is Rust-owned.
 * The UI trigger scheduled here is the *first* check, deferred off the cold-start
 * critical path so a slow update endpoint can never delay the first paint; the
 * double call against a Rust-side check that fires around the same moment is
 * absorbed by the engine throttle, and the asymmetry (button bypasses the
 * throttle, startup trigger never does) keeps 「启动时静默检查」 silent under an
 * unattended start.
 *
 * Windows honesty (DESIGN.md 4.11): the installer always ends this process —
 * 「不强制」 means the user chooses *when*, never that the app survives. The copy
 * (`appUpdate.windowsExitNote`, `appUpdate.installNow`) and the confirm step in
 * UpdatePanel say exactly that; this module never exposes an install affordance
 * that hides the exit.
 */
import { api, isTauri } from '../api/commands';
import type { UpdateFailDto, UpdateProgressDto, UpdateStatusDto, SoftwareUpdateCheck } from '../api/types';

/**
 * The `update-progress` event name. Not re-exported anywhere in `src/` today, so
 * the literal lives here; it mirrors `UPDATE_PROGRESS_EVENT` in
 * `src-tauri/src/update.rs:594` — the two files are the whole contract surface.
 */
export const UPDATE_PROGRESS_EVENT = 'update-progress';

/**
 * Delay before the startup check fires. Derivation: the cold-start critical path
 * is settings load (App.tsx settings-load effect) followed by the session-restore
 * open burst it schedules (App.tsx restoreSession effect); the check waits past
 * both, and 2000 ms is "a cold disk read plus a restored-repository discovery"
 * measured generously. Overshoot is free — the engine throttle owns the real
 * cadence, so erring long can only delay a check, never duplicate one.
 */
export const STARTUP_CHECK_AFTER_MS = 2000;

/**
 * Whether the scheduled startup trigger should actually call `update_check`.
 * Only the `automatic` policy authorises an unattended call-home; `manual_only`
 * is left automatic-by-absence (the button is its path) and `disabled` must
 * never see a request, and an unloaded settings document is "policy unknown",
 * which may not be answered with a network call.
 */
export function startupCheckDue(input: { settingsLoaded: boolean; check: SoftwareUpdateCheck }): boolean {
  return input.settingsLoaded && input.check === 'automatic';
}

/** Seconds until the next *automatic* check, or null when no countdown may render. */
export function autoCountdownSecs(status: UpdateStatusDto): number | null {
  // `nextCheckInSecs` describes the automatic path only; beside a manual_only or
  // disabled policy a countdown would promise a check that will never happen.
  if (status.check !== 'automatic') return null;
  const secs = status.nextCheckInSecs;
  return secs != null && secs > 0 ? secs : null;
}

/** Which panel body to render. One kind, chosen by the priority order in `decidePanelProjection`. */
export type PanelKind =
  | 'desktop-only'
  | 'not-provisioned'
  | 'blocked'
  | 'downloaded'
  | 'offer'
  | 'suppressed'
  | 'ready';

export interface PanelProjection {
  kind: PanelKind;
  /** 「检查更新」 enabled: policy-and-delivery only, never the throttle. */
  canCheck: boolean;
  /** Engine key explaining why nothing was asked (`update.hold.*` / `update.delivery.*`). */
  heldKey: string | null;
  /** Engine key explaining why an announced version was not offered (`update.suppressed.*`). */
  suppressionKey: string | null;
  /** Version 「下载」 would fetch — set only when `offered` is true. */
  offerVersion: string | null;
  /** Version 「安装并重启」 would hand to the installer — the only primary-action driver. */
  installVersion: string | null;
  /** Version whose bytes are arriving, for the progress line. */
  downloadingVersion: string | null;
}

/**
 * The delivery refusal a blocked panel quotes when the engine's own `held` is
 * empty: one key per refusal shape, from the engine's `update.delivery.*` group.
 */
function deliveryHeldKey(delivery: UpdateStatusDto['delivery']): string | null {
  switch (delivery) {
    case 'in_app':
      return null;
    case 'not_provisioned':
      return 'update.delivery.not_provisioned';
    case 'system_package':
      return 'update.delivery.system_package';
    case 'platform_unsupported':
      return 'update.delivery.platform_unsupported';
  }
}

/**
 * Project the one status object onto the panel. Priority order is a decision in
 * itself: a refusal to even talk (`not_provisioned`/`blocked`) outranks anything
 * else, because the DTO documents that a disabled 「检查更新」 under
 * `not_provisioned` would blame a setting that is not off (api/types.ts:3049);
 * a verified download outranks a fresh announcement, because the only honest
 * primary action is the install that actually works.
 */
export function decidePanelProjection(
  status: UpdateStatusDto | null,
  options: { tauri: boolean },
): PanelProjection | null {
  if (!options.tauri) {
    return {
      kind: 'desktop-only',
      canCheck: false,
      heldKey: null,
      suppressionKey: null,
      offerVersion: null,
      installVersion: null,
      downloadingVersion: null,
    };
  }
  // Status not loaded yet (or the load failed): the panel renders its settings
  // fields around a transient one-off fetch; `null` says "nothing is decided".
  if (!status) return null;

  const heldKey =
    status.held ?? deliveryHeldKey(status.delivery) ?? (status.check === 'disabled' ? 'update.hold.policy_disabled' : null);
  const base = {
    canCheck: status.delivery === 'in_app' && status.check !== 'disabled',
    heldKey,
    suppressionKey: status.suppression ?? null,
    offerVersion: status.offered ? status.announcedVersion ?? null : null,
    installVersion: status.downloadedVersion ?? null,
    downloadingVersion: status.downloading ?? null,
  };

  if (status.delivery === 'not_provisioned') return { kind: 'not-provisioned', ...base };
  if (status.delivery !== 'in_app') return { kind: 'blocked', ...base };
  // Actions above announcements: the panel's primary button follows
  // `downloadedVersion` exactly, never a newer announcement that arrived while
  // bytes were being verified (that is what the version-stamped events guard).
  if (status.downloadedVersion) return { kind: 'downloaded', ...base };
  if (status.offered) return { kind: 'offer', ...base };
  if (status.suppression) return { kind: 'suppressed', ...base };
  return { kind: 'ready', ...base };
}

/** The render-ready shape of a progress event, after the version check. */
export type ProgressView =
  | { type: 'downloading'; version: string; percent: number | null }
  | { type: 'installing'; version: string }
  | { type: 'failed'; version: string | null; kind: UpdateFailDto; retryable: boolean };

/**
 * Decide what one `update-progress` event means for the panel right now.
 *
 * The version-stamped rule (api/types.ts:3065): an event is honoured only when
 * its version is one the status currently tracks (`downloading`,
 * `downloadedVersion`, or the announced offer). A stale event from a superseded
 * download is dropped rather than rendered, because a progress bar attached to a
 * version nobody announced would make 「安装」 lie. `failed` with no version is
 * about the attempt in general (a pre-flight refusal), so it passes.
 */
export function progressOf(status: UpdateStatusDto | null, event: UpdateProgressDto): ProgressView | null {
  if (!status) return null;
  const tracked = new Set(
    [status.downloading ?? null, status.downloadedVersion ?? null, status.announcedVersion ?? null].filter(
      (v): v is string => v != null,
    ),
  );
  if (event.type === 'failed') {
    if (event.version != null && !tracked.has(event.version)) return null;
    return { type: 'failed', version: event.version ?? null, kind: event.kind, retryable: event.retryable };
  }
  if (!tracked.has(event.version)) return null;
  switch (event.type) {
    case 'started':
      return { type: 'downloading', version: event.version, percent: null };
    case 'progress': {
      const total = event.total ?? null;
      // No total (or a nonsensical one) renders an indeterminate bar, not 0%.
      const percent = total != null && total > 0 ? Math.min(100, (event.downloaded / total) * 100) : null;
      return { type: 'downloading', version: event.version, percent };
    }
    case 'finished':
      // The bytes are parked; the panel re-reads the status for the install
      // affordance, so the transient view keeps the label up without a lie
      // about `downloadedVersion` being set before the answer says so.
      return { type: 'downloading', version: event.version, percent: 100 };
    case 'installing':
      return { type: 'installing', version: event.version };
  }
}

/** The only truthful gate for 「安装并重启」. */
export function installable(status: UpdateStatusDto | null): boolean {
  return status?.downloadedVersion != null;
}

/** What the in-window notice shows, if anything. */
export type NoticeView =
  | { kind: 'offer'; version: string }
  | { kind: 'downloaded'; version: string };

/**
 * Decide the notice.
 *
 * * Nothing is offered or parked, or this build cannot install in-app at all
 *   (the notice's actions would be lies under `system_package`), → no notice.
 * * A verified download is shown *always*, past any dismissal: 「重启安装」 must
 *   survive dismissal (product decision — bytes already on disk must be
 *   installable, and a dismissal that hid them would strand the update).
 * * An offer is session-local dismissible, keyed by version: dismissing version
 *   X must not hide a later announcement Y, and the permanent skip
 *   (`dismissedVersion` in settings) already keeps X out of `offered` engine-side.
 */
export function decideNotice(
  status: UpdateStatusDto | null,
  dismissedOfferVersion: string | null,
): NoticeView | null {
  if (!status || status.delivery !== 'in_app') return null;
  if (status.downloadedVersion) return { kind: 'downloaded', version: status.downloadedVersion };
  const offered = status.offered ? status.announcedVersion ?? null : null;
  if (offered && offered !== dismissedOfferVersion) return { kind: 'offer', version: offered };
  return null;
}

/* ------------------------------------------------------------------ *
 * Status/progress bus and the App-level bridge.
 * ------------------------------------------------------------------ */

/**
 * One status object can be wanted by two surfaces (panel + notice) and is
 * produced by more than one path (local load, check, download, dismiss, the
 * startup trigger). Every update command resolves with the whole
 * {@link UpdateStatusDto} precisely so there is one truth to hand around — this
 * Set is the hand-off, module-scoped like the stores it feeds, with no React
 * inside it so the decisions above stay importable from `node --test`.
 */
type StatusSubscriber = (status: UpdateStatusDto) => void;
type ProgressSubscriber = (event: UpdateProgressDto) => void;

const statusSubscribers = new Set<StatusSubscriber>();
const progressSubscribers = new Set<ProgressSubscriber>();

/**
 * The last status seen. Kept so a surface that mounts after the bridge's prime
 * (the Settings panel opening later in the session) still starts from the truth
 * instead of a null that renders "nothing decided".
 */
let latestStatus: UpdateStatusDto | null = null;

/** Delivers the latest status to every surface. Components publish command results. */
export function publishUpdateStatus(status: UpdateStatusDto): void {
  latestStatus = status;
  // Snapshot before iterating: a subscriber may unsubscribe (unmount) mid-dispatch.
  for (const subscriber of [...statusSubscribers]) subscriber(status);
}

export function latestUpdateStatus(): UpdateStatusDto | null {
  return latestStatus;
}

/** Delivers one `update-progress` event; version filtering is `progressOf`'s job. */
export function publishUpdateProgress(event: UpdateProgressDto): void {
  for (const subscriber of [...progressSubscribers]) subscriber(event);
}

export function subscribeUpdateStatus(subscriber: StatusSubscriber): () => void {
  statusSubscribers.add(subscriber);
  return () => statusSubscribers.delete(subscriber);
}

export function subscribeUpdateProgress(subscriber: ProgressSubscriber): () => void {
  progressSubscribers.add(subscriber);
  return () => progressSubscribers.delete(subscriber);
}

/** The policy as the running settings document has it *right now*, read at press time. */
export interface UpdatePolicySnapshot {
  settingsLoaded: boolean;
  check: SoftwareUpdateCheck;
}

/**
 * Installs the App-level update plumbing: the `update-progress` listener and the
 * deferred startup check. Returns the cleanup for the owning effect, or
 * `undefined` without the desktop bridge (browser preview keeps working).
 *
 * The policy is *read when the timer fires*, not when the effect runs: settings
 * load asynchronously after mount, and an effect that captured the pre-load
 * default would either skip a due check (default was 'manual_only' on disk) or —
 * worse under a 'disabled' document — call home for a policy the user turned off.
 * `settingsLoaded` in the snapshot makes "unknown" an answer that never sends a
 * request (`startupCheckDue`).
 *
 * Silent by contract: 「启动时静默检查更新」 — a failed or refused check changes
 * nothing on screen; the surfaces re-read via {@link publishUpdateStatus} only on
 * success, and an offer that materialises surfaces through the notice, not a toast.
 */
export function installUpdateBridge(readPolicy: () => UpdatePolicySnapshot): (() => void) | undefined {
  if (!isTauri()) return undefined;
  let disposed = false;
  const unlisten: Array<() => void> = [];
  // Plain `window.setTimeout`, the surface the harness shims and every deferred
  // UI task in this codebase uses (ToolsPanel CHECK_AFTER_EDIT_MS, the settings
  // autosave): nothing here may depend on an idle-callback budget the webview
  // does not guarantee.
  // Prime both surfaces with the local answer first: `update_status` is a pure
  // local read (Lane::status sends no request — `checked:false` until one goes
  // out), so this costs nothing and lets the notice know about a parked
  // download from a previous session before any network question is asked.
  void api
    .updateStatus()
    .then((status) => {
      if (!disposed) publishUpdateStatus(status);
    })
    .catch(() => {
      // Same silence as the check: the surfaces re-read on their own actions.
    });
  const timer = window.setTimeout(() => {
    if (disposed || !startupCheckDue(readPolicy())) return;
    void api
      .updateCheck()
      .then((status) => {
        if (!disposed) publishUpdateStatus(status);
      })
      .catch(() => {
        // Silent check, silent failure: the engine has already recorded the
        // attempt (the throttle keys off attempts), and the panel's manual
        // path re-reports the same refusal with words the user asked for.
      });
  }, STARTUP_CHECK_AFTER_MS);
  void (async () => {
    // Same lazy-import discipline as lib/launchRequests: the event module is
    // only pulled when a bridge actually exists.
    const { listen } = await import('@tauri-apps/api/event');
    if (disposed) return;
    const stop = await listen<UpdateProgressDto>(UPDATE_PROGRESS_EVENT, (event) => {
      if (event.payload) publishUpdateProgress(event.payload);
    });
    if (disposed) {
      stop();
      return;
    }
    unlisten.push(stop);
  })().catch(() => {
    // No bridge commands (browser preview or an older shell build): updates
    // simply wait for the next real session.
  });
  return () => {
    disposed = true;
    window.clearTimeout(timer);
    unlisten.forEach((stop) => stop());
  };
}
