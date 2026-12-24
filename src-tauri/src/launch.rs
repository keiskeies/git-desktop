//! Applies a parsed [`crate::cmdline::Launch`] to windows (DESIGN.md 2.13.4 + 4.7 窗口策略).
//!
//! Two delivery mechanisms exist because the two situations have different timing
//! guarantees, and getting this wrong is a *silently lost* open rather than a
//! visible error:
//!
//! * **A window that already runs** has registered its listeners, so the request
//!   is pushed to it as an event (`open-path` / `clone-request`). This is the
//!   single-instance path — 「单实例默认在现有窗口开新标签」 — and it is instant.
//! * **A window that is still starting** has not registered a listener yet, so an
//!   event would fall on the floor. Instead the request is *parked* here under the
//!   window's label and the window pulls it when it mounts
//!   (`cli_take_open_path` / `cli_take_clone_url`). That covers a cold start
//!   (`git-desktop .` on a machine where nothing is running yet) and `--new-window`,
//!   the 「仅提供「在新窗口打开」逃生口」 of 4.7.
//!
//! Pull-then-clear is deliberate for the two payload kinds a *long-lived* window can
//! decline: a request already handed to the primary window must not be handed to it
//! again after a reload, because that would re-open a tab the user just closed.
//!
//! [`cmdline::Launch::Detach`] is the exception, and an explicit one (see
//! [`PendingLaunches::peek_detach`]): a detached pane has no chrome to decline its
//! request with — the request *is* the window's content — so clearing the payload
//! after the first read would strand a reload on a spinner.
//!
//! A request is never dropped because window *creation* failed: the caller reports
//! the error, and the request is delivered to the primary window instead, so the
//! user lands on the repository they asked for rather than an unrelated window.
//!
//! [`cmdline::Launch::Detach`] is the one kind that never takes the event path: its
//! payload is a copy of a pane the sender already displays, so re-delivering it to
//! that window would duplicate a tab the user can see. It is also the only kind with
//! no CLI spelling, so [`tab_detach`] returns the window-limit/open failure to the
//! caller instead of degrading — the request visibly fails rather than quietly
//! becoming something else.

use std::collections::HashMap;
use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::cmdline::{self, Launch};
use git_core::api::ApiError;

/// Event name for "open this path" — the same name the drag-drop handler and the
/// welcome screen already use, so a CLI open and a folder drop are one code path.
pub const OPEN_PATH_EVENT: &str = "open-path";
/// Event name for "open the clone dialog pre-filled with this URL" (2.13.4
/// `git-desktop clone <url>`).
pub const CLONE_REQUEST_EVENT: &str = "clone-request";
/// Event name carrying an [`ApiError`] when a launch could not be honoured the way
/// it asked. The fallback still does the useful part of the request, so this is a
/// notice rather than a failure — but a silent downgrade of an explicit
/// `--new-window` would teach the user that the flag does nothing.
pub const LAUNCH_ERROR_EVENT: &str = "launch-error";

/// Launch requests that no webview has collected yet, keyed by window label.
///
/// Process-wide state, so it lives in `AppState` next to the other process-wide
/// handles rather than in a `static`: every command can reach it, and a test can
/// build its own store instead of mutating globals.
#[derive(Default)]
pub struct PendingLaunches {
    entries: Mutex<HashMap<String, Launch>>,
}

impl PendingLaunches {
    pub fn new() -> Self {
        Self::default()
    }

    /// Parks `launch` for `label`, replacing whatever was parked there. One window
    /// acts on the most recent request only — the same "last one wins" rule
    /// [`cmdline::parse`] applies to positional arguments within one invocation.
    pub fn park(&self, label: &str, launch: Launch) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.insert(label.to_string(), launch);
        }
    }

    /// Returns the detach request parked for `label` **without removing it**.
    ///
    /// [`cmdline::Launch::Detach`] is the one kind that survives a read, and the
    /// reason is that a detached pane cannot decline its request. For the primary
    /// window, take-then-clear protects the user from a payload that outlived its
    /// usefulness: reload, and `git-desktop foo` must not re-open a tab that was closed
    /// after the first open (module doc). A detached pane has no such moment — the
    /// payload *is* the window's content, and the only way to stop displaying it is
    /// to close the window, which ends the process's use of the label outright.
    ///
    /// So clearing on the first pull buys nothing and costs the one failure mode
    /// worth designing against: reload a detached pane (Ctrl+R is deliberately left
    /// unbound in it — 4.7 keeps the browser reload available where the app has no
    /// equivalent) and the webview would ask "what window am I?", get nothing, and
    /// sit on a spinner with nothing left to ask. Keeping the entry is also what the
    /// label already guarantees: labels are never reused while their window exists
    /// ([`cmdline::next_detach_label`] picks the lowest index *no live window holds*),
    /// and a window is destroyed when its last tab closes (`lib/diffDetach`'s
    /// `close-innermost` lane), so no second pane can ever inherit a payload it was
    /// not built for.
    pub fn peek_detach(&self, label: &str) -> Option<Launch> {
        let entries = self.entries.lock().ok()?;
        match entries.get(label) {
            Some(launch @ Launch::Detach { .. }) => Some(launch.clone()),
            _ => None,
        }
    }

    /// Removes and returns the parked request only if it is the kind `accepts`
    /// wants; a request of another kind stays parked for its own collector.
    ///
    /// The webview pulls each payload kind with its own command and does so
    /// concurrently (`launchRequests.ts` awaits them in one `Promise.all`), so an
    /// unconditional take is a race that *silently drops* work: with a `Clone`
    /// parked, the path collector could remove it, find no path in it and answer
    /// `None`, and the clone collector would then find nothing at all — a cold-start
    /// `git-desktop clone <url>` that opens no dialog and reports no error. Filtering by
    /// kind keeps each request for the command that can act on it, which is what the
    /// per-kind command surface already promises.
    pub fn take_where(&self, label: &str, accepts: impl FnOnce(&Launch) -> bool) -> Option<Launch> {
        let mut entries = self.entries.lock().ok()?;
        let is_wanted = entries.get(label).map(accepts).unwrap_or(false);
        if is_wanted {
            entries.remove(label)
        } else {
            None
        }
    }

    /// Labels holding an undelivered request; diagnostics only.
    #[cfg(test)]
    fn labels(&self) -> Vec<String> {
        let mut labels: Vec<String> = self
            .entries
            .lock()
            .map(|entries| entries.keys().cloned().collect())
            .unwrap_or_default();
        labels.sort();
        labels
    }
}

/// Pushes a request to a window that is already up. Returns the event names sent so
/// the caller can distinguish "asked to open X" from "nothing to ask" —
/// [`Launch::NoTarget`] is what a second double-click of the app icon means on
/// Windows, and it still has to do something (see below).
pub fn deliver_to_window<R: tauri::Runtime>(
    app: &AppHandle<R>,
    label: &str,
    launch: &Launch,
) -> Vec<&'static str> {
    let mut sent = Vec::new();
    if let Some(path) = cmdline::path_event_payload(launch) {
        if app.emit_to(label, OPEN_PATH_EVENT, path).is_ok() {
            sent.push(OPEN_PATH_EVENT);
        }
    }
    if let Some(url) = cmdline::clone_event_payload(launch) {
        if app.emit_to(label, CLONE_REQUEST_EVENT, url).is_ok() {
            sent.push(CLONE_REQUEST_EVENT);
        }
    }
    // Even with no payload to send, the window must come back: launching the app
    // while its window is minimised or behind others is a "show me the app"
    // gesture, and a no-op feels like a dead shortcut.
    focus_window(app, label);
    sent
}

/// Opens a window of its own (4.7 「每窗口 = 独立 webview」) and parks `launch` for
/// it.
///
/// The label comes from [`cmdline::next_window_label`], or from
/// [`cmdline::next_detach_label`] for a detached pane, so it always matches the
/// capability glob in `capabilities/default.json`: a label outside that glob has
/// **no** IPC permissions at all, which presents to the user as a window that
/// renders but never responds. The namespace also tells that window what it is
/// before its first effect runs — see [`cmdline::DETACH_WINDOW_PREFIX`].
pub fn open_new_window<R: tauri::Runtime>(
    app: &AppHandle<R>,
    pending: &PendingLaunches,
    launch: Launch,
) -> Result<String, ApiError> {
    let existing: Vec<String> = app.webview_windows().keys().cloned().collect();
    // Decided once, before `launch` is moved into the parking slot below, and used
    // for both the label namespace and the frame — the two things that make a
    // detached window a detached window.
    let detached = matches!(launch, Launch::Detach { .. });
    let label = if detached {
        cmdline::next_detach_label(&existing)
    } else {
        cmdline::next_window_label(&existing)
    }
    .ok_or_else(|| {
        ApiError::new("cli.window_limit", "error.window_limit")
            .with_context(cmdline::MAX_EXTRA_WINDOWS.to_string())
    })?;

    // Parked *before* the window is built: the webview asks for its request as soon
    // as it mounts, and a request parked after that question would never be seen.
    if launch != Launch::NoTarget {
        pending.park(&label, launch);
    }

    let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::default())
        .title(cmdline::MAIN_WINDOW_LABEL)
        .focused(true);
    // A detached pane is built at the primary window's inner size. Without this it
    // inherits the *library's* default frame — a size this product never chose, which
    // is exactly the kind of unexplained number DESIGN.md forbids.
    //
    // Why *that* size: the honest answer is "the size of the pane the user pulled
    // out", and the shell cannot know it — the pane's rectangle lives in another
    // webview's layout, and putting it on the wire would make `DetachDto` carry UI
    // geometry, which 4.7 keeps out of the shell's request surface. The primary
    // window's inner area is therefore the one measured value available here, and it
    // errs on the useful side: a Diff pane detached to compare against a second one
    // is worth as much width as the source window had, and the OS cascades the
    // position so the two are not stacked. (The window-state plugin is filtered by
    // `cmdline::is_detach_label` in `main.rs`, so a detached pane's geometry is never
    // cached either: every detach starts from this same predictable frame rather than
    // from wherever an earlier pane of the same index happened to close.)
    //
    // The same minimum the product chose for its windows, re-applied to this one.
    //
    // It has to be re-applied because the minimum is *per window*: the `min_width` /
    // `min_height` declared for the `main` entry of `tauri.conf.json` (DESIGN.md 5.2
    // 「窗口 1440×900，最小 1100×700」) are read only while that window is built. A
    // window built here would otherwise have no OS minimum at all, so a detached pane
    // could be dragged to a frame the layout cannot survive — and unlike the primary
    // window it has no tab strip or status bar to absorb the squeeze, so the first
    // thing to disappear is the Diff text itself.
    //
    // Read from the config instead of restated as two numbers: this product has exactly
    // one chosen window minimum, and a second copy of it here could only drift. There
    // is deliberately *no* fallback value — if the declaration ever goes away, "no OS
    // minimum, the CSS floor alone holds" is the honest reading of that config, whereas
    // an invented default would silently re-decide 5.2.
    //
    // Units: `min_inner_size` takes logical pixels, and so does the config (unlike
    // `inner_size()` below, which returns physical ones). The UI's own floor
    // (`.ag-app`'s `min-width`/`min-height`) is the same pair and keeps the layout
    // intact even when the zoom setting makes the content larger than the frame,
    // because the shell cannot see that zoom — so this minimum only has to hold at
    // 100%, which is where it earns its keep: it resists the drag instead of letting
    // the pane clip silently.
    if detached {
        if let Some(declared) = app
            .config()
            .app
            .windows
            .iter()
            .find(|entry| entry.label == cmdline::MAIN_WINDOW_LABEL)
        {
            if let (Some(width), Some(height)) = (declared.min_width, declared.min_height) {
                builder = builder.min_inner_size(width, height);
            }
        }
        if let Some(primary) = app.get_webview_window(cmdline::MAIN_WINDOW_LABEL) {
            // A failed `inner_size`/`scale_factor` leaves the library default rather
            // than guessing a scale factor: those calls fail only on a window the OS
            // has already torn down, and a wrong scale would size the pane wrong by
            // the display's DPI.
            if let (Ok(size), Ok(scale)) = (primary.inner_size(), primary.scale_factor()) {
                builder = builder.inner_size(size.width as f64 / scale, size.height as f64 / scale);
            }
        }
    }
    builder.build().map_err(|error| {
        // The label is the one thing the user can act on ("close a window"), so
        // it belongs in the context the error card shows.
        ApiError::new("cli.window_open", "error.window_open_failed")
            .with_context(format!("{label}: {error}"))
    })?;
    Ok(label)
}

/// Applies a launch to the running process. Single entry point for both argv
/// sources (cold start and the single-instance forward) so the two can never drift.
///
/// `app` must already own its primary window; during the plugin-initialisation
/// callback the caller parks the request instead and lets [`apply_parked`] run once
/// the window exists.
pub fn apply<R: tauri::Runtime>(app: &AppHandle<R>, pending: &PendingLaunches, launch: Launch) {
    if launch.wants_new_window() {
        match open_new_window(app, pending, launch.clone()) {
            Ok(_) => return,
            Err(error) => {
                // "Open in a new window" degrades to "open in this window" plus a
                // visible error, never to a silent nothing.
                tracing::warn!(target: "launch", ?error, "falling back to the primary window");
                let _ = app.emit_to(
                    cmdline::MAIN_WINDOW_LABEL,
                    LAUNCH_ERROR_EVENT,
                    error.clone(),
                );
            }
        }
    }
    deliver_to_window(app, cmdline::MAIN_WINDOW_LABEL, &launch);
}

/// Brings the primary window back into view without delivering a request. Used at
/// startup, where the payload must stay parked for the webview to collect.
pub fn focus_primary<R: tauri::Runtime>(app: &AppHandle<R>) {
    focus_window(app, cmdline::MAIN_WINDOW_LABEL);
}

/// Brings one window back into view. Shared by both delivery paths, and deliberately
/// ignoring the results: window-manager calls fail on a window that is already
/// focused, and a failed focus must never turn into a failed launch.
fn focus_window<R: tauri::Runtime>(app: &AppHandle<R>, label: &str) {
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Resolves the argv of a *cold* start: the process' own arguments, read through
/// `args_os` so a non-UTF-8 path survives, and the process' working directory,
/// which is the shell directory the user typed in.
pub fn startup_request() -> Launch {
    let argv: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    cmdline::parse(argv, &crate::cmdline::startup_cwd())
}

/// Pulls the path parked for the calling window, once. The webview calls this on
/// mount, *before* it registers the `open-path` listener, so a cold-start request
/// cannot be missed; see the module doc for why an event alone is not enough.
///
/// Deliberately synchronous, unlike most commands here: the work is one mutex
/// hand-off with no filesystem or git access, and this call sits on the critical
/// path of the first paint (3 「切换仓库 < 100ms」 applies to the cold start too), so
/// routing it through `spawn_blocking` would only add a round-trip.
#[tauri::command]
pub fn cli_take_open_path(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, crate::AppState>,
    request_id: crate::request::RequestId,
) -> Option<String> {
    crate::request::timed_answer("cli_take_open_path", None, &request_id, move || {
        let launch = state.pending.take_where(window.label(), |launch| {
            matches!(
                launch,
                Launch::OpenPath { .. } | Launch::OpenPathNewWindow { .. }
            )
        })?;
        cmdline::path_event_payload(&launch)
    })
}

/// Opens one more window from the UI (DESIGN.md 2.12.2: the tab menu's
/// 「Open in New Window」 and the tab strip's 「New Window」).
///
/// Same plumbing as `--new-window` (the 4.7 escape hatch): [`open_new_window`]
/// takes the label from [`cmdline::next_window_label`] — a label outside the
/// capability glob in `capabilities/default.json` would have no IPC permissions
/// at all — and parks `path` under that label as an `OpenPathNewWindow` request,
/// so the new window opens exactly the repository the user right-clicked,
/// identical to what `git-desktop --new-window <path>` would do (2.13.4).
///
/// `path = None` parks nothing: the window restores its session like any cold
/// start, which is the blank 「New Window」 item.
///
/// Unlike [`cli_take_open_path`] this is async: creating a webview is real work,
/// and the async runtime keeps it off the command-thread path the first paint of
/// *this* window still depends on.
#[tauri::command]
pub async fn window_new(
    app: AppHandle,
    state: tauri::State<'_, crate::AppState>,
    path: Option<String>,
    request_id: crate::request::RequestId,
) -> Result<String, ApiError> {
    let launch = match path {
        Some(path) => Launch::OpenPathNewWindow {
            path: std::path::PathBuf::from(path),
        },
        None => Launch::NoTarget,
    };
    // The window-limit / open failures (`cli.window_limit`, `cli.window_open`)
    // go back to the caller instead of falling back to this window: the click
    // explicitly asked for a second window, and App.tsx's launch-error precedent
    // makes a downgrade a visible notice, never a silent one (module doc).
    crate::request::timed("window_new", None, &request_id, move || async move {
        open_new_window(&app, &state.pending, launch)
    })
    .await
}

/// Pulls the clone URL parked for the calling window, once. Paired with
/// [`cli_take_open_path`] rather than folded into one command because the webview
/// reacts to each with a different action (open a tab vs. open a dialog), and a
/// single payload carrying both would force the UI to guess precedence.
#[tauri::command]
pub fn cli_take_clone_url(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, crate::AppState>,
    request_id: crate::request::RequestId,
) -> Option<String> {
    crate::request::timed_answer("cli_take_clone_url", None, &request_id, move || {
        let launch = state.pending.take_where(window.label(), |launch| {
            matches!(launch, Launch::Clone { .. } | Launch::CloneNewWindow { .. })
        })?;
        cmdline::clone_event_payload(&launch)
    })
}

/// Asks the shell to detach one Diff pane into a window of its own (DESIGN.md 缺口二
/// 「在独立窗口中打开」, D75 缺口二 对盘更正 / D100 ⑥).
///
/// The window is built by [`open_new_window`] and the payload parked under its label,
/// which is exactly the `--new-window` plumbing (4.7): the new webview reads its
/// target with [`cli_peek_detach`] on mount, before any listener exists.
///
/// Deliberately *not* a `RepoCommand`: this creates a window, and window lifecycle is
/// the shell's job — the engine has no `WindowHandle` and DESIGN.md 4.7 keeps 「每窗口
/// = 独立 webview」 there. Routing it through the router would also put a UI-shaped
/// failure (`cli.window_limit`) behind the repo-command envelope, where the tab it was
/// clicked in is not even known.
///
/// Same failure posture as [`window_new`]: the limit/open errors go back to the caller
/// instead of silently detaching into this window, because the click explicitly asked
/// for a second window (module doc: 「never a silent downgrade」).
#[tauri::command]
pub async fn tab_detach(
    app: AppHandle,
    state: tauri::State<'_, crate::AppState>,
    detach: git_core::api::DetachDto,
    request_id: crate::request::RequestId,
) -> Result<String, ApiError> {
    crate::request::timed("tab_detach", None, &request_id, move || async move {
        open_new_window(&app, &state.pending, Launch::Detach { detach })
    })
    .await
}

/// Reads the detach request parked for the calling window, **without consuming it**.
///
/// A separate command from [`cli_take_open_path`] for the same reason the clone pull
/// is: the webview reacts to each with a different action, and — now that three kinds
/// can be parked — an unconditional take would let one collector consume and discard
/// another kind's request. Each command claims only its own kind.
///
/// The name says *peek* rather than *take* because this kind is the one that survives
/// the read: see [`PendingLaunches::peek_detach`] for why a detached pane must find the
/// same request after a reload, where the other two collectors must not.
#[tauri::command]
pub fn cli_peek_detach(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, crate::AppState>,
    request_id: crate::request::RequestId,
) -> Option<git_core::api::DetachDto> {
    crate::request::timed_answer("cli_peek_detach", None, &request_id, move || {
        match state.pending.peek_detach(window.label())? {
            Launch::Detach { detach } => Some(detach),
            _ => None,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn cwd() -> PathBuf {
        PathBuf::from(if cfg!(windows) { "C:\\work" } else { "/work" })
    }

    /// The two predicates the production collectors use, spelled once here so a test
    /// that asserts "handed out once" asserts it about the *live* claim shape. The
    /// unconditional `take` this file used to expose was removed precisely because
    /// collecting every kind with one call is the race [`take_where`] documents.
    fn wants_path(launch: &Launch) -> bool {
        matches!(
            launch,
            Launch::OpenPath { .. } | Launch::OpenPathNewWindow { .. }
        )
    }

    fn wants_clone(launch: &Launch) -> bool {
        matches!(launch, Launch::Clone { .. } | Launch::CloneNewWindow { .. })
    }

    #[test]
    fn a_parked_request_is_handed_out_once() {
        let pending = PendingLaunches::new();
        let request = Launch::OpenPath { path: cwd() };
        pending.park(cmdline::MAIN_WINDOW_LABEL, request.clone());
        assert_eq!(
            pending.take_where(cmdline::MAIN_WINDOW_LABEL, wants_path),
            Some(request)
        );
        assert_eq!(
            pending.take_where(cmdline::MAIN_WINDOW_LABEL, wants_path),
            None
        );
        assert!(
            pending.labels().is_empty(),
            "a delivered request must not linger and re-open a closed tab"
        );
    }

    #[test]
    fn requests_are_isolated_per_window() {
        let pending = PendingLaunches::new();
        pending.park(
            "main",
            Launch::OpenPath {
                path: cwd().join("a"),
            },
        );
        pending.park(
            "main-1",
            Launch::OpenPath {
                path: cwd().join("b"),
            },
        );
        assert_eq!(
            pending.take_where("main-1", wants_path),
            Some(Launch::OpenPath {
                path: cwd().join("b")
            })
        );
        assert_eq!(
            pending.take_where("main", wants_path),
            Some(Launch::OpenPath {
                path: cwd().join("a")
            })
        );
    }

    #[test]
    fn a_later_request_replaces_an_undelivered_one() {
        let pending = PendingLaunches::new();
        pending.park(
            "main",
            Launch::OpenPath {
                path: cwd().join("old"),
            },
        );
        pending.park("main", Launch::Clone { url: "u".into() });
        assert_eq!(
            pending.take_where("main", wants_clone),
            Some(Launch::Clone { url: "u".into() })
        );
        // The replaced request is gone from the store, not merely hidden: a later
        // mount must not pick up an `git-desktop foo` the second invocation superseded.
        assert!(pending.labels().is_empty());
        assert_eq!(pending.take_where("main", wants_path), None);
    }

    #[test]
    fn payloads_split_by_request_kind() {
        let open = Launch::OpenPath {
            path: cwd().join("repo"),
        };
        assert!(cmdline::path_event_payload(&open).is_some());
        assert!(cmdline::clone_event_payload(&open).is_none());

        let clone = Launch::Clone {
            url: "https://example.test/a/b".into(),
        };
        assert!(cmdline::clone_event_payload(&clone).is_some());
        assert!(cmdline::path_event_payload(&clone).is_none());

        assert!(cmdline::path_event_payload(&Launch::NoTarget).is_none());
        assert!(cmdline::clone_event_payload(&Launch::NoTarget).is_none());
    }

    #[test]
    fn new_window_variants_still_carry_their_payload() {
        let open = Launch::OpenPathNewWindow {
            path: cwd().join("repo"),
        };
        assert!(open.wants_new_window());
        assert_eq!(
            cmdline::path_event_payload(&open),
            Some(cwd().join("repo").display().to_string())
        );
        let clone = Launch::CloneNewWindow { url: "u".into() };
        assert!(clone.wants_new_window());
        assert_eq!(cmdline::clone_event_payload(&clone), Some("u".to_string()));
    }

    /// A detached pane finds its request again after a reload, and nothing else does.
    ///
    /// This pins the *asymmetry*, because both halves can silently regress: a future
    /// change that routes `cli_peek_detach` through a consuming claim strands a
    /// reloaded pane on a spinner (the failure [`PendingLaunches::peek_detach`] exists
    /// to prevent), and one that stops clearing an `OpenPath` makes a stale
    /// `git-desktop foo` re-open a tab the user closed. Asserting both in one test is the
    /// point — a reader who changes one side sees the other in the same diff.
    #[test]
    fn a_detach_request_survives_the_read_but_a_path_does_not() {
        let dto = git_core::api::DetachDto {
            repo_path: cwd().display().to_string(),
            path: "src/main.rs".into(),
            target: git_core::api::DiffTargetDto::Staged,
        };
        let detach = Launch::Detach {
            detach: dto.clone(),
        };
        let pending = PendingLaunches::new();
        pending.park("main-d1", detach.clone());

        assert_eq!(pending.peek_detach("main-d1"), Some(detach.clone()));
        assert_eq!(
            pending.peek_detach("main-d1"),
            Some(detach),
            "the second read is the reload; the pane has no other way to learn what it is"
        );
        assert_eq!(
            pending.take_where("main-d1", |launch| matches!(
                launch,
                Launch::OpenPath { .. } | Launch::OpenPathNewWindow { .. }
            )),
            None,
            "the path collector must not consume a detach it cannot act on"
        );
        assert!(
            matches!(
                pending.peek_detach("main-d1"),
                Some(Launch::Detach { detach }) if detach == dto
            ),
            "and the detach must still be there afterwards"
        );

        // The counter-half: the primary window's kinds are cleared by their read.
        pending.park(
            cmdline::MAIN_WINDOW_LABEL,
            Launch::OpenPath {
                path: cwd().join("repo"),
            },
        );
        assert!(pending.peek_detach(cmdline::MAIN_WINDOW_LABEL).is_none());
        let taken = pending.take_where(cmdline::MAIN_WINDOW_LABEL, |launch| {
            matches!(
                launch,
                Launch::OpenPath { .. } | Launch::OpenPathNewWindow { .. }
            )
        });
        assert!(taken.is_some());
        assert!(
            pending
                .take_where(cmdline::MAIN_WINDOW_LABEL, |_| true)
                .is_none(),
            "a delivered path must not survive to re-open a closed tab"
        );
    }
}
