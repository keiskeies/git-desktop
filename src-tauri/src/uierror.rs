//! The seam that gets a webview-side failure into the diagnostic log.
//!
//! ## Why this exists at all
//!
//! DESIGN.md 4.12.8 makes the diagnostic log the artifact support works from, and
//! 4.11 promises it stays local. Both promises assume the failure reached the log.
//! Until now the log only ever recorded what the Rust half saw: a command that
//! answered, a slow command, a startup refusal. The webview's own failures never
//! arrived, so the one class of defect that leaves the user staring at a blank
//! window — a React render error that unmounts the tree — produced a perfect log.
//! Support could confirm the app was healthy while the user could not see it.
//!
//! That is not hypothetical: the blank-first-screen investigation of round 93/94
//! ended at an infinite `useSyncExternalStore` update loop inside a dialog. React
//! 18 unmounted `#root` on the uncaught render error, the process stayed alive,
//! every engine command kept answering `result=ok`, and the only evidence in the
//! whole product was a devtools console nobody was looking at. The engine log said
//! nothing because nothing had gone wrong *in the engine*.
//!
//! ## Why the UI reports and the Rust side writes
//!
//! The UI could keep its own buffer, but a crashed renderer is exactly the code
//! whose memory you cannot trust, and a buffer that dies with the webview tells
//! support nothing about the crash that killed it. The Rust half owns the file,
//! the rotation and the clock already ([`crate::logging`]), so the webview's job
//! is to describe the failure and nothing else.
//!
//! ## Shape of the seam
//!
//! `ui_error` takes three plain strings rather than a DTO. The UI's report type
//! (see `ui/src/lib/uiCrash.ts`) is deliberately not mirrored into `bindings.ts`:
//! it is a diagnostic payload, not a contract the Rust half reads fields out of,
//! and a generated mirror would imply the engine branches on values it only
//! forwards. Answer type is `()` for the same reason — the caller is handling a
//! crash and has nothing to do with a success flag.
//!
//! ## What is recorded, and what is refused
//!
//! The strings arrive from a renderer that just misbehaved, so they are treated as
//! hostile input at a system boundary:
//!
//! * the level is fixed to `WARN`, not taken from the report — a page that can
//!   emit at `ERROR` can flood the file and bury the real signal, and a render
//!   crash is already reported to the user by the fallback UI, so the log's job is
//!   evidence rather than alarm;
//! * `kind` is matched against the closed set the UI is allowed to send; anything
//!   else is refused rather than written, so the log cannot accrete one spelling
//!   per string a future refactor invents;
//! * the message and stack are not re-capped here. [`crate::logging`] bounds every
//!   field when it renders the line, and a second cap in this file would be a
//!   second number to keep honest.
//!
//! One page bug loops (a broken animation frame throws every frame), so the
//! caller-side dedupe in `uiCrash.ts` is the first volume control. This module
//! keeps a second, independent one — see [`UI_ERROR_BURST_PER_SECOND`] — because
//! the seam is open to any code in any webview, including a detached second window
//! whose copy of that module keeps its own counter.

use crate::{blocking, logging, request};
use git_core::api::ApiError;

/// The `kind` values the UI is allowed to report.
///
/// A closed list rather than a free string: the log is greppable by `kind=`, and a
/// field whose vocabulary is whatever the caller invented cannot be searched or
/// counted. A report with any other spelling is refused (see the module header),
/// which also turns an outdated UI into a silent no-op during development instead
/// of slow pollution of users' logs.
const UI_ERROR_KINDS: &[&str] = &[
    // A React render pass threw; the error boundary owns this one and is the only
    // reporter that also knows a component stack.
    "render",
    // A `window` `error` listener fired: an uncaught throw outside React.
    "error",
    // A rejected promise nobody handled.
    "unhandledrejection",
    // An effect decided, imperatively, that a failure it caught is a crash rather
    // than a decision (`uiCrash.ts`'s `effect` escape hatch). Refusing it would
    // make the UI's documented kind a silent no-op — the failure mode the module
    // header says an outdated UI should never hit for a kind the UI still ships.
    "effect",
];

/// Share of the log's retained history a crash reporter may take per session.
///
/// A quarter because that is the largest share that leaves the product promise in
/// [`logging`] intact while a crash reporter is running: the retention floor there
/// is [`logging::LOG_RETAINED_LINES_MIN`] lines of *command* history — a user who
/// says "it broke this morning" has to find this morning — and a user reporting a
/// crash needs the commands that led to it more than they need the fortieth copy of
/// the same stack. Three quarters of the retained history therefore stays available
/// to normal traffic at the worst possible moment.
const UI_ERROR_SESSION_SHARE: u64 = 4;

/// Reports one process may contribute before this module goes quiet.
///
/// Derived, not chosen: [`logging`] guarantees it retains
/// `LOG_TOTAL_MAX_BYTES / LOG_LINE_MAX_BYTES` lines at the worst-case line size, so
/// `that / UI_ERROR_SESSION_SHARE` is how many crash reports fit while the promise
/// above still holds. Raising the log's byte budget or lowering its field cap moves
/// this ceiling with them, which is the whole reason it is computed here instead of
/// written down.
///
/// Going quiet is terminal, and [`UI_ERROR_QUIET_MESSAGE`] is written when it
/// happens: a log that simply stops mid-loop reads as "the crash healed", which is
/// the opposite of the truth.
const UI_ERROR_SESSION_MAX: u32 = {
    let retained_lines = logging::LOG_TOTAL_MAX_BYTES / logging::LOG_LINE_MAX_BYTES as u64;
    let reports = retained_lines / UI_ERROR_SESSION_SHARE;
    // A ceiling of zero would switch the seam off, the one outcome this module
    // exists to prevent, so the floor is a single report.
    if reports == 0 || reports > u32::MAX as u64 {
        1
    } else {
        reports as u32
    }
};

/// The floor above is a compile-time guarantee, not a test-time one.
///
/// A `const` assert lives in every build, release included, while an `assert!` in a test
/// only runs when someone remembers to run the suite — and the property it states is the
/// one this module exists to protect: a ceiling of zero switches the seam off, so a
/// regression here must stop the build rather than turn the reporting off quietly.
/// Kept separate from the definition because the definition already satisfies it by
/// construction; that redundancy is the point, it means a future edit that drops the floor
/// is caught by the type checker's own pass instead of by a log full of nothing.
const _: () = assert!(UI_ERROR_SESSION_MAX >= 1);

/// `kind` carried by the marker line.
///
/// Deliberately outside [`UI_ERROR_KINDS`]: the marker belongs to this module, and a
/// renderer that guessed the spelling could not forge one into the log.
const UI_ERROR_QUIET_KIND: &str = "quiet";

/// Written once, in place of the reports the ceiling refused.
///
/// A log that simply stops mid-loop reads as "the crash healed", which is the
/// opposite of the truth. Its own line rather than a field on the last accepted
/// report, because the last accepted report is a real crash and support reads it as
/// one; the count of what was refused is a property of the ceiling, not of that crash.
const UI_ERROR_QUIET_MESSAGE: &str = "ui error reporting quiet";

/// Reports accepted per second, independent of the session allowance above.
///
/// Guards a different failure mode: a throw inside a `requestAnimationFrame` body
/// produces one report every frame (~60/s), which drains the session allowance in
/// seconds and buries the command history in rotation. Two per second is the count
/// one crash legitimately produces — React 18 renders a failing tree twice under
/// `StrictMode`, so a boundary's two reports must both survive — and any report
/// past that in the same second is a repeat of a stack already on disk.
///
/// The caller-side dedupe in `uiCrash.ts` is the primary control; this is the
/// backstop, because the seam is open to any code in any webview and a detached
/// second window keeps its own counter over there.
const UI_ERROR_BURST_PER_SECOND: u32 = 2;

/// Reports this second, reset by the first report of a new second.
///
/// The window starts unset rather than at `Instant::now()` because a `static`
/// initializer must be const-evaluable and `Instant::now` is not — `None` is also the
/// honest value, since no second has passed yet. A single mutex-and-instant pair
/// rather than a rate limiter: the seam is called from the webview's IPC thread at
/// roughly human speed, and the only thing being defended against is a loop. Lock
/// poisoning is ignored for the same reason the log writer ignores it ([`logging`]): a
/// panic elsewhere must not take the diagnostics with it, and this counter holds no
/// invariant worth keeping across one.
static UI_ERROR_BUDGET: std::sync::Mutex<(Option<std::time::Instant>, u32)> =
    std::sync::Mutex::new((None, 0));

/// Reports this process has accepted, compared against [`UI_ERROR_SESSION_MAX`].
///
/// Saturates rather than cycles: this counts reports per *process*, and a process is
/// the unit the log is written by. There is no session inside a session that would
/// justify resetting it, and a reset would let a long-lived process eventually fill
/// the file with crash lines after all — the ceiling exists to be permanent.
static UI_ERROR_SESSION_COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Whether [`UI_ERROR_QUIET_MESSAGE`] has been written.
///
/// A separate flag rather than "the counter passed the ceiling", because the counter
/// is what the ceiling compares against: letting refusals increment it would make the
/// marker's own condition depend on how many refusals happened, and a `u32` that
/// saturates at the ceiling could not distinguish the first refusal from the
/// millionth. `swap` gives the marker exactly one writer without a lock.
static UI_ERROR_QUIET_WRITTEN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Record one webview-side failure in the diagnostic log.
///
/// Deliberately never fails operationally: the caller is already handling a crash,
/// and a command whose job is to report a defect must not become a second defect
/// the UI has to handle. Every refusal path below answers `Ok(())` — an
/// unsupported `kind` and an exceeded rate are both "nothing to do here", not an
/// error the caller could act on. The only `Err` reachable is the framing
/// machinery's own.
#[tauri::command]
pub(crate) async fn ui_error(
    kind: String,
    message: String,
    stack: String,
    request_id: request::RequestId,
) -> Result<(), ApiError> {
    request::timed("ui_error", None, &request_id, move || {
        blocking(move || {
            // Both checks run inside the blocking closure on purpose: the point of
            // thinning a loop is to keep the *file* quiet, and the span this
            // command opens plus the dispatch line `timed` writes are per call
            // whatever happens here. A page that ignores the caller-side dedupe
            // therefore still costs one dispatch record per report it sends —
            // bounded by [`UI_ERROR_BURST_PER_SECOND`]'s owner being the caller —
            // which is why the UI's own cap is the primary control and this is the
            // backstop for a second window.
            if !UI_ERROR_KINDS.contains(&kind.as_str()) {
                return Ok(());
            }
            if !budget_allows() {
                let _ = note_quiet();
                return Ok(());
            }
            tracing::warn!(
                kind = kind.as_str(),
                message = message.as_str(),
                stack = stack.as_str(),
                "ui error",
            );
            Ok(())
        })
    })
    .await
}

/// Consume one report, answering whether one was left.
///
/// Both ceilings are checked, in the order that costs less: the session counter is
/// one atomic, the per-second window needs the mutex. A refusal consumes neither,
/// so a thinned report cannot erode the allowance that lets the *next* distinct
/// crash through.
fn budget_allows() -> bool {
    let session = UI_ERROR_SESSION_COUNT.fetch_add(0, std::sync::atomic::Ordering::Relaxed);
    if session >= UI_ERROR_SESSION_MAX {
        return false;
    }
    if !burst_allows() {
        return false;
    }
    UI_ERROR_SESSION_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    true
}

/// Write [`UI_ERROR_QUIET_MESSAGE`] the first time a report is refused.
///
/// Called on refusal rather than from the accepted path's tail, because the last
/// report a process accepts is not known until one more arrives and is turned away —
/// the marker is evidence about the *ceiling*, so it is written by the refusal.
///
/// Answers whether this call wrote it, so the at-most-once property is testable
/// without a tracing subscriber; the command body ignores the answer because a
/// refusal has nothing else to do either way.
fn note_quiet() -> bool {
    if UI_ERROR_QUIET_WRITTEN.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    tracing::warn!(
        kind = UI_ERROR_QUIET_KIND,
        message = UI_ERROR_QUIET_MESSAGE,
        accepted = UI_ERROR_SESSION_MAX as u64,
        "ui error",
    );
    true
}

/// Consume one report from the current second, answering whether one was left.
fn burst_allows() -> bool {
    let mut guard = match UI_ERROR_BUDGET.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let (window, seen) = &mut *guard;
    let now = std::time::Instant::now();
    // A fresh window is also what the very first report of the process gets: `None`
    // means "no second has been measured yet", which is the same state as "the last
    // one expired".
    if window.is_none_or(|started| now.duration_since(started) >= std::time::Duration::from_secs(1))
    {
        *window = Some(now);
        *seen = 0;
    }
    if *seen >= UI_ERROR_BURST_PER_SECOND {
        return false;
    }
    *seen += 1;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The session ceiling must be the log's arithmetic, not a number kept beside
    /// it. Asserting the derivation rather than the current value means the test
    /// still tells the truth after `logging` raises or tightens its own caps —
    /// which is the only reason the constant is computed in the first place.
    ///
    /// The "never zero" half of that story is NOT tested here: it is a `const` assert at
    /// [`UI_ERROR_SESSION_MAX`], because a floor checked only by a test is a floor that
    /// ships broken the moment someone skips the suite.
    #[test]
    fn session_ceiling_tracks_the_log_retention_arithmetic() {
        let retained_lines = logging::LOG_TOTAL_MAX_BYTES / logging::LOG_LINE_MAX_BYTES as u64;
        assert_eq!(
            UI_ERROR_SESSION_MAX,
            (retained_lines / UI_ERROR_SESSION_SHARE) as u32,
        );
    }

    /// One crash legitimately produces two reports (React 18 renders a failing
    /// tree twice under `StrictMode`), so both must survive; the third in the same
    /// second is a repeat of a stack already on disk.
    ///
    /// A single test rather than several, and it resets both counters itself: the
    /// two ceilings are process state, and cargo runs tests on parallel threads, so
    /// a second test driving the same counters would make both flaky.
    #[test]
    fn burst_gate_passes_a_pair_and_thins_the_rest() {
        let _serial = gate_serial();
        reset_gates();
        let mut accepted = 0;
        for _ in 0..(UI_ERROR_BURST_PER_SECOND + 3) {
            if budget_allows() {
                accepted += 1;
            }
        }
        assert_eq!(accepted, UI_ERROR_BURST_PER_SECOND);
        // The thinned reports consumed no session allowance: a loop must not be
        // able to spend the budget the next distinct crash needs.
        assert_eq!(
            UI_ERROR_SESSION_COUNT.load(std::sync::atomic::Ordering::Relaxed),
            UI_ERROR_BURST_PER_SECOND
        );
        UI_ERROR_SESSION_COUNT.store(0, std::sync::atomic::Ordering::Relaxed);
    }

    /// Once the session allowance is spent, nothing more is accepted — the
    /// behaviour that keeps a crash which out-survives the fallback UI from
    /// rewriting the user's command history.
    #[test]
    fn session_gate_eventually_refuses() {
        let _serial = gate_serial();
        reset_gates();
        UI_ERROR_SESSION_COUNT.store(UI_ERROR_SESSION_MAX, std::sync::atomic::Ordering::Relaxed);
        assert!(!budget_allows());
        UI_ERROR_SESSION_COUNT.store(0, std::sync::atomic::Ordering::Relaxed);
    }

    /// The marker for "we stopped reporting" is written by the first refusal and by
    /// no later one. Asserted through [`note_quiet`]'s return value rather than a
    /// captured subscriber: what the log says is `logging`'s business, what this
    /// module guarantees is that the line appears once per process.
    #[test]
    fn quiet_marker_is_written_once() {
        let _serial = gate_serial();
        reset_gates();
        assert!(note_quiet());
        assert!(!note_quiet());
        assert!(!note_quiet());
    }

    /// The marker must not be a `kind` the renderer can send, otherwise "reporting
    /// went quiet" becomes a string a page can forge into the log — and support is
    /// meant to read that line as coming from this module.
    #[test]
    fn quiet_kind_is_not_reportable_by_the_ui() {
        assert!(!UI_ERROR_KINDS.contains(&UI_ERROR_QUIET_KIND));
    }

    /// Both ceilings are process-wide state and cargo runs tests on parallel
    /// threads, so the tests that drive them hold this for their whole body —
    /// otherwise each test would thin the other's allowance and both would be
    /// flaky in the exact way the gate is supposed to be predictable.
    fn gate_serial() -> std::sync::MutexGuard<'static, ()> {
        TEST_SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Called with [`gate_serial`] held.
    fn reset_gates() {
        *UI_ERROR_BUDGET
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = (None, 0);
        UI_ERROR_SESSION_COUNT.store(0, std::sync::atomic::Ordering::Relaxed);
        UI_ERROR_QUIET_WRITTEN.store(false, std::sync::atomic::Ordering::Relaxed);
    }

    static TEST_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
}
