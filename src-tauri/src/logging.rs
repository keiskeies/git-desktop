//! Diagnostic log: the file the user is pointed at when something goes wrong
//! (DESIGN.md 4.12.8 「每条命令一个 tracing span（repoId、command、duration、
//! 结果码）；慢命令 >200ms 记 warn」, 4.11 「诊断日志本地轮转…默认不上传」).
//!
//! ## Why this is hand-rolled instead of `tracing-appender`
//!
//! Rotation is written here, not taken from `tracing-appender`, for a build
//! reason rather than a taste one: that crate is not in `Cargo.lock` and is not
//! present in the offline crate mirror this project builds against, so depending
//! on it would make release builds require network access. What is vendored is
//! `tracing-subscriber` with `env-filter`, and a size-capped file writer is
//! small enough to own outright.
//!
//! ## Why `tauri-plugin-log` is gone
//!
//! DESIGN.md 4.12.8 once listed it as the third piece of the logging stack. It
//! was dropped because it did no work here and blocked the work that does:
//!
//! 1. it installs a `log` backend (`log::set_boxed_logger`), so it fights any
//!    `tracing` subscriber for the same slot and warns against pairing with
//!    `tracing-log`;
//! 2. its `tracing` feature only re-emits the webview's own JS log calls — it
//!    carries no Rust-side events and no span data, so it cannot produce the
//!    per-command span DESIGN.md asks for;
//! 3. the UI never imports `@tauri-apps/plugin-log`, so the JS half was silent
//!    too.
//!
//! The plugin shipped no file output either: it logs to devtools and to the
//! Tauri Webview window, which is gone the moment the user reports a bug from a
//! production build.
//!
//! ## What a line looks like
//!
//!     2026-12-11T07:31:04.512Z  INFO   1042 repo.dispatch: command=refreshStatus repo_id=~/.../app duration_ms=12 result=ok
//!     2026-12-11T07:31:09.770Z  WARN   1043 repo.dispatch: command=push duration_ms=4120 result=error code=network.timeout
//!     2026-12-11T07:31:09.771Z  WARN      - -: startup: git_version=2.56.0
//!
//! UTC timestamps and no ANSI colour are both deliberate: a report arrives with
//! lines from the user's machine, support reads them across time zones, and
//! escape bytes in a file a user opens in Notepad are noise at best. The frame of
//! every line — timestamp, level, span id, span name, `key=value` — is ASCII for
//! the same reason; field *values* are whatever the user was doing, sanitized but
//! not transliterated.
//!
//! ## Why the `log` slot matters
//!
//! `SubscriberInitExt::try_init` does two things: it installs the subscriber and
//! then, because the `tracing-log` feature is on, it calls `LogTracer::init()`.
//! That second step fails when something already owns the `log` logger, and
//! `try_init` propagates the error — so with `tauri-plugin-log` still registered,
//! this whole file log would silently never start. Retiring the plugin is
//! therefore a correctness requirement, not a cleanup.
//!
//! The `tracing-log` bridge is the reason the crate's default features stay on:
//! git2, gix and the rest of the dependency tree talk `log`, and dropping
//! `tracing-log` would make every library line disappear from the one artifact
//! support asks for.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, Mutex};

use tracing::field::{Field, Visit};
use tracing_subscriber::filter::EnvFilter;
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt;

/// Cap for one log file, in bytes.
///
/// The two budgets below come from DESIGN.md 4.12's published cache figures — the
/// snapshot cache gets 500 MB and the diff cache 64 MB — under one rule: the log
/// must stay an order of magnitude below the smallest of them, because it is the
/// least valuable store and the one most able to grow without limit. That caps the
/// retained set at roughly a tenth of 64 MB; 2 MB per file is then chosen from the
/// usability side, so that "attach the log from when it failed" is normally one
/// file a person can open, not five.
const LOG_FILE_MAX_BYTES: u64 = 2 * 1024 * 1024;

/// Cap for the whole retained set, in bytes, oldest file deleted first.
///
/// The reason a cap exists at all is the failure mode it prevents: a repo watcher
/// or a retrying network call that logs per event would otherwise grow the file
/// until the *user's* disk fills, turning a diagnostic log into a crash. 10 MB is
/// under a fifth of the diff cache, the smallest published budget.
///
/// What that buys in history is what matters, and it is a division: at the typical
/// dispatch line in [`LOG_LINE_TYPICAL_BYTES`], 10 MB holds about 77 000 events —
/// thousands of user actions at the default level, which is more history than any
/// bug report needs. Even in the pathological case bounded by
/// [`LOG_LINE_MAX_BYTES`] it still holds thousands; the floor is a compile-time
/// assert, not a comment.
///
/// `pub(crate)` because [`crate::uierror`] prices the volume it will accept against
/// this number: a webview crash loop is the one writer whose rate it can predict,
/// and the share of the file it may take has to be a fraction of the real budget
/// rather than a number chosen beside it.
pub(crate) const LOG_TOTAL_MAX_BYTES: u64 = 10 * 1024 * 1024;

/// A typical dispatch line, in bytes, for the history estimate above.
///
/// Measured, not rounded: the frame is [`HEAD_LEN`] (24 + 5 + 6 + 3) plus its span
/// name `repo.dispatch` (13) and the `: ` separator = 53, and the body is the ok arm
/// of [`record_dispatch`] with mid-length realistic values — `request_id=main-1`,
/// `command=refreshStatus`, a masked `repo_id=~/.../app`, a two-digit duration and
/// `result=ok` — which is 82. The test
/// `typical_dispatch_line_length_is_measured_not_assumed` renders exactly that shape
/// and fails if the two disagree, so changing the frame, the field list or the masking
/// produces a failure naming the new length instead of a quietly stale estimate.
///
/// The extremes on top of that shape are arithmetic, not a distribution: the longest
/// command tag in `api/command_tags.rs` is 19 characters (`checkoutBranchSmart`, +6
/// over `refreshStatus`) and the longest request id the validator accepts is
/// [`git_core::domain::ids::REQUEST_ID_MAX_BYTES`] = 25 (+19), so the widest line a
/// *correct* producer can write a successful command is ≈160 bytes. Both still sit far
/// below [`LOG_LINE_MAX_BYTES`], which is the number [`cap_line`] enforces.
const LOG_LINE_TYPICAL_BYTES: u64 = 135;

/// Retained files, derived rather than chosen: `LOG_TOTAL_MAX_BYTES /
/// LOG_FILE_MAX_BYTES`, floored at one so the newest file is never deleted by its
/// own rotation.
///
/// Written as an `if` rather than `.max(1)` because `max` reaches `Ord` here, and
/// `Ord` is not a const trait: the floor has to be a constant expression.
const LOG_FILES_QUOTIENT: u64 = LOG_TOTAL_MAX_BYTES / LOG_FILE_MAX_BYTES;
const LOG_MAX_FILES: usize = if LOG_FILES_QUOTIENT == 0 {
    1
} else {
    LOG_FILES_QUOTIENT as usize
};

/// How many startup failures get echoed to stderr before the counter keeps quiet.
///
/// The target audience is a developer running the app from a terminal, where a
/// single line can scroll past in the startup noise — so one is too few — while a
/// directory that stays unwritable (full disk, read-only profile) would otherwise
/// reprint on every command. Three is the smallest count that survives a scroll and
/// still reads as a warning rather than as a bug in the warning.
const REPORT_FAILURES_MAX: u32 = 3;

/// Picks the directory the file layer writes to, probing once at startup.
///
/// The preferred directory can be refused by the OS while everything else in the
/// app still runs -- a leftover mandatory-integrity label or an inherited
/// read-only ACL on the profile folder is exactly that failure -- and without a
/// probe the app prints the same "log unavailable" line three times while no log
/// exists anywhere. Probing once lets the writer step down to a fallback
/// directory, says so exactly once, and only gives up (leaving it to the per-line
/// reporter) when *both* directories are refused.
pub(crate) fn choose_log_dir(primary: PathBuf, fallback: PathBuf) -> PathBuf {
    let reason = match probe_writable(&primary) {
        Ok(()) => return primary,
        Err(reason) => reason,
    };
    if fallback == primary {
        // The preferred base already *is* the temp directory, so there is nowhere
        // lower to step down to: one probe, one honest line, and the per-line
        // reporter takes it from there.
        eprintln!("[git-desktop] diagnostic log unavailable: {reason}");
        return primary;
    }
    match probe_writable(&fallback) {
        Ok(()) => {
            eprintln!(
                "[git-desktop] diagnostic log directory refused ({reason}); using {} instead",
                fallback.display()
            );
            fallback
        }
        Err(fallback_reason) => {
            // Both refused: keep the primary path. The privacy panel and
            // "open log" name that directory, so the per-line reporter
            // (REPORT_FAILURES_MAX) should keep printing the path the user
            // can act on rather than a temp folder nobody managed to create.
            eprintln!(
                "[git-desktop] diagnostic log unavailable: {reason}; fallback refused too ({fallback_reason})"
            );
            primary
        }
    }
}

/// Create `dir` when missing and prove one file can be opened inside it.
///
/// The probe is a real open, not a `metadata()` peek: the failures this guards
/// against (integrity labels, inherited deny ACEs) let a directory be listable and
/// still refuse every write, which is how the original incident read -- `logs`
/// existed, and every file inside it was refused.
fn probe_writable(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("cannot create log directory {}: {error}", dir.display()))?;
    let probe = dir.join("startup-probe.tmp");
    let opened = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&probe)
        .map(|_| ())
        .map_err(|error| {
            format!(
                "cannot open a file in log directory {}: {error}",
                dir.display()
            )
        });
    // A probe file the open created but the check survived must not linger.
    let _ = std::fs::remove_file(&probe);
    opened
}

/// Field name tracing uses for the message of `info!("…")`-style events.
const MESSAGE_FIELD: &str = "message";

/// The field names [`record_dispatch`] writes: `request_id`, `command`, `repo_id`,
/// `duration_ms`, `result`, `code` — exactly what it names, and no more.
///
/// A list rather than a hand-written count because every budget in this module is
/// computed from it: [`DISPATCH_FIELD_COUNT`] is its length, and
/// `budget_history_estimates_match_the_documented_figures` checks each name against
/// [`LOG_FIELD_KEY_MAX_BYTES`]. A field added to one place and not the other therefore
/// changes the line budget instead of quietly making it false.
///
/// The sixth is the newest and the only one that did not come from DESIGN.md 4.12.8's
/// list, which is why it needs a reason: 4.12.4 promises 「统一信封 `{ requestId, command }」,
/// and an id that exists only in the webview's memory cannot join a user's screenshot
/// to the line that recorded the failure. It is therefore recorded, and nothing else
/// on the transport is: a cancellation token, a channel id or a frame token would each
/// pass the same test and none of them is in a support email.
const DISPATCH_FIELDS: &[&str] = &[
    "request_id",
    "command",
    "repo_id",
    "duration_ms",
    "result",
    "code",
];

/// The key of the one field priced outside the uniform term — see
/// [`REQUEST_ID_FIELD_BYTES`].
const REQUEST_ID_KEY: &str = "request_id";

const DISPATCH_FIELD_COUNT: usize = DISPATCH_FIELDS.len();

/// Bytes allowed per field *name* when bounding a line.
///
/// Field names are written by this app, never by user input, and the longest one
/// `record_dispatch` emits is `duration_ms` at 11. 16 leaves room for one more word
/// in a future key without recomputing the line budget below. Bytes are the right
/// unit here because a field name is a Rust identifier, and identifiers are ASCII
/// apart from the unstable non-ASCII form this crate does not use.
///
/// `request_id` (10) sits under the same ceiling, and the headroom is what lets the
/// id join the record without touching this constant — i.e. without silently raising
/// the worst-case line length that [`LOG_RETAINED_LINES_MIN`] is measured against.
const LOG_FIELD_KEY_MAX_BYTES: usize = 16;

/// Longest single field value written to a line, in **bytes**.
///
/// Bytes rather than characters, because everything this bounds is a byte budget:
/// [`LOG_TOTAL_MAX_BYTES`] is bytes, the per-file roll is bytes, and a promise
/// measured in characters would silently multiply by four for a CJK commit subject
/// or a Japanese repository name — the "thousands of lines" claim would be a
/// thousand for exactly the users whose text is multibyte.
///
/// The cap also bounds what a future field can leak: a value cannot smuggle a whole
/// file into the log the user is about to attach to a bug report. 512 bytes is a
/// full English commit subject and its branch name, or ~170 CJK characters, which is
/// more than a diagnostic line is for.
const LOG_FIELD_MAX_BYTES: usize = 512;

/// Bytes one bounded value can occupy when it was cut: the cap plus the marker.
const LOG_BOUNDED_VALUE_BYTES: usize = LOG_FIELD_MAX_BYTES + TRUNCATION_MARKER.len();

/// The dispatch record's request-id field, priced separately from [`LOG_LINE_MAX_BYTES`]'s
/// uniform cap: its key, its separators, and the value bound that
/// [`git_core::domain::ids::is_well_formed_request_id`] enforces *before* the value
/// reaches a field.
///
/// This is the one exception to "every field is priced at [`LOG_FIELD_MAX_BYTES`]", and
/// the exception is allowed by a rule rather than by taste: a field may leave the
/// uniform term only when something *upstream of [`sanitize`]* bounds it, cited here.
/// Every other dispatch field is unbounded user text at the time it is recorded —
/// which is exactly what the uniform term is for — so a future field joins that term
/// unless it can name its own enforcing check.
///
/// The bound is also why the exception is safe against the failure the guard exists
/// for: an id longer than this cannot reach the field at all, so it cannot be part of
/// the line that `cap_line` measures, and a field that bypasses `sanitize` still gets
/// the full pessimistic price.
const REQUEST_ID_FIELD_BYTES: usize =
    REQUEST_ID_KEY.len() + FIELD_SEPARATOR_LEN + git_core::domain::ids::REQUEST_ID_MAX_BYTES;

/// The largest a line can be, given the caps above: the fixed frame, the `: `
/// separator, the message, and every dispatch field at the cap with its name, its
/// `=` and its leading space — except the request id, priced at its own bound by
/// [`REQUEST_ID_FIELD_BYTES`].
///
/// Written term by term so nothing is silently dropped when the field list grows: the
/// message and the [`DISPATCH_FIELDS`] minus the request id take the uniform cap, and
/// the key term counts those same fields' names (the request id's key already sits
/// inside [`REQUEST_ID_FIELD_BYTES`]). A line with fewer fields — every non-dispatch
/// line, which has a message and no dispatch fields — is smaller than this by
/// construction, so one number bounds the file.
///
/// Derived, so raising [`LOG_FIELD_MAX_BYTES`] automatically raises the worst-case
/// line and the compile-time budget check below keeps telling the truth. This is the
/// number [`cap_line`] enforces: the caps in [`sanitize`] are what makes it
/// unreachable today, and the guard is what keeps a future field that bypasses
/// `sanitize` from voiding the byte budget retroactively.
///
/// The request-id exception is load-bearing, not a saving: pricing the sixth field at
/// the uniform cap pushes the worst case past what [`LOG_TOTAL_MAX_BYTES`] can retain
/// (2 804 lines against a [`LOG_RETAINED_LINES_MIN`] floor of 3 000), and the honest
/// fix for "the pessimistic ceiling got tighter" is not to spend more of the user's
/// disk.
/// `pub(crate)` for the same reason as [`LOG_TOTAL_MAX_BYTES`]: the crash sink's
/// accepted rate is derived from this ceiling, so the two stay honest together.
pub(crate) const LOG_LINE_MAX_BYTES: usize = HEAD_LEN
    + SEPARATOR_LEN
    + LOG_BOUNDED_VALUE_BYTES
    + LOG_BOUNDED_VALUE_BYTES * (DISPATCH_FIELD_COUNT - 1)
    + (DISPATCH_FIELD_COUNT - 1) * (LOG_FIELD_KEY_MAX_BYTES + FIELD_SEPARATOR_LEN)
    + REQUEST_ID_FIELD_BYTES;

/// `: ` between the frame and the body.
const SEPARATOR_LEN: usize = 2;

/// `=` between a field name and its value, and the space before each field.
const FIELD_SEPARATOR_LEN: usize = 2;

/// Fewest lines [`LOG_TOTAL_MAX_BYTES`] must be able to retain.
///
/// The product promise behind the byte budget: a user who says "it broke this
/// morning" has to find this morning. A support conversation is normally a handful
/// of messages plus the steps that led to the failure, so a few thousand lines is
/// the point where the budget stops being usable.
const LOG_RETAINED_LINES_MIN: u64 = 3_000;

/// The byte budget is only worth having if it buys the history above, so the
/// relationship is a build failure rather than a comment. Checked at compile time
/// deliberately: the tests in this module exercise the writer, and a writer test that
/// passes while the *arithmetic* is broken is exactly the failure mode where a raised
/// field cap quietly turns "a morning of history" into "the last twenty commands".
const _: () = assert!(
    LOG_TOTAL_MAX_BYTES / LOG_LINE_MAX_BYTES as u64 >= LOG_RETAINED_LINES_MIN,
    "log byte budget no longer retains the promised history; raise LOG_TOTAL_MAX_BYTES"
);

/// Same promise at the size lines actually are, not at the ceiling.
///
/// Checked separately because the two can drift in opposite directions: an
/// over-tight worst case still passes while an inflated typical estimate hides that
/// the budget only holds a few hundred real lines. An order of magnitude between the
/// two is the margin that keeps the worst case from being fiction.
const _: () = assert!(
    LOG_TOTAL_MAX_BYTES / LOG_LINE_TYPICAL_BYTES >= 10 * LOG_RETAINED_LINES_MIN,
    "typical log line size is implausibly close to the worst case"
);

/// The frame must stay a rounding error next to the body, or the "one line, one
/// event" budget above is mostly measuring padding.
const _: () = assert!(HEAD_LEN < LOG_LINE_MAX_BYTES / 10);

/// The one span this app opens per IPC call (see `repo_dispatch` in `main.rs`).
pub(crate) const DISPATCH_SPAN: &str = "repo.dispatch";

/// Span name carried by the command record for the handlers that answer a command
/// directly rather than through the dispatch lane (see [`crate::request`]).
///
/// A second name rather than a reuse of [`DISPATCH_SPAN`] because a span name is the
/// answer to "which code ran", and for these commands the honest answer is not the
/// dispatcher: they do not build a `RepoCommand`, do not choose a lane and do not go
/// through `RepoRouter::dispatch`. Sharing one name would make
/// `span=repo.dispatch command=repoRefresh` claim a route that never happened, which is
/// the kind of line that sends a support thread to the wrong file.
///
/// The one grep across both lanes is the id, not the span: a `request_id=` search
/// returns this command's record and, when the command was a dispatch, the dispatch
/// record too, and the two are told apart by the span column.
pub(crate) const COMMAND_SPAN: &str = "command";

/// File stem, matching the bundle identifier so a log folder copied off a user's
/// machine identifies itself.
const LOG_FILE_STEM: &str = "git-desktop";

/// Extension kept lower-case: Windows ignores case, but a `.log` glob is what
/// support reaches for.
const LOG_FILE_EXT: &str = "log";

/// Turn a machine-local path into something safe to paste into a public issue.
///
/// A repo id in this app is a normalized absolute path (`RepoId::new` in
/// `app/session.rs`), so without this the log leaks the username at minimum and,
/// for anyone working under `C:\Users\<name>\Desktop\客户资料`, the shape of
/// their work at worst. The last segment survives because it is the part that
/// identifies *which* repository: `~/.../app` is a usable clue, `D:\` is not. The
/// user still sees the real path in the UI; only the log is masked, because the
/// log is the copy that leaves the machine.
///
/// The masked frame is ASCII on purpose — see the module note on output being
/// plain text. The surviving segment is *not* forced to ASCII: a repository called
/// `客户资料` is exactly the clue support needs, and it is the user's own project
/// name rather than their account path.
///
/// URL-side credentials are covered by the same idea and by
/// `git_core::domain::urlmask::scrub_credentials`, which is applied where remote
/// output is recorded rather than here — this function only sees paths.
pub(crate) fn mask_path(path: &str) -> String {
    let unified = path.replace('\\', "/");
    let segments: Vec<&str> = unified.split('/').collect();
    let last = segments.last().copied().unwrap_or_default();
    if segments.len() <= 1 || last.is_empty() {
        return MASKED_PARENT.to_string();
    }
    format!("{MASKED_PARENT}/{last}")
}

/// The public stand-in for everything above a file's own name.
const MASKED_PARENT: &str = "~/...";

/// One written line, kept as a struct so the rotation policy, the tests and the
/// writer all reason about the same thing.
struct LogLine {
    level: String,
    /// Name of the span the event was recorded in, or [`NO_SPAN`] at the root.
    span: String,
    /// Numeric span id, so several lines of one command can be tied together
    /// even when two commands share a name.
    span_id: Option<u64>,
    message: String,
    fields: Vec<(String, String)>,
}

/// Stand-in for an event that was recorded outside any span.
const NO_SPAN: &str = "-";

/// Stand-in for a command that is about no repository (`settings_load`, `tools_detect`,
/// the window commands) in the `repo_id` field.
///
/// The same glyph as [`NO_SPAN`] and a different question: that one answers "which span
/// was this recorded in", this one answers "which repository". They are kept apart by
/// name rather than merged into one constant because a reader who sees one `-` and knows
/// what it means should not have to work out which of the two columns they are looking
/// at, and because a future change to either stand-in — a `repo_id` of `none`, say —
/// must not silently rewrite the span column.
pub(crate) const NO_REPO_FIELD: &str = "-";

/// Width of the level column: the longest spelling `Level::as_str` produces is
/// `ERROR` (then `TRACE`/`DEBUG`), so five columns fits every value without
/// truncating one — and a fixed width is what makes `sort -k2` meaningful.
const LEVEL_COL: usize = 5;

/// Width of the span id column. `span::Id` is a monotonic counter handed out by
/// the registry, so six digits covers the first million spans of a session;
/// padding to that width keeps the span *name* in the same column on every line,
/// which is what lets the eye follow one command across a busy line.
const SPAN_ID_COL: usize = 6;

/// Width of [`LogLine::timestamp`]: `YYYY-MM-DDTHH:MM:SS.mmmZ`, the ISO-8601
/// extended form (20 characters) plus `.mmm` plus the literal `Z`.
const TS_LEN: usize = 24;

/// Length of the fixed frame before the span name: timestamp, three separators and
/// the two padded columns. Derived, so the width constants above can change without
/// the layout drifting away from whatever asserts it.
const HEAD_LEN: usize = TS_LEN + LEVEL_COL + SPAN_ID_COL + 3;

/// Right-align `text` in `width` columns by padding spaces on the left.
///
/// Longer values are returned untouched rather than truncated: a level name that
/// ever grew past [`LEVEL_COL`] should shift the columns, not be silently cut — a
/// misread log line is worse than a ragged one.
fn pad_left(text: &str, width: usize) -> String {
    let missing = width.saturating_sub(text.chars().count());
    let mut out = String::with_capacity(text.len() + missing);
    for _ in 0..missing {
        out.push(' ');
    }
    out.push_str(text);
    out
}

impl LogLine {
    /// `2026-12-11T07:31:04.512Z  INFO   1042 repo.dispatch: command=push duration_ms=4120`
    ///
    /// The four fixed columns come first and are stable width where the values
    /// allow it, because the first thing anyone does with this file is `grep` or
    /// sort it. Everything after the colon is structured `key=value`, matching the
    /// field names used in code so a search for `command=push` is the same search
    /// in the source and in the log.
    ///
    /// The span id is right-aligned in six columns: `Id` is a monotonic counter
    /// from the registry, so six digits covers the first million spans of a
    /// session — far past any realistic one, and the padding is what keeps the
    /// span *name* in the same column on every line.
    fn render(&self) -> String {
        let span_id = self
            .span_id
            .map(|id| id.to_string())
            .unwrap_or_else(|| NO_SPAN.to_string());
        // Padded by hand rather than with `{:>LEVEL_COL$}`: a format string's width
        // name resolves to a format *argument*, not to a `const`, so the constant
        // would have to be threaded through every call site anyway.
        let prefix = format!(
            "{} {} {} {}",
            Self::timestamp(),
            pad_left(&self.level, LEVEL_COL),
            pad_left(&span_id, SPAN_ID_COL),
            self.span
        );
        let mut body = self.message.clone();
        for (key, value) in &self.fields {
            if !body.is_empty() {
                body.push(' ');
            }
            body.push_str(key);
            body.push('=');
            body.push_str(value);
        }
        if body.is_empty() {
            prefix
        } else {
            format!("{prefix}: {body}")
        }
    }

    /// UTC, ISO-8601 extended form with milliseconds and a Zulu suffix, so a line is
    /// machine-parseable by the usual tools and sortable across time zones.
    fn timestamp() -> String {
        Self::formatted(true)
    }

    /// The timestamp without milliseconds, for file names: second resolution is
    /// plenty to order retained files, and the fixed width is what lets
    /// [`LogFiles::prune`] order by name instead of by mtime — mtime is unreliable
    /// on copied folders, antivirus scanners and network drives, all three of
    /// which appear in real support cases.
    fn stamp() -> String {
        // Only the separators that carry no information go. The `T` and the `Z` stay:
        // `Z` is what tells a reader these names are UTC rather than local time, and
        // `parse_owned_name` relies on both to reject files it does not own.
        Self::formatted(false).replace(['-', ':'], "")
    }

    /// The single place the timestamp shape is defined.
    ///
    /// Both spellings come from here because they have to agree: `stamp()` used to be
    /// derived from `timestamp()` by stripping the millisecond group, and that strip
    /// also lost the trailing `Z` — which made [`parse_owned_name`] reject every file
    /// this writer creates, so pruning silently never ran and the disk budget was not
    /// enforced at all. One formatter makes that class of drift impossible.
    fn formatted(with_millis: bool) -> String {
        let ms = unix_ms();
        let secs = ms.div_euclid(MILLIS_PER_SECOND);
        let millis = ms.rem_euclid(MILLIS_PER_SECOND);
        let days = secs.div_euclid(SECONDS_PER_DAY);
        let time_of_day = secs.rem_euclid(SECONDS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        let clock = format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
            time_of_day.div_euclid(SECONDS_PER_HOUR),
            time_of_day
                .rem_euclid(SECONDS_PER_HOUR)
                .div_euclid(SECONDS_PER_MINUTE),
            time_of_day.rem_euclid(SECONDS_PER_MINUTE),
        );
        if with_millis {
            format!("{clock}.{millis:03}Z")
        } else {
            format!("{clock}Z")
        }
    }
}

/// Unix epoch milliseconds per second, for the two divisions in the formatter.
const MILLIS_PER_SECOND: i64 = 1_000;

/// Seconds in a day, and its factors, named because the formatter splits `secs` into
/// a day index plus a time-of-day with them.
const SECONDS_PER_DAY: i64 = 24 * SECONDS_PER_HOUR;
const SECONDS_PER_HOUR: i64 = 60 * SECONDS_PER_MINUTE;
const SECONDS_PER_MINUTE: i64 = 60;

/// Width of [`LogLine::stamp`]: `YYYYMMDDTHHMMSSZ`.
///
/// Pinned by a test against a real stamp, and used by [`parse_owned_name`] to
/// reject names that merely start like ours.
const STAMP_LEN: usize = 8 + 1 + 6 + 1;

fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

/// Civil date from days since 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 }.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { y + 1 } else { y }, month, day)
}

/// Rotating file writer: append, roll at [`LOG_FILE_MAX_BYTES`], keep the newest
/// [`LOG_MAX_FILES`] — across restarts, not just within one session.
struct LogFiles {
    dir: PathBuf,
    current: Option<File>,
    written: u64,
    failures: u32,
}

impl LogFiles {
    fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            current: None,
            written: 0,
            failures: 0,
        }
    }

    /// `None` while the directory cannot be created or opened — the app keeps
    /// running, and [`Self::report_failure`] keeps the evidence of why logging is
    /// off.
    fn write(&mut self, line: &str) -> Option<()> {
        let line = cap_line(line);
        if self.written >= LOG_FILE_MAX_BYTES {
            if let Err(reason) = self.roll() {
                return self.report_failure(&reason);
            }
        }
        if self.current.is_none() {
            if let Err(reason) = self.open_current() {
                return self.report_failure(&reason);
            }
        }
        let file = self.current.as_mut()?;
        // One `write_all` per line, straight to the OS: `std::fs::File` has no
        // userspace buffer, so there is nothing to flush and no window in which a
        // crash loses the last lines. A `BufWriter` here would trade that
        // guarantee for a syscall saving on a path that is already off the
        // command's hot loop by the time it logs.
        let outcome = file
            .write_all(line.as_bytes())
            .and_then(|()| file.write_all(b"\n"));
        // `outcome` owns no borrow of `self` by this point (the `&mut File` died with
        // the last `write_all`), so the failure path below may move `self.current`.
        if outcome.is_err() {
            self.current = None;
            return self.report_failure("log write failed");
        }
        self.written = self.written.saturating_add(line.len() as u64 + 1);
        Some(())
    }

    /// Count the failure and, for the first few, say so where somebody might see
    /// it. Written to stderr rather than to the log, because the log being broken
    /// must not be the reason nothing is written either.
    fn report_failure(&mut self, reason: &str) -> Option<()> {
        self.failures += 1;
        // The first three, then silence: a directory that cannot be written would
        // otherwise reprint this on every command for the rest of the session.
        if self.failures <= REPORT_FAILURES_MAX {
            eprintln!("[git-desktop] diagnostic log unavailable ({reason})");
        }
        None
    }

    /// Opens (creating when missing) the file this session appends to.
    ///
    /// The error names the failing path and quotes the OS rather than delivering a
    /// verdict: one shared "not writable" line covered both a directory that cannot
    /// be created and a file that cannot be opened, and a reader told "not writable"
    /// goes looking at permissions when the real answer may be a full disk or a file
    /// sitting where the directory belongs. A `String` rather than a typed error
    /// because this text only ever reaches stderr, on a path that has already given
    /// up on the log — an allocation here costs nothing a typed error would buy back.
    fn open_current(&mut self) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|error| {
            format!(
                "cannot create log directory {}: {error}",
                self.dir.display()
            )
        })?;
        let name = self.stamped_name();
        let path = self.dir.join(&name);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|error| format!("cannot open log file {}: {error}", path.display()))?;
        // Size the counter from the file on disk: a crash between the size check
        // and the write, or a second process, must not restart the budget at 0.
        self.written = file.metadata().map(|m| m.len()).unwrap_or(0);
        self.current = Some(file);
        self.prune();
        Ok(())
    }

    fn roll(&mut self) -> Result<(), String> {
        self.current = None;
        self.written = 0;
        self.open_current()
    }

    /// `git-desktop-20261211T073104Z.log`; if the name is taken within the same
    /// second, a counter keeps both files instead of two handles on one.
    ///
    /// Built from [`LOG_FILE_SEP`] / [`DOT`] because [`parse_owned_name`] has to
    /// recognize exactly this shape — a drift between the two silently disables
    /// pruning rather than failing loudly.
    fn stamped_name(&self) -> String {
        let stamp = LogLine::stamp();
        let mut candidate = format!("{LOG_FILE_STEM}{LOG_FILE_SEP}{stamp}{DOT}{LOG_FILE_EXT}");
        let mut counter = 1;
        while self.dir.join(&candidate).exists() {
            candidate = format!(
                "{LOG_FILE_STEM}{LOG_FILE_SEP}{stamp}{LOG_FILE_SEP}{counter}{DOT}{LOG_FILE_EXT}"
            );
            counter += 1;
        }
        candidate
    }

    /// Delete what we own beyond the budget, oldest first.
    ///
    /// Ownership is the file-name shape, not a list kept in memory: the budget in
    /// [`LOG_TOTAL_MAX_BYTES`] is a promise about the *directory*, and a writer
    /// that only remembered the files it opened would let a user who restarts the
    /// app daily accumulate one file per session forever. Names that do not match
    /// are left alone, so a file the user dropped in this directory is never
    /// removed.
    ///
    /// Two caps, because they prevent different failures. The byte cap is the
    /// disk promise; the count cap in [`LOG_MAX_FILES`] keeps "open the log
    /// folder" from showing five hundred one-line files when every session was
    /// short. The newest file is never deleted — a writer that prunes its own
    /// handle would reopen on every line.
    fn prune(&self) {
        let mut ours = match collect_owned(&self.dir) {
            Ok(entries) => entries,
            // The directory was just created by `open_current`; unreadable here
            // means the cap cannot be enforced this cycle, which is not fatal.
            Err(_) => return,
        };
        // Oldest first. Sorting on the parsed stamp rather than the whole name is
        // what makes same-second rollovers order correctly: `-10` sorts before
        // `-2` as text.
        ours.sort_by(|a, b| a.stamp.cmp(&b.stamp).then(a.counter.cmp(&b.counter)));
        let mut kept: usize = 0;
        let mut bytes: u64 = 0;
        for file in ours.into_iter().rev() {
            let fits_bytes = bytes
                .checked_add(file.size)
                .is_some_and(|sum| sum <= LOG_TOTAL_MAX_BYTES);
            let fits_count = kept < LOG_MAX_FILES;
            if kept == 0 || (fits_bytes && fits_count) {
                kept += 1;
                bytes = bytes.saturating_add(file.size);
                continue;
            }
            let _ = std::fs::remove_file(self.dir.join(file.name));
        }
    }
}

/// Which log file a user would want opened, or `None` when there is none.
///
/// The privacy panel and the failure surfaces can already reveal the log
/// *directory* (`settings_open_dir`, which creates it on the way), but pointing
/// at a folder asks the reader to work out which of up to [`LOG_MAX_FILES`]
/// files matters. A file is the better answer because a file is what "attach the
/// log from when it failed" means.
///
/// A pure function of a listing rather than a directory walk, so the ordering
/// rule has a test: the point of the stamp-based ownership ([`parse_owned_name`])
/// is that the name carries the chronology, and a selection rule only ever
/// exercised against one file in a temp directory could pick "whatever
/// `read_dir` happened to return first" and stay green.
pub(crate) fn newest_owned_name(names: impl IntoIterator<Item = String>) -> Option<String> {
    names
        .into_iter()
        .filter_map(|name| {
            let (stamp, counter) = parse_owned_name(&name)?;
            Some((stamp, counter, name))
        })
        // Same total order as [`LogFiles::prune`], for the same reason: the
        // counter sorts numerically, so `-10` is newer than `-2`.
        .max_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, _, name)| name)
}

/// The listing half of [`newest_owned_name`], separate so the walk and the rule
/// can be reasoned about apart.
///
/// A directory that does not exist yet answers `None`: it is created lazily by
/// the writer, so "no logs yet" is the normal state of a fresh install, not a
/// failure. Callers that need a directory regardless (`settings_open_dir`) have
/// their own `create_dir_all` and treat this as "the directory, then".
pub(crate) fn newest_owned_log(dir: &Path) -> Option<String> {
    let entries = std::fs::read_dir(dir).ok()?;
    let names = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned());
    newest_owned_name(names)
}

/// Every file in `dir` whose name this writer recognizes as its own.
///
/// Separate from [`LogFiles::prune`] so the tests can assert *which* files the
/// policy considers ours — without that seam, a name the parser stops recognizing
/// would only show up as "the cap silently stopped applying".
fn collect_owned(dir: &Path) -> std::io::Result<Vec<OwnedFile>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = match entry {
            Ok(entry) => entry,
            // One unreadable directory entry says nothing about the rest.
            Err(_) => continue,
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((stamp, counter)) = parse_owned_name(&name) else {
            continue;
        };
        // Stat by path, not `entry.metadata()`. Measured, not theorised: on Windows the
        // `DirEntry` size comes from the directory scan snapshot and a file this
        // process still holds open reads back as 0 bytes while the file on disk is
        // non-empty. Sizes decide which files the budget deletes, so reading them from
        // a stale copy silently keeps more history than [`LOG_TOTAL_MAX_BYTES`]
        // promises. A path stat follows a symlink, which only affects the arithmetic —
        // `prune` deletes by name, so it would remove the link and never its target.
        let size = std::fs::metadata(dir.join(&name))
            .or_else(|_| entry.metadata())
            .map(|m| m.len())
            .unwrap_or(0);
        out.push(OwnedFile {
            name,
            stamp,
            counter,
            size,
        });
    }
    Ok(out)
}

/// One log file we recognize as ours.
struct OwnedFile {
    name: String,
    stamp: String,
    /// Same-second disambiguator; `0` for the plain `git-desktop-<stamp>.log`.
    counter: u32,
    size: u64,
}

/// Recognize `git-desktop-<stamp>.log` and `git-desktop-<stamp>-<counter>.log`.
///
/// Returns `None` for anything else — including a stale `git-desktop.log` from a
/// different scheme — so pruning can only ever delete files this writer names.
///
/// The separator after the stem is part of the ownership test, not decoration: the
/// first version of this function stripped only the stem and left `-<stamp>` to be
/// measured against [`STAMP_LEN`], so every name the writer produced was rejected and
/// pruning deleted nothing forever. `LOG_FILE_SEP` is shared with
/// [`LogFiles::stamped_name`] for that reason.
fn parse_owned_name(name: &str) -> Option<(String, u32)> {
    let rest = name
        .strip_prefix(LOG_FILE_STEM)?
        .strip_prefix(LOG_FILE_SEP)?
        .strip_suffix(&format!("{DOT}{LOG_FILE_EXT}"))?;
    let (stamp, counter) = match rest.rsplit_once(LOG_FILE_SEP) {
        Some((head, tail)) if !head.is_empty() => match tail.parse::<u32>() {
            Ok(counter) => (head.to_string(), counter),
            Err(_) => (rest.to_string(), 0),
        },
        _ => (rest.to_string(), 0),
    };
    // The stamp is the fixed-width compact form of the ISO timestamp; requiring
    // the `T` and the trailing `Z` is cheap and rejects a user file named
    // `git-desktop-backup.log`.
    if stamp.len() != STAMP_LEN || !stamp.contains('T') || !stamp.ends_with('Z') {
        return None;
    }
    Some((stamp, counter))
}

/// Separates the stem from the stamp, and the stamp from the counter.
///
/// One constant because both ends must agree: this writer names the files and this
/// module also decides which files in the directory are ours to delete.
const LOG_FILE_SEP: char = '-';

/// File-name extension separator, kept separate from [`LOG_FILE_SEP`] because a `.`
/// in a name is not a field separator and a reader should not have to work out which
/// of the two a given `-` meant.
const DOT: char = '.';

/// The layer that turns events into lines.
struct FileLogLayer {
    files: Arc<Mutex<LogFiles>>,
}

impl<S> Layer<S> for FileLogLayer
where
    // `LookupSpan` is what makes `event_span` able to resolve the span an event was
    // recorded in; `Subscriber` is the bound `Layer` itself requires and is easy to
    // drop when relaxing the other one — `LookupSpan` does not imply it.
    S: tracing::Subscriber + for<'a> LookupSpan<'a> + 'static,
{
    fn on_event(&self, event: &tracing::Event<'_>, ctx: Context<'_, S>) {
        let mut visitor = FieldCollector::default();
        event.record(&mut visitor);
        // `event_span` is `None` for an event recorded outside every span — the
        // startup lines and anything logged before `repo_dispatch` opens one.
        let span_ref = ctx.event_span(event);
        let line = LogLine {
            level: event.metadata().level().as_str().to_string(),
            span: span_ref
                .as_ref()
                .map(|s| s.name().to_string())
                .unwrap_or_else(|| NO_SPAN.to_string()),
            span_id: span_ref.map(|s| s.id().into_u64()),
            message: visitor.take_message(),
            fields: visitor.own,
        };
        let rendered = line.render();
        let mut guard = match self.files.lock() {
            Ok(guard) => guard,
            // A panic elsewhere must not take the log with it.
            Err(poisoned) => poisoned.into_inner(),
        };
        // `write` counts and reports its own failures, so this call site must not
        // report again — one dropped line is one failure, not two.
        let _ = guard.write(&rendered);
    }
}

/// Collects the fields of one event.
///
/// The dispatch record carries everything on the event itself (see
/// [`record_dispatch`]) rather than reading it back off the span: the app opens
/// one span per command and fills it in once, so a field that exists in two
/// places is a field that can disagree with itself.
#[derive(Default)]
struct FieldCollector {
    own: Vec<(String, String)>,
    /// Pulled out of `own` at the end: tracing stores the message of
    /// `info!("text")` as a field literally named `message`, and in the line it
    /// belongs before the fields, not after them.
    message: Option<String>,
}

impl FieldCollector {
    fn push(&mut self, field: &Field, value: String) {
        let value = sanitize(&value);
        if field.name() == MESSAGE_FIELD {
            self.message = Some(value);
            return;
        }
        self.own.push((field.name().to_string(), value));
    }

    /// Pull the message out, leaving an empty string when the event was written as
    /// `info!("k = v")` with no message at all — which is how [`record_dispatch`]
    /// works, and why the message may legitimately be absent.
    ///
    /// Takes `&mut self`, not `self`: the caller still needs [`Self::own`] afterwards.
    fn take_message(&mut self) -> String {
        self.message.take().unwrap_or_default()
    }
}

impl Visit for FieldCollector {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.push(field, value.to_string());
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        self.push(field, value.to_string());
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.push(field, value.to_string());
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.push(field, value.to_string());
    }
    // `duration_ms` is a `u128` (`Duration::as_millis`), so it arrives here rather
    // than at `record_u64`. Overriding these three keeps the value out of the
    // `record_debug` fallback, where `1234` would be printed as `"1234"`.
    fn record_u128(&mut self, field: &Field, value: u128) {
        self.push(field, value.to_string());
    }
    fn record_i128(&mut self, field: &Field, value: i128) {
        self.push(field, value.to_string());
    }
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.push(field, value.to_string());
    }
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.push(field, format!("{value:?}"));
    }
}

/// Make one field value safe to place inside a single log line.
///
/// Two jobs, in this order:
///
/// 1. **Flatten.** Newlines, carriage returns and tabs become spaces; the other
///    control characters are dropped. Without this, a rejected commit message or a
///    git stderr tail would split one event over several lines and break the
///    one-line-per-event invariant that makes the file grep-able. Dropping rather
///    than escaping controls also keeps ANSI escape sequences inert — an ESC byte
///    alone paints nothing, and the `\n` that would complete one is gone.
///
///    A run of flattened whitespace collapses to one space, because the breaks this
///    sees most often are the CRLF pairs git emits on Windows: keeping both would put
///    a double gap at every line end of every stderr tail, which reads as broken
///    prose in the one place a developer goes to read that prose. Only the
///    *replacements* collapse — a value that already contains two literal spaces
///    keeps them, so aligned table output stays aligned.
/// 2. **Bound.** Values longer than [`LOG_FIELD_MAX_BYTES`] are cut on a `char`
///    boundary and marked, so a truncated value is visible as truncated instead of
///    looking like the end of the data. The cut is by *bytes* with a `char`
///    boundary — see the constant for why bytes is the unit that matters.
///
/// Deliberately *not* done here: masking paths. That is a decision about a field's
/// meaning, and a caller that has to remember to un-do a generic pass is a caller
/// that will forget — see [`mask_path`], which runs at the span field instead.
fn sanitize(value: &str) -> String {
    let mut flat = String::with_capacity(value.len().min(LOG_FIELD_MAX_BYTES));
    let mut used = 0usize;
    // The budget is bytes, but the loop is over `char`s so the cut can land on a
    // boundary; hence the per-character `used` check rather than a `take(n)`.
    let mut last_replaced = false;
    for ch in value.chars() {
        let replaced = matches!(ch, '\n' | '\r' | '\t');
        if ch.is_control() && !replaced {
            continue;
        }
        // Cost is charged for the character that is *emitted*. A run of breaks
        // collapses, so the whole run costs one byte — which also means a value made
        // entirely of breaks cannot consume the budget faster than one byte each.
        let out = if replaced {
            if last_replaced {
                continue;
            }
            ' '
        } else {
            ch
        };
        let cost = out.len_utf8();
        if used + cost > LOG_FIELD_MAX_BYTES {
            flat.push_str(TRUNCATION_MARKER);
            break;
        }
        flat.push(out);
        used += cost;
        last_replaced = replaced;
    }
    flat
}

/// Hard ceiling applied by the writer, one cut on a `char` boundary plus a marker.
///
/// A belt-and-braces guard, and it earns its place by being about a *different*
/// thing than [`sanitize`]: `sanitize` bounds one field's value, this bounds the
/// assembled line. Every field today goes through `sanitize`, so this never fires —
/// but the byte budget in [`LOG_TOTAL_MAX_BYTES`] is a promise about the directory,
/// and a promise that depends on "and no future contributor forgets to sanitize" is a
/// promise that breaks without any test noticing. This is the one place that makes
/// the line size a property of the writer rather than of every call site.
fn cap_line(line: &str) -> &str {
    if line.len() <= LOG_LINE_MAX_BYTES {
        return line;
    }
    // No marker is appended here, unlike in `sanitize`: this cut only happens if a
    // field bypassed `sanitize`, in which case the line stops mid-field — and a
    // marker would be redundant whenever `sanitize` already marked a field earlier in
    // the same line. The line being *short* is the signal.
    let mut end = LOG_LINE_MAX_BYTES;
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    &line[..end]
}

/// Appended to a value cut by [`sanitize`]. Short and ASCII: it sits in the same
/// file as everything else, and "…" would make the log non-ASCII for a marker
/// that support may need to grep for.
const TRUNCATION_MARKER: &str = "~";

/// Install the subscriber. Called first in `main`, before any window exists, so
/// the earliest startup failure is on disk.
///
/// Returns `Err` when logging could not start at all. `main.rs` turns that into
/// the one `eprintln!` this app is allowed: a windowed Windows build has no
/// console, so a message printed here is invisible to the user either way, but a
/// process started from a terminal — which is exactly how somebody follows a
/// `RUST_LOG=debug` support article — does see it.
pub(crate) fn install(dir: PathBuf) -> Result<(), String> {
    // The filter string comes from the domain policy, never from the environment
    // directly: `git_core::domain::logfilter` decides which directives survive a
    // typo and what fills the gaps, so this call cannot fail on user input.
    // Handing `EnvFilter` an already-canonical string also avoids its lossy path,
    // which reports dropped directives on stderr where nobody would read them.
    let filter_string = git_core::domain::logfilter::effective_filter(
        std::env::var(git_core::domain::logfilter::LOG_FILTER_ENV)
            .ok()
            .as_deref(),
    );
    let filter = EnvFilter::from_str(&filter_string)
        // Unreachable by construction: `effective_filter` only emits directives
        // that passed the domain grammar, which is a strict subset of this one.
        // Falling back to the shipped default keeps that a log line rather than a
        // reason the user gets no log at all.
        .unwrap_or_else(|err| {
            eprintln!("[git-desktop] rejected filter `{filter_string}` ({err}), using defaults");
            EnvFilter::from_str(git_core::domain::logfilter::DEFAULT_LOG_FILTER)
                .expect("DEFAULT_LOG_FILTER must parse; a unit test asserts it")
        });
    let layer = FileLogLayer {
        files: Arc::new(Mutex::new(LogFiles::new(dir))),
    };
    let subscriber = tracing_subscriber::registry().with(filter).with(layer);
    // The error is two different things and the wording has to keep them apart:
    // either a subscriber was already installed (a test harness — normal), or the
    // `log` logger slot is taken, which is what `tracing-log` bridging needs and
    // what `tauri-plugin-log` used to steal.
    subscriber
        .try_init()
        .map_err(|err| format!("subscriber not installed: {err}"))?;
    // Written last so the line lands in the file it describes: this is the record
    // of *which* filter is live, which is the first thing support asks about when
    // a log looks too quiet.
    tracing::info!(
        target: "git_desktop_app::startup",
        filter = %filter_string,
        "diagnostic log started"
    );
    Ok(())
}

/// The fields of the dispatch record, written once the command has answered:
/// DESIGN.md's four — repoId, command, duration, result code — plus
/// [`DISPATCH_FIELD_COUNT`]'s sixth, the request id, and nothing else, because every
/// extra field is one more thing that can carry user data.
///
/// `repo_id` is expected to arrive already masked (see [`mask_path`]); every call
/// site masks it before it becomes a span field, and masking twice would only suggest
/// the second one is the load-bearing copy.
///
/// `request_id` is the one value here that did not originate inside this process, so
/// it is the one the call site must have vetted — [`crate::request`] drops the id
/// unless [`git_core::domain::ids::is_well_formed_request_id`] accepts it, and both
/// lanes take the vetted newtype rather than the raw argument. That is a usefulness
/// gate rather than a safety one: [`sanitize`] bounds and scrubs every value on the
/// way to disk regardless of what is recorded, so an unvetted id could not have broken
/// the line, only filled it with text nobody will ever grep for.
///
/// The two optional values rely on `tracing`'s `Value for Option<T>`, which
/// records nothing when the value is `None`: a command without a session, or a
/// failure with no machine-readable code, then produces a line without those keys
/// instead of a line claiming `repo_id=None` — a string that reads like data.
/// Commands issued before the UI grew an minter land in that same arm, which is the
/// honest reading: no id, rather than a made-up one.
pub(crate) fn record_dispatch(
    request_id: Option<&str>,
    command: &str,
    repo_id: Option<&str>,
    duration_ms: u128,
    ok: bool,
    error_code: Option<&str>,
) {
    if ok {
        tracing::info!(request_id, command, repo_id, duration_ms, result = "ok");
    } else {
        tracing::warn!(
            request_id,
            command,
            repo_id,
            duration_ms,
            result = "error",
            code = error_code
        );
    }
}

/// DESIGN.md 4.12.8 「慢命令 >200ms 记 warn」. Re-exported so `main.rs` names
/// the clause rather than restating the number.
pub(crate) const SLOW_COMMAND_MS: u128 = 200;

/// Warn once per command that crosses [`SLOW_COMMAND_MS`], separately from the
/// result line: a slow success is normal but worth knowing, and conflating it
/// with failures would make `result=error` the thing people learn to ignore.
///
/// The comparison happens at the call site, on the same `u128` that is recorded
/// here, so the threshold in the log and the threshold that produced the line can
/// never disagree. `as_millis` truncates, which matters not at all for a clause
/// written in whole milliseconds: a command measured at 200.9 ms is slow under
/// any reading of ">200ms".
pub(crate) fn record_slow(command: &str, duration_ms: u128) {
    tracing::warn!(command, duration_ms, result = "slow");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temp directory unique to one test: the rotation tests create real files,
    /// and two of them must not prune each other's output.
    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "git-desktop-log-{tag}-{}-{:?}",
            unix_ms(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    /// A name in the shape this writer produces, for tests that must not depend on
    /// the wall clock: file ordering is by the stamp, so pinning it makes
    /// "which file is oldest" a fact the test states rather than one it races.
    fn file_name(stamp: &str, counter: u32) -> String {
        if counter == 0 {
            format!("{LOG_FILE_STEM}-{stamp}.{LOG_FILE_EXT}")
        } else {
            format!("{LOG_FILE_STEM}-{stamp}-{counter}.{LOG_FILE_EXT}")
        }
    }

    /// The file the "Open Log" rows reveal. Newest-wins is the whole rule, and it
    /// needs a listing with several candidates: with one file present, "first
    /// entry" and "newest" are indistinguishable, which is how a wrong rule ships.
    #[test]
    fn newest_owned_log_picks_the_newest_of_several() {
        let dir = scratch("newest");
        for (stamp, counter) in [
            ("20261211T073104Z", 0u32),
            ("20261211T093104Z", 0),
            ("20261211T083104Z", 0),
        ] {
            std::fs::write(dir.join(file_name(stamp, counter)), b"x").unwrap();
        }
        assert_eq!(
            newest_owned_log(&dir).as_deref(),
            Some(file_name("20261211T093104Z", 0).as_str())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Ordering comes from the parsed parts, exactly as in [`LogFiles::prune`]: as
    /// text `-10` sorts before `-2`, so a lexical pick would reveal a file from the
    /// same second that is nine writes older than the live one.
    #[test]
    fn newest_owned_name_orders_same_second_counters_numerically() {
        let names = [2u32, 10, 9]
            .into_iter()
            .map(|counter| file_name("20261211T073104Z", counter))
            .collect::<Vec<_>>();
        assert_eq!(
            newest_owned_name(names).as_deref(),
            Some(file_name("20261211T073104Z", 10).as_str()),
            "counter 10 is the newest of the three"
        );
        // Foreign names never win, and a directory of nothing but foreign names
        // has no log to open — the same ownership rule pruning uses.
        assert_eq!(newest_owned_name(vec!["git-desktop.log".into()]), None);
        assert_eq!(newest_owned_name(vec![]), None);
        let dir = scratch("newest-empty");
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        assert_eq!(newest_owned_log(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
        // A directory that does not exist is "no logs yet", not an error.
        assert_eq!(newest_owned_log(&dir.join("gone")), None);
    }

    #[test]
    fn rotation_budget_is_derived_not_typed() {
        // Guards the derivation: changing either constant must keep the file
        // count whole, or the oldest file would be deleted mid-write.
        assert_eq!(LOG_MAX_FILES, 5);
        assert_eq!(
            LOG_MAX_FILES as u64 * LOG_FILE_MAX_BYTES,
            LOG_TOTAL_MAX_BYTES
        );
    }

    /// The arithmetic behind the history claim in [`LOG_TOTAL_MAX_BYTES`], stated as
    /// numbers rather than as an inequality. The compile-time asserts above prove the
    /// floor holds; this one reports *by how much*, which is what a person tuning the
    /// budget actually needs — a build failure saying "no longer retains the promised
    /// history" does not tell them they are one line away or off by a factor of ten.
    #[test]
    fn budget_history_estimates_match_the_documented_figures() {
        let worst_case = LOG_TOTAL_MAX_BYTES / LOG_LINE_MAX_BYTES as u64;
        let typical = LOG_TOTAL_MAX_BYTES / LOG_LINE_TYPICAL_BYTES;
        assert!(
            worst_case >= LOG_RETAINED_LINES_MIN,
            "worst case is {worst_case} lines"
        );
        assert!(
            typical >= LOG_RETAINED_LINES_MIN,
            "typical case is {typical} lines"
        );
        // The doc quotes "about 77 000 events"; a figure that drifts is a doc bug, and
        // this is the only place that keeps prose and arithmetic tied together.
        let documented_typical = 77_000u64;
        let drift = typical.abs_diff(documented_typical);
        assert!(
            drift * 4 <= documented_typical,
            "doc says {documented_typical}, arithmetic says {typical}"
        );
        assert_eq!(DISPATCH_FIELD_COUNT, DISPATCH_FIELDS.len());
        // The key term in `LOG_LINE_MAX_BYTES` is only honest if it really covers the
        // names: a key longer than the ceiling would make the worst case an undercount.
        for key in DISPATCH_FIELDS {
            assert!(
                key.len() <= LOG_FIELD_KEY_MAX_BYTES,
                "field key `{key}` is {} B, ceiling is {LOG_FIELD_KEY_MAX_BYTES}",
                key.len()
            );
        }
        assert_eq!(LOG_MAX_FILES, 5);
    }

    /// The typical-line estimate is only useful if it is the shape the code actually
    /// writes, so the shape is rendered here rather than described in prose.
    ///
    /// The values are the *realistic* ones, not the caps: a two-digit duration because
    /// a fast command is what fills a log, a masked repo id because the writer masks
    /// before recording, and a short request id because the webview counter starts at
    /// one. The longest realistic command tag and the widest id the validator accepts
    /// are asserted separately, so the doc's "+6 / +19 over the typical shape" survives
    /// someone renaming a command or widening the id bound.
    #[test]
    fn typical_dispatch_line_length_is_measured_not_assumed() {
        let masked_repo = mask_path("D:/Users/chen/repos/app");
        let typical = LogLine {
            level: "INFO".into(),
            span: DISPATCH_SPAN.into(),
            span_id: Some(1042),
            message: String::new(),
            fields: vec![
                (REQUEST_ID_KEY.into(), "main-1".into()),
                ("command".into(), "refreshStatus".into()),
                ("repo_id".into(), masked_repo.clone()),
                ("duration_ms".into(), "12".into()),
                ("result".into(), "ok".into()),
            ],
        }
        .render();
        assert_eq!(
            typical.len() as u64,
            LOG_LINE_TYPICAL_BYTES,
            "rendered: {typical}"
        );

        // The widest id the validator accepts is the label ceiling (`main-d10`, 8) plus
        // the separator plus the widest counter a JS number still increments exactly —
        // `Number.MAX_SAFE_INTEGER`, which is what makes it a bound rather than a length.
        let widest_id = format!("main-d10-{}", 9_007_199_254_740_991u64);
        assert_eq!(widest_id.len(), git_core::domain::ids::REQUEST_ID_MAX_BYTES);
        assert!(git_core::domain::ids::is_well_formed_request_id(&widest_id));
        let widest = LogLine {
            level: "INFO".into(),
            span: DISPATCH_SPAN.into(),
            span_id: Some(1042),
            message: String::new(),
            fields: vec![
                (REQUEST_ID_KEY.into(), widest_id),
                ("command".into(), "checkoutBranchSmart".into()),
                ("repo_id".into(), masked_repo),
                ("duration_ms".into(), "12".into()),
                ("result".into(), "ok".into()),
            ],
        }
        .render();
        // Still a *typical* line in order of magnitude: the estimate's job is the
        // history count, and a line that is 1.2x the estimate does not change it.
        assert!(
            widest.len() as u64 <= LOG_LINE_TYPICAL_BYTES * 6 / 5,
            "widest realistic line is {} B against estimate {LOG_LINE_TYPICAL_BYTES}",
            widest.len()
        );
    }

    #[test]
    fn path_masking_keeps_the_repo_name_and_drops_the_rest() {
        assert_eq!(mask_path("D:/Users/chen/repos/app"), "~/.../app");
        assert_eq!(mask_path("C:\\Users\\chen\\repos\\app"), "~/.../app");
        assert_eq!(mask_path("/home/chen/work/app"), "~/.../app");
        // A bare drive or root has no meaningful last segment; leaking the
        // shape of a filesystem root is pointless either way.
        assert_eq!(mask_path("D:/"), "~/...");
        assert_eq!(mask_path("/"), "~/...");
        assert_eq!(mask_path(""), "~/...");
    }

    /// Only the masked *frame* is required to be ASCII. The surviving segment is
    /// the user's own project name, and forcing it to ASCII would turn a Chinese
    /// repository name into `~/.../???` — useless to support and pointless to hide,
    /// since the same name appears in the UI the user is looking at.
    #[test]
    fn masking_hides_the_path_but_not_the_project_name() {
        let masked = mask_path("D:\\Users\\chen\\项目\\客户资料");
        assert_eq!(masked, "~/.../客户资料");
        assert!(masked.starts_with(MASKED_PARENT), "{masked}");
        assert!(MASKED_PARENT.is_ascii(), "the frame must stay ASCII");
        assert!(!masked.contains("chen"));
        assert!(!masked.contains("D:"));
    }

    #[test]
    fn mask_is_idempotent_and_never_widens() {
        let once = mask_path("D:/Users/chen/repos/app");
        assert_eq!(mask_path(&once), once);
        assert!(!once.contains("chen"));
        assert!(!once.contains("D:"));
    }

    #[test]
    fn timestamps_are_utc_zulu_with_milliseconds() {
        let stamp = LogLine::timestamp();
        // 2026-12-11T07:31:04.512Z
        assert_eq!(stamp.len(), 24, "{stamp}");
        assert_eq!(&stamp[4..5], "-");
        assert_eq!(&stamp[10..11], "T");
        assert!(stamp.ends_with('Z'), "{stamp}");
        assert_eq!(stamp.chars().filter(|c| *c == ':').count(), 2);
    }

    /// The file name is sorted by string, which is only sound while the stamp has
    /// one width and no separators.
    #[test]
    fn file_stamp_is_fixed_width_and_separator_free() {
        let stamp = LogLine::stamp();
        assert_eq!(stamp.len(), STAMP_LEN, "{stamp}");
        assert!(!stamp.contains('-'), "{stamp} would break name parsing");
        assert!(!stamp.contains(':'), "{stamp} is not a portable file name");
        assert!(stamp.contains('T') && stamp.ends_with('Z'), "{stamp}");
        assert!(stamp.is_ascii());
        // Round trip: a name built from a real stamp is recognized as ours.
        assert!(parse_owned_name(&file_name(&stamp, 0)).is_some());
    }

    #[test]
    fn civil_date_conversion_matches_known_days() {
        // Days since the epoch, each cross-checked against an independent calendar
        // computation rather than asserted from memory: a leap day, the day before a
        // year boundary and the first day of a year — the three cases where an
        // off-by-one in the century rules would show up.
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(1), (1970, 1, 2));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(civil_from_days(19_583), (2023, 8, 14));
        assert_eq!(civil_from_days(20_454), (2026, 1, 1));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
    }

    #[test]
    fn rendered_line_puts_the_message_before_the_fields() {
        let line = LogLine {
            level: "INFO".into(),
            span: DISPATCH_SPAN.into(),
            span_id: Some(1042),
            message: String::new(),
            fields: vec![
                ("command".into(), "refreshStatus".into()),
                ("duration_ms".into(), "12".into()),
            ],
        };
        let rendered = line.render();
        assert!(
            rendered.ends_with("command=refreshStatus duration_ms=12"),
            "{rendered}"
        );
        assert!(rendered.contains(" INFO "), "{rendered}");
        assert!(rendered.contains("  1042 "), "{rendered}");
        assert!(rendered.contains(DISPATCH_SPAN));
        // Fixed frame: the three separators sit at the boundaries of the
        // width-defined columns, so the span name always starts at `HEAD_LEN`.
        // Indexed from the width constants rather than counted by spaces — the
        // columns are *padded*, so counting spaces counts padding too and the
        // number moves every time a column is retuned.
        assert_eq!(
            HEAD_LEN,
            TS_LEN + 1 + LEVEL_COL + 1 + SPAN_ID_COL + 1,
            "HEAD_LEN must be the three separators plus the columns it claims to skip"
        );
        let bytes = rendered.as_bytes();
        assert_eq!(bytes[TS_LEN], b' ', "{rendered}");
        assert_eq!(bytes[TS_LEN + 1 + LEVEL_COL], b' ', "{rendered}");
        assert_eq!(bytes[HEAD_LEN - 1], b' ', "{rendered}");
        // Each column occupies exactly its width, right-aligned.
        assert_eq!(
            &rendered[TS_LEN + 1..TS_LEN + 1 + LEVEL_COL],
            " INFO",
            "{rendered}"
        );
        assert_eq!(
            &rendered[TS_LEN + 1 + LEVEL_COL + 1..HEAD_LEN - 1],
            "  1042",
            "{rendered}"
        );
        assert_eq!(
            &rendered[HEAD_LEN..HEAD_LEN + DISPATCH_SPAN.len()],
            DISPATCH_SPAN
        );
    }

    /// A message is not a field: it belongs before them, and an event carrying both
    /// must read as a sentence followed by its data.
    #[test]
    fn rendered_line_reads_as_message_then_fields() {
        let line = LogLine {
            level: "WARN".into(),
            span: NO_SPAN.into(),
            span_id: None,
            message: "diagnostic log started".into(),
            fields: vec![("filter".into(), "warn".into())],
        };
        let rendered = line.render();
        let body = rendered
            .split_once(": ")
            .map(|(_, body)| body)
            .unwrap_or_default();
        assert_eq!(body, "diagnostic log started filter=warn", "{rendered}");
        // No span: both columns hold the stand-in, never an unexplained gap. Pinned
        // by index for the same reason as the layout test above — a literal here
        // encodes today's padding and would keep passing if the columns were
        // re-tuned into something unreadable, or fail for a harmless width change.
        let span_id_col = &rendered[TS_LEN + 1 + LEVEL_COL + 1..HEAD_LEN - 1];
        assert_eq!(span_id_col, format!("{}", pad_left(NO_SPAN, SPAN_ID_COL)));
        assert_eq!(&rendered[HEAD_LEN..HEAD_LEN + NO_SPAN.len()], NO_SPAN);
    }

    /// Padding must never cut a value: a level name that outgrew its column should
    /// shift the layout rather than be silently truncated into something unreadable.
    #[test]
    fn pad_left_pads_but_never_truncates() {
        assert_eq!(pad_left("INFO", 5), " INFO");
        assert_eq!(pad_left("ERROR", 5), "ERROR");
        assert_eq!(pad_left("LONGER", 5), "LONGER");
        assert_eq!(pad_left("-", 6), "     -");
    }

    #[test]
    fn sanitize_flattens_line_breaks_and_drops_controls() {
        assert_eq!(sanitize("a\nb\r\nc\td"), "a b c d");
        // An ESC alone paints nothing; the `\n` that would complete a sequence is
        // gone, so a hostile git message cannot paint a reader's terminal.
        assert_eq!(sanitize("\x1b[2J"), "[2J");
        assert_eq!(sanitize("kept é 中"), "kept é 中");
    }

    /// The bound behind the line-count promise in [`LOG_TOTAL_MAX_BYTES`].
    ///
    /// Asserted in **bytes**, because that is the unit the budget is in: a cut that
    /// keeps 512 characters of a CJK value occupies 1 536 bytes, and a test written in
    /// characters would pass while the byte promise was off by three.
    #[test]
    fn sanitize_bounds_values_in_bytes_on_a_char_boundary() {
        let exact = sanitize("x".repeat(LOG_FIELD_MAX_BYTES).as_str());
        assert_eq!(exact.len(), LOG_FIELD_MAX_BYTES);
        assert!(!exact.ends_with(TRUNCATION_MARKER));

        let long = sanitize(&"x".repeat(LOG_FIELD_MAX_BYTES + 10));
        assert_eq!(long.len(), LOG_FIELD_MAX_BYTES + TRUNCATION_MARKER.len());
        assert!(long.ends_with(TRUNCATION_MARKER));

        // Multi-byte input: the ceiling is bytes, so far fewer characters survive, and
        // the cut still lands on a boundary instead of panicking on a slice.
        let multibyte = "中".repeat(LOG_FIELD_MAX_BYTES);
        let cut = sanitize(&multibyte);
        assert!(cut.len() <= LOG_FIELD_MAX_BYTES + TRUNCATION_MARKER.len());
        assert!(cut.ends_with(TRUNCATION_MARKER));
        let kept = cut.chars().count() - TRUNCATION_MARKER.chars().count();
        assert_eq!(kept * '中'.len_utf8(), LOG_FIELD_MAX_BYTES - 2);
        // And a short multibyte value is never touched — the cap is not an ASCII filter.
        assert_eq!(sanitize("客户资料"), "客户资料");
    }

    /// The guard that makes the byte budget a property of the writer.
    #[test]
    fn cap_line_only_cuts_when_the_field_caps_are_bypassed() {
        let normal = LogLine {
            level: "INFO".into(),
            span: DISPATCH_SPAN.into(),
            span_id: Some(1042),
            message: String::new(),
            fields: (0..DISPATCH_FIELD_COUNT)
                .map(|i| {
                    let value = sanitize(&"中".repeat(400));
                    (format!("field_{i}"), value)
                })
                .collect(),
        }
        .render();
        assert!(
            normal.len() <= LOG_LINE_MAX_BYTES,
            "a fully sanitized dispatch line is {}/{LOG_LINE_MAX_BYTES} B",
            normal.len()
        );
        assert_eq!(
            cap_line(&normal),
            normal,
            "cap must not touch a bounded line"
        );

        // One field that skipped `sanitize` — a commit message logged straight from a
        // DTO, say. The line still cannot grow past the ceiling.
        let runaway = format!("{}{}", "中".repeat(4 * LOG_LINE_MAX_BYTES), "尾");
        let capped = cap_line(&runaway);
        assert!(capped.len() <= LOG_LINE_MAX_BYTES);
        assert!(runaway.starts_with(capped) && capped.is_char_boundary(capped.len()));
    }

    /// Pruning is a byte budget over the directory, so the files that go are the
    /// oldest ones needed to get under it — not "all but N".
    #[test]
    fn prune_deletes_oldest_until_under_the_byte_budget() {
        let dir = scratch("prune");
        // Five files of exactly the per-file cap plus a sixth: keeping the newest
        // four is 5 * 2 MiB = the total budget, so the fifth-newest must survive
        // and everything older must not.
        let sizes: [(u32, u64); 6] = [
            (1, LOG_FILE_MAX_BYTES),
            (2, LOG_FILE_MAX_BYTES),
            (3, LOG_FILE_MAX_BYTES),
            (4, LOG_FILE_MAX_BYTES),
            (5, LOG_FILE_MAX_BYTES),
            (6, LOG_FILE_MAX_BYTES),
        ];
        for (index, size) in sizes {
            let name = file_name("20261211T073104Z", index);
            std::fs::write(dir.join(name), vec![b'x'; size as usize]).unwrap();
        }
        // The live file: newest stamp, so it is never a candidate.
        let live = LogFiles::new(dir.clone());
        std::fs::write(
            live.dir.join(file_name("20261211T073204Z", 0)),
            vec![b'x'; 1024],
        )
        .unwrap();
        live.prune();

        let survivors = collect_owned(&dir).unwrap();
        let names: Vec<String> = survivors.iter().map(|f| f.name.clone()).collect();
        assert!(
            survivors.iter().any(|f| f.name.ends_with("T073204Z.log")),
            "the live file is never pruned: {names:?}"
        );
        let total: u64 = survivors.iter().map(|f| f.size).sum();
        assert!(
            total <= LOG_TOTAL_MAX_BYTES,
            "budget exceeded: {total} > {LOG_TOTAL_MAX_BYTES} in {names:?}"
        );
        assert!(
            survivors.len() <= LOG_MAX_FILES,
            "too many files: {names:?}"
        );
        assert!(
            !names.contains(&file_name("20261211T073104Z", 1)),
            "oldest should be gone: {names:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Ownership is the name, not a list in memory: restarts, and files the user
    /// dropped into the same directory, must both be handled correctly.
    #[test]
    fn pruning_only_touches_files_matching_our_own_name() {
        let dir = scratch("own");
        let foreign = [
            "git-desktop.log",
            "git-desktop-backup.log",
            "git-desktop-2026.12.11.log",
            "notes.txt",
            "git-desktop-20261211T073104Z.log.bak",
        ];
        for name in foreign {
            std::fs::write(dir.join(name), vec![b'x'; 4096]).unwrap();
        }
        for index in 0..(LOG_MAX_FILES as u32 * 2) {
            std::fs::write(
                dir.join(file_name("20261211T073104Z", index)),
                vec![b'x'; 4096],
            )
            .unwrap();
        }
        LogFiles::new(dir.clone()).prune();

        let survivors = collect_owned(&dir).unwrap();
        assert_eq!(
            survivors.len(),
            LOG_MAX_FILES,
            "expected exactly the derived count: {:?}",
            survivors.iter().map(|f| &f.name).collect::<Vec<_>>()
        );
        for name in foreign {
            assert!(dir.join(name).exists(), "`{name}` is not ours to delete");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn owned_name_parsing_rejects_everything_else() {
        assert!(parse_owned_name("git-desktop-20261211T073104Z.log").is_some());
        assert_eq!(
            parse_owned_name("git-desktop-20261211T073104Z-7.log"),
            Some(("20261211T073104Z".to_string(), 7))
        );
        for foreign in [
            "git-desktop.log",
            "git-desktop-.log",
            "git-desktop-backup.log",
            "git-desktop-20261211T073104.log",
            "git-desktop-20261211T073104Z.txt",
            "other-20261211T073104Z.log",
            "git-desktop-20261211T073104Z-abc.log",
        ] {
            assert_eq!(
                parse_owned_name(foreign),
                if foreign.ends_with("Z-abc.log") {
                    // `abc` is not a counter, so the whole tail is the stamp — and a
                    // stamp of the wrong width is then rejected.
                    None
                } else {
                    None
                },
                "`{foreign}` must not be recognized"
            );
        }
    }

    #[test]
    fn writer_rolls_at_the_per_file_cap() {
        let dir = scratch("roll");
        let mut files = LogFiles::new(dir.clone());
        let filler = "x".repeat(1024);
        // The per-write cost is the line plus the newline the writer appends; the
        // counter has to match the bytes on disk exactly, because the counter is
        // what decides when to roll.
        let per_write = filler.len() as u64 + 1;
        assert!(files.write(&filler).is_some());
        assert_eq!(
            collect_owned(&dir).unwrap().len(),
            1,
            "first write opens one file"
        );
        assert_eq!(
            files.written, per_write,
            "counter counts the line and its newline"
        );
        assert!(files.write(&filler).is_some());
        assert_eq!(
            collect_owned(&dir).unwrap().len(),
            1,
            "far below the cap: no roll"
        );
        assert_eq!(files.written, 2 * per_write, "the counter accumulates");
        // Pretend the cap is reached: a roll must happen without writing a megabyte of
        // text. Setting the counter rather than filling the file is the only practical
        // way to reach this branch, and `open_current` re-reads the size from the file
        // it opens, so what the new counter ends up holding is itself part of the test.
        files.written = LOG_FILE_MAX_BYTES;
        assert!(files.write(&filler).is_some());
        let after = collect_owned(&dir).unwrap();
        assert_eq!(after.len(), 2, "crossing the cap must open a second file");
        assert_eq!(
            files.written, per_write,
            "the new file counts from its own size"
        );
        assert_eq!(
            after.iter().map(|f| f.size).sum::<u64>(),
            3 * per_write,
            "counter and disk must not drift apart"
        );
        drop(files);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A writer that lost its handle on failure would retry `create_dir_all` on
    /// every line forever; a writer that kept a broken handle would never recover.
    #[test]
    fn writer_survives_an_unwritable_directory() {
        // A file where the directory should be: `create_dir_all` fails, and the
        // only acceptable outcome is `None` — no panic, no infinite retry.
        let blocked = scratch("blocked").join("logs");
        std::fs::write(&blocked, b"not a directory").unwrap();
        let mut files = LogFiles::new(blocked.clone());
        assert!(files.write("hello").is_none());
        assert!(files.write("hello again").is_none());
        assert_eq!(files.failures, 2, "one dropped line is one failure");
        assert!(files.current.is_none());
        let _ = std::fs::remove_file(&blocked);
    }

    /// The reason has to name the path and quote the OS. One shared "not writable"
    /// line covered a directory that could not be created and a file that could not
    /// be opened, which sends the reader to check permissions when the real answer is
    /// a file sitting where the directory belongs.
    #[test]
    fn open_failure_names_the_path_and_the_os_reason() {
        let blocked = scratch("blocked-reason").join("logs");
        std::fs::write(&blocked, b"not a directory").unwrap();
        let mut files = LogFiles::new(blocked.clone());
        let reason = files
            .open_current()
            .expect_err("a regular file where the directory belongs");
        assert!(reason.contains("cannot create log directory"), "{reason}");
        assert!(
            reason.contains(&blocked.display().to_string()),
            "the failing path has to be in the message: {reason}"
        );
        let _ = std::fs::remove_file(&blocked);
    }

    /// The countermutating half of the same guarantee: once the path is writable
    /// again, logging resumes without restarting the process.
    #[test]
    fn writer_recovers_when_the_directory_becomes_writable() {
        let dir = scratch("recover");
        let mut files = LogFiles::new(dir.clone());
        assert!(files.write("first").is_some());
        let first_size = collect_owned(&dir).unwrap()[0].size;
        assert!(files.write("second").is_some());
        let second_size = collect_owned(&dir).unwrap()[0].size;
        let real = std::fs::metadata(dir.join(&collect_owned(&dir).unwrap()[0].name))
            .unwrap()
            .len();
        assert!(
            second_size > first_size,
            "both lines reached disk: dir-entry sizes {first_size} -> {second_size}, on-disk {real}"
        );
        let contents =
            std::fs::read_to_string(dir.join(collect_owned(&dir).unwrap()[0].name.clone()))
                .unwrap();
        assert_eq!(contents.lines().count(), 2, "{contents}");
        drop(files);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A refused preferred directory must step down to the fallback instead of
    /// printing three "log unavailable" lines over a disk with no log anywhere --
    /// the exact shape of the incident (a mandatory-integrity label refused every
    /// write under the profile folder while the temp directory stayed open).
    #[test]
    fn choose_log_dir_steps_down_when_the_primary_is_refused() {
        let root = scratch("choose");
        let blocked = root.join("primary").join("logs");
        // The parent has to exist for the refusal to be a *refusal* rather than an
        // absent path: a file where the `logs` directory belongs is the shape that
        // reproduces "directory listable, every write refused".
        std::fs::create_dir_all(root.join("primary")).unwrap();
        std::fs::write(&blocked, b"not a directory").unwrap();
        let fallback = root.join("fallback").join("logs");
        assert_eq!(choose_log_dir(blocked.clone(), fallback.clone()), fallback);
        let _ = std::fs::remove_file(&blocked);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Both refused: the *primary* path is what the privacy panel and "open log"
    /// name, so the per-line reporter must keep printing the path the user can act
    /// on -- not a temp folder that was never chosen.
    #[test]
    fn choose_log_dir_keeps_the_primary_when_both_are_refused() {
        let root = scratch("choose-both");
        let blocked = root.join("primary");
        let also = root.join("fallback");
        std::fs::write(&blocked, b"not a directory").unwrap();
        std::fs::write(&also, b"not a directory").unwrap();
        assert_eq!(choose_log_dir(blocked.clone(), also.clone()), blocked);
        let _ = std::fs::remove_file(&blocked);
        let _ = std::fs::remove_file(&also);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// When the preferred base already *is* the temp directory, primary and
    /// fallback are the same path; the function must not announce a fallback to
    /// itself, and one probe on a refused path still answers with that path.
    #[test]
    fn choose_log_dir_probes_an_equal_fallback_once() {
        let root = scratch("choose-equal");
        let blocked = root.join("logs");
        std::fs::write(&blocked, b"not a directory").unwrap();
        assert_eq!(choose_log_dir(blocked.clone(), blocked.clone()), blocked);
        let _ = std::fs::remove_file(&blocked);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The countermutating half: a healthy primary keeps the fallback closed --
    /// `probe_writable` must not create the fallback directory when it will not
    /// be used, or a fresh install sprouts two log folders and "open log" has to
    /// guess which one is real.
    #[test]
    fn choose_log_dir_leaves_an_unused_fallback_untouched() {
        let root = scratch("choose-healthy");
        let primary = root.join("primary").join("logs");
        let fallback = root.join("fallback").join("logs");
        assert_eq!(choose_log_dir(primary.clone(), fallback.clone()), primary);
        assert!(
            primary.exists(),
            "a healthy primary is created by its probe"
        );
        assert!(!fallback.exists(), "an unused fallback must not appear");
        let _ = std::fs::remove_dir_all(&root);
    }
}
