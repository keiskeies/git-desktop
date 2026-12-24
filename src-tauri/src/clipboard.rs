//! Native clipboard reads for the text-field edit menu (DESIGN.md 2.12.1).
//!
//! The menu shows Paste as enabled or disabled "按选区与剪贴板状态", so the UI
//! must ask whether the OS clipboard currently offers plain text, and later
//! hand that text to the focused field on click. The shipped engine
//! (Chromium 158 / WebView2) cannot answer either question from the web
//! platform: `document.queryCommandSupported('paste')` is false, and
//! `navigator.clipboard.readText()` blocks on a web permission prompt
//! (`navigator.permissions.query({ name: 'clipboard-read' })` resolves with
//! state `prompt`). A permission prompt on every right-click of a text field
//! would be worse than a missing Paste row, so no web clipboard permission is
//! granted: `capabilities/default.json` stays as it is (its own description
//! notes the custom command surface is application-defined, so these two
//! commands need no capability change), and the reads go through `arboard`.
//! The privacy budget matches DESIGN.md 4.10 ("数据只在需要期间存在"): clipboard
//! text lives only for the duration of the call that answers one UI question
//! or one click, is never logged and never leaves the process.
//!
//! The command pair:
//! - `clipboard_probe_text` answers the menu-enablement question, so "nothing
//!   text-shaped is here" is its negative answer `Ok(false)`, not a failure.
//!   arboard reports an empty clipboard and a non-text payload with the same
//!   `Error::ContentNotAvailable`, and both mean "disable Paste", so both map
//!   to `Ok(false)`. The probe reads the text and drops it immediately:
//!   arboard exposes no text-format-only query, so a probe that promises not
//!   to keep the payload is cheaper to audit than one that promises to read
//!   less of it.
//! - `clipboard_read_text` runs only on an explicit user click of the Paste
//!   row. If the clipboard lost its text between probe and click, that is
//!   reported as an error rather than pasted as an empty string, so the UI can
//!   tell "pasted nothing" apart from "the clipboard went away". It is also
//!   the one lane here that can carry an arbitrarily large payload, so the
//!   1 MiB message clause gates it — see [`refuse_if_over_cap`].
//!
//! Both commands construct a fresh `arboard::Clipboard` per call inside the
//! blocking closure: arboard's Windows implementation opens the OS clipboard
//! for a single transfer and closes it as soon as possible, so there is no
//! shared native handle worth caching and no lock to hold across the IPC
//! boundary's await point.
//!
//! Contention: `OpenClipboard` fails while another party (Explorer, a clipboard
//! manager, another thread) holds the clipboard, and arboard surfaces that as
//! `Error::ClipboardOccupied`. Ownership handoffs complete well under 100 ms in
//! practice, so [`CONTENTION_RETRIES`] retries spaced [`CONTENTION_BACKOFF`]
//! apart bound the worst-case added latency at 100 ms — below the ~250 ms
//! threshold at which a right-click stops feeling instant. Every other arboard
//! error returns immediately, because retrying it could not change the answer.
//! The classification and the retry schedule are pure functions that take the
//! operation and the pause as arguments, so the unit tests below drive the
//! whole state machine without a real clipboard (a headless CI box has none;
//! the single smoke test that does touch the OS clipboard is `#[ignore]`d).

use std::time::Duration;

use git_core::api::frames::IPC_MESSAGE_CAP_BYTES;
use git_core::api::ApiError;

use crate::blocking;

/// Extra attempts granted to the transient contention error after the first
/// try. The design point is the worst-case bound, not persistence: this many
/// retries at [`CONTENTION_BACKOFF`] add at most 100 ms (see the module doc),
/// which keeps the probe inside the ~250 ms instant-feel threshold.
const CONTENTION_RETRIES: usize = 2;

/// Pause between contention attempts. 50 ms is well under the sub-100 ms
/// window in which an OS clipboard ownership handoff completes in practice,
/// so the second retry nearly always finds the clipboard free again.
const CONTENTION_BACKOFF: Duration = Duration::from_millis(50);

/// What kind of answer a failed arboard attempt carries. Pure classification
/// of [`arboard::Error`] so the decision is testable without a clipboard.
#[derive(Debug, PartialEq)]
enum Action {
    /// The clipboard holds no plain text (empty, or a non-text payload). For
    /// the probe this is the negative answer, not a failure.
    Absent,
    /// Another party holds the clipboard; the operation may be retried within
    /// the [`CONTENTION_RETRIES`] budget.
    Contend,
    /// A hard fault (no clipboard support, conversion failure, unknown). The
    /// payload is arboard's own description, carried as `ApiError` context.
    Fault(String),
}

/// Maps arboard's error vocabulary onto [`Action`]. `arboard::Error` is
/// `#[non_exhaustive]`, so new upstream variants land in the fault arm and
/// fail fast rather than being retried on a guess.
fn classify(error: &arboard::Error) -> Action {
    match error {
        arboard::Error::ContentNotAvailable => Action::Absent,
        arboard::Error::ClipboardOccupied => Action::Contend,
        other => Action::Fault(other.to_string()),
    }
}

/// Why a clipboard operation did not produce text, after the retry budget.
#[derive(Debug, PartialEq)]
enum Failure {
    /// No plain text was available (never produced by the retry loop for a
    /// reason that a retry could fix — see [`classify`]).
    NoText,
    /// The contention error survived the whole [`CONTENTION_RETRIES`] budget.
    Busy,
    /// A non-retryable arboard fault with its description.
    Fault(String),
}

impl Failure {
    /// Diagnostic codes are the `clipboard.<cause>` namespace; the two
    /// translation keys (`clipboard.text_unavailable` for the probe-vs-click
    /// race, `clipboard.read_failed` for everything a user could see fail)
    /// exist in both locales — `ui/scripts/check-i18n.mjs` enforces that.
    /// `command` names the failing command so the log context distinguishes
    /// probe failures from read failures that share a code.
    /// `to_*`, not `into_*`, and it borrows: the fault description is only ever
    /// formatted into the context string, so nothing here needs to own the
    /// failure, and keeping the house name `to_api_error` means one grep finds
    /// every error conversion in the shell.
    fn to_api_error(&self, command: &'static str) -> ApiError {
        match self {
            Failure::NoText => {
                ApiError::new("clipboard.text_unavailable", "clipboard.text_unavailable")
                    .with_context(command)
            }
            Failure::Busy => {
                ApiError::new("clipboard.busy", "clipboard.read_failed").with_context(command)
            }
            Failure::Fault(detail) => ApiError::new("clipboard.fault", "clipboard.read_failed")
                .with_context(format!("{command}: {detail}")),
        }
    }
}

/// Runs `op`, retrying only the contention error: at most one initial attempt
/// plus [`CONTENTION_RETRIES`] retries, pausing through `pause` in between.
/// `pause` is a parameter so tests can record the schedule instead of sleeping
/// and can run the state machine without a clipboard or a clock.
fn attempt_with_retry<T>(
    mut op: impl FnMut() -> Result<T, arboard::Error>,
    mut pause: impl FnMut(Duration),
) -> Result<T, Failure> {
    let mut retries_left = CONTENTION_RETRIES;
    loop {
        match op() {
            Ok(value) => return Ok(value),
            Err(error) => match classify(&error) {
                Action::Absent => return Err(Failure::NoText),
                Action::Fault(detail) => return Err(Failure::Fault(detail)),
                Action::Contend => {
                    if retries_left == 0 {
                        return Err(Failure::Busy);
                    }
                    retries_left -= 1;
                    pause(CONTENTION_BACKOFF);
                }
            },
        }
    }
}

/// One real clipboard read: open the clipboard, ask for text, close it again
/// (the `Clipboard` is dropped at the end of this call, which is the point of
/// per-call construction — see the module doc).
fn read_attempt() -> Result<String, arboard::Error> {
    arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get_text())
}

/// Gate on the read lane's answer: hand `text` back untouched when it fits one
/// IPC message, refuse it when it does not. DESIGN.md 4.10 「单条消息上限
/// 1MB，超出分块」 caps every message on the wire, and this lane is the last
/// payload on it whose size the user controls — copying a large log file and
/// clicking Paste would otherwise push an unbounded JSON string through the
/// channel. The bound reuses [`IPC_MESSAGE_CAP_BYTES`] rather than restating
/// a number: the clause caps the *message*, so the largest clipboard text this
/// lane can honestly answer is exactly one message, and a second constant
/// citing the same clause is a second constant that could drift away from it.
///
/// The refusal has no truncating alternative on purpose. Silently cutting the
/// text in half would put into a commit message something the user did not
/// copy, which the project's honesty rule (「绿色不许撒谎」) forbids for
/// anything the user reads as their own data; a refusal is a sentence they can
/// act on — copy less, or paste elsewhere. The byte count and the cap ride in
/// `context` so the 「显示详情」 panel can show why the refusal fired and what
/// the ceiling was, without either number living in localised copy.
///
/// The frame path the response lanes use for over-cap payloads
/// (`git_core::app::frames::FrameVault`) is deliberately *not* used here: the
/// clipboard lane is a one-shot read the UI asks for on an explicit keystroke,
/// and re-asking for a chunk later would assemble text from two different
/// clipboards the moment the user copies something in between, while the
/// vault's token contract assumes an immutable body. Chunking a clipboard
/// would trade a refusal the user can act on for an assembled lie.
///
/// `text.len()` is bytes, not `chars().count()`: the clause bounds the wire
/// length of the message, and the wire carries UTF-8, so counting code points
/// would understate a CJK payload and let it through past the cap this
/// function exists to enforce.
fn refuse_if_over_cap(text: String) -> Result<String, ApiError> {
    if text.len() > IPC_MESSAGE_CAP_BYTES {
        return Err(
            ApiError::new("clipboard.too_large", "clipboard.too_large").with_context(format!(
                "clipboard_read_text: {} bytes, cap {} bytes",
                text.len(),
                IPC_MESSAGE_CAP_BYTES
            )),
        );
    }
    Ok(text)
}

/// True when the clipboard currently offers plain text; drives the Paste row's
/// enabled state in the edit menu. Empty or non-text content answers
/// `Ok(false)`; see the module doc for the full contract.
#[tauri::command]
pub(crate) async fn clipboard_probe_text(
    request_id: crate::request::RequestId,
) -> Result<bool, ApiError> {
    crate::request::timed("clipboard_probe_text", None, &request_id, move || {
        blocking(|| {
            match attempt_with_retry(read_attempt, std::thread::sleep) {
                // The String is dropped right here; the probe keeps nothing.
                Ok(_) => Ok(true),
                Err(Failure::NoText) => Ok(false),
                Err(failure) => Err(failure.to_api_error("clipboard_probe_text")),
            }
        })
    })
    .await
}

/// The clipboard's plain text, for one explicit Paste click. Only ever called
/// from the menu row's action, never speculatively — the privacy stance in the
/// module doc depends on read volume being one per user intent. An over-cap
/// payload is refused, never truncated and never framed: [`refuse_if_over_cap`]
/// carries that decision and its reasons.
#[tauri::command]
pub(crate) async fn clipboard_read_text(
    request_id: crate::request::RequestId,
) -> Result<String, ApiError> {
    crate::request::timed("clipboard_read_text", None, &request_id, move || {
        blocking(|| {
            attempt_with_retry(read_attempt, std::thread::sleep)
                .map_err(|failure| failure.to_api_error("clipboard_read_text"))
                .and_then(refuse_if_over_cap)
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The classification table pinned against arboard's real variants: only
    /// `ContentNotAvailable` is "no text" and only `ClipboardOccupied` is
    /// retryable; everything else fails fast.
    #[test]
    fn classifies_occupied_and_absent_exactly() {
        assert!(matches!(
            classify(&arboard::Error::ContentNotAvailable),
            Action::Absent
        ));
        assert!(matches!(
            classify(&arboard::Error::ClipboardOccupied),
            Action::Contend
        ));
        for hard in [
            arboard::Error::ClipboardNotSupported,
            arboard::Error::ConversionFailure,
            arboard::Error::Unknown {
                description: "test".to_string(),
            },
        ] {
            assert!(
                matches!(classify(&hard), Action::Fault(_)),
                "{hard} must fail fast, not retry"
            );
        }
    }

    #[test]
    fn success_returns_immediately_without_pausing() {
        let mut calls = 0;
        let mut pauses = Vec::new();
        let result = attempt_with_retry(
            || {
                calls += 1;
                Ok("text")
            },
            |delay| pauses.push(delay),
        );
        assert_eq!(result, Ok("text"));
        assert_eq!(calls, 1);
        assert!(pauses.is_empty());
    }

    #[test]
    fn contention_retries_then_succeeds() {
        let mut calls = 0;
        let mut pauses = Vec::new();
        let result: Result<&str, Failure> = attempt_with_retry(
            || {
                calls += 1;
                if calls == 1 {
                    Err(arboard::Error::ClipboardOccupied)
                } else {
                    Ok("text")
                }
            },
            |delay| pauses.push(delay),
        );
        assert!(matches!(result, Ok("text")));
        assert_eq!(calls, 2);
        assert_eq!(pauses, vec![CONTENTION_BACKOFF]);
    }

    /// The documented schedule: exactly `CONTENTION_RETRIES` pauses of exactly
    /// `CONTENTION_BACKOFF` after the initial try, then `Busy` — and the total
    /// stays inside the 100 ms budget the module doc justifies (the ~250 ms
    /// instant-feel threshold is the reason for that budget).
    #[test]
    fn contention_budget_bounds_worst_case_latency() {
        let mut calls = 0;
        let mut pauses = Vec::new();
        let result: Result<&str, Failure> = attempt_with_retry(
            || {
                calls += 1;
                Err(arboard::Error::ClipboardOccupied)
            },
            |delay| pauses.push(delay),
        );
        assert!(matches!(result, Err(Failure::Busy)));
        assert_eq!(calls, CONTENTION_RETRIES + 1);
        assert_eq!(pauses, vec![CONTENTION_BACKOFF; CONTENTION_RETRIES]);
        let worst_case = CONTENTION_RETRIES as u32 * CONTENTION_BACKOFF.as_millis() as u32;
        assert!(
            worst_case <= 100,
            "the retry schedule may not exceed its documented 100 ms budget"
        );
    }

    /// Absent and Fault are terminal on the first try: retrying them cannot
    /// change the answer, and every wasted retry spends probe latency.
    #[test]
    fn non_contention_failures_return_on_the_first_attempt() {
        for (error, expect_no_text) in [
            (arboard::Error::ContentNotAvailable, true),
            (arboard::Error::ClipboardNotSupported, false),
        ] {
            let mut calls = 0;
            let mut pauses = Vec::new();
            let result: Result<&str, Failure> = attempt_with_retry(
                || {
                    calls += 1;
                    Err(error.clone_kind())
                },
                |delay| pauses.push(delay),
            );
            let failed = matches!(
                (&result, expect_no_text),
                (Err(Failure::NoText), true) | (Err(Failure::Fault(_)), false)
            );
            assert!(failed, "{error} must be terminal");
            assert_eq!(calls, 1);
            assert!(pauses.is_empty());
        }
    }

    /// Helper so the loop above can feed a fresh error each attempt (the
    /// closure must be callable again even though the first outcome is
    /// terminal, because `attempt_with_retry` takes `FnMut`).
    trait CloneKind {
        fn clone_kind(&self) -> arboard::Error;
    }
    impl CloneKind for arboard::Error {
        fn clone_kind(&self) -> arboard::Error {
            match self {
                arboard::Error::ContentNotAvailable => arboard::Error::ContentNotAvailable,
                arboard::Error::ClipboardNotSupported => arboard::Error::ClipboardNotSupported,
                other => arboard::Error::Unknown {
                    description: other.to_string(),
                },
            }
        }
    }

    /// The gate's boundary, pinned on both sides: a payload of exactly one
    /// message is what the clause still allows through, one byte more is what
    /// it forbids — so an off-by-one flip of `>` to `>=` (or of the comparison
    /// direction) fails here rather than shipping a cap that silently accepts
    /// 1 MiB + 1 B or refuses exactly 1 MiB. The refusal must also stay
    /// diagnosable: code, key, and both numbers in `context` are what the
    /// 「显示详情」 panel shows, and a refusal that lost them could not be
    /// told apart from any other `clipboard` fault.
    #[test]
    fn at_cap_answers_and_one_byte_over_refuses() {
        let at_cap = "x".repeat(IPC_MESSAGE_CAP_BYTES);
        assert!(
            refuse_if_over_cap(at_cap).is_ok(),
            "exactly one message of text must still be answerable"
        );
        let over = "x".repeat(IPC_MESSAGE_CAP_BYTES + 1);
        let refusal = refuse_if_over_cap(over).expect_err("one byte over must refuse");
        assert_eq!(refusal.code, "clipboard.too_large");
        assert_eq!(refusal.message_key, "clipboard.too_large");
        let context = refusal.context.expect("the refusal must carry its numbers");
        assert!(context.contains(&(IPC_MESSAGE_CAP_BYTES + 1).to_string()));
        assert!(context.contains(&IPC_MESSAGE_CAP_BYTES.to_string()));
    }

    /// The cap is a wire-length clause, so the gate counts UTF-8 bytes, not
    /// characters. A pure-ASCII fixture cannot tell the two apart, which is
    /// exactly why this one uses a CJK character: one code point, three bytes,
    /// no normalisation ambiguity. If the gate ever switched to
    /// `chars().count()`, this payload would sit under the cap in characters
    /// while its wire length exceeds it, and the assertion would fail instead
    /// of a message going over the limit.
    ///
    /// The over-shoot is derived from the fixture rather than written as a
    /// constant: `IPC_MESSAGE_CAP_BYTES` is 1 MiB, which is *not* a multiple of
    /// three, so 「cap + 3」 would be wrong by the remainder and the assertion
    /// would only hold by coincidence of the cap's value. Both sides of the
    /// comparison are what the clause cares about, so both are asserted.
    #[test]
    fn the_gate_counts_wire_bytes_not_characters() {
        let repeats = IPC_MESSAGE_CAP_BYTES / 3 + 1;
        let text = "文".repeat(repeats);
        assert_eq!(text.chars().count(), repeats);
        assert_eq!(text.len(), 3 * repeats);
        assert!(
            text.len() > IPC_MESSAGE_CAP_BYTES,
            "the fixture must actually straddle the cap in bytes: {} vs {}",
            text.len(),
            IPC_MESSAGE_CAP_BYTES
        );
        assert!(
            repeats < IPC_MESSAGE_CAP_BYTES,
            "the fixture must stay under the cap when counted in characters, otherwise the \
             two units are indistinguishable here"
        );
        assert!(
            refuse_if_over_cap(text).is_err(),
            "an over-cap wire length must refuse even when the character count is under it"
        );
    }

    /// Exercises the real `arboard` call. Headless CI machines may have no
    /// clipboard at all, so this stays opt-in: `cargo test -p git-desktop-app
    /// --bin git-desktop-app clipboard -- --ignored`.
    #[test]
    #[ignore = "needs a real OS clipboard; headless CI has none"]
    fn real_clipboard_answers_probe_shape() {
        // Whatever the user's clipboard holds, the state machine must not
        // panic and must not report Busy/Fault for the mundane cases.
        let outcome = attempt_with_retry(read_attempt, std::thread::sleep);
        assert!(matches!(outcome, Ok(_) | Err(Failure::NoText)));
    }
}
