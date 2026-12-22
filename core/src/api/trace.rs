//! Wire types for the execution trace behind the task centre's 「复制命令 / 复制输出」
//! (DESIGN.md 2.11.4 登记项 ③, 4.12.8 「Git 控制台：记录所有 shell 调用」).
//!
//! Like [`crate::api::lfs`] and [`crate::api::conflictscan`], every DTO here is a *mirror*
//! of a domain type — [`crate::domain::trace::TraceLine`] — projected by one function, so a
//! new domain field has to be noticed here instead of deserialising into a stale shape on
//! the TS side. The domain type deliberately carries no `Serialize`: `domain/**` is std-only
//! (DESIGN 4.12.1), which is also why the *rendered* form below is computed in this layer.
//!
//! # The command line is pre-rendered; the exit sentence is not
//!
//! [`JobTraceLineDto::command_line`] is [`TraceLine::command_line`], handed over rather than
//! re-derived. The alternative — shipping `args` and quoting on the TS side — would put a
//! second argv-quoting implementation at the far, drift-prone end of the copy path, and this
//! value is specifically what lands in a bug report pasted from another machine (D76:
//! 格式出现在离代码最远、漂移最快的地方是反模式).
//!
//! The *exit/duration* sentence is **not** shipped pre-rendered, and that boundary is the
//! design rather than an oversight: [`TraceLine::display_block`] is
//! `command_line + output + (exit=…, N ms)`. Shipping it would duplicate `output` — the only
//! field large enough to matter — and so double the message cost to save a ~25-byte frame.
//! The frame is therefore composed in the UI from `commandLine`/`output` plus the structured
//! `exitCode`/`durationMs`, while everything whose correctness is load-bearing (credential
//! masking, argv quoting) stays engine-side.
//!
//! # The message budget is measured, not priced
//!
//! DESIGN 4.12.4 states 「单条消息上限 1MB，超出分块」; [`TRACE_WIRE_BUDGET_BYTES`] is that
//! clause and the only size constant in this file.
//!
//! A *line* cap — the shape [`crate::api::conflictscan::PREVIEW_LINES_MAX`] uses — is the
//! wrong instrument here: measured trace lines span three orders of magnitude (0 B for
//! `git fsck --full`, 290 B for a rejected push, 95 265 B for `git fetch --progress` on a
//! 2 000-ref remote; `.tmp/m43-traceprobe/`, git 2.56.0.windows.2), so any fixed line count
//! is either no cap at all or a truncation of an ordinary job. Byte *pricing* is also
//! unusable: serde_json escapes `"` and `\` to two bytes and a control character to six, so
//! a projection is only ever an estimate, and an under-estimate is a message over a published
//! cap.
//!
//! So [`project`] serialises and measures. The measurement is the same shape Tauri sends: a
//! success body is the serialized return value, so measuring the DTO's own `to_string`
//! measures the body rather than a proxy for it. If the envelope ever grows, the fix is one
//! more wrapper here, not a re-derived constant. Truncation keeps a contiguous **newest
//! suffix**, because the line that explains a failed job is the last one — the same eviction
//! order [`crate::domain::trace::TraceStore`] uses for the same reason.
//!
//! # What `commands_total` honestly means
//!
//! [`JobTraceDto::commands_total`] is every spawn the job recorded, and [`JobTraceDto::lines`]
//! is only the newest tail that survived two independent caps — the store's own
//! ([`crate::domain::trace::TRACE_JOB_MAX_BYTES`], oldest dropped first) and this layer's
//! message budget. The two numbers are allowed to differ, and the DTO says which cap caused
//! it rather than leaving the panel to guess: [`JobTraceDto::lines_retention_capped`] is set
//! when the store had already dropped records before this projection ran, and
//! [`JobTraceDto::lines_truncated`] when this message could not carry everything the store
//! still had. Both may be true at once — a long job whose tail is also verbose.
//!
//! The total comes from the store's push counter ([`crate::domain::trace::TraceSnapshot`]),
//! never from the retained list: 被截断的列表不得再喂给任何计数 (the standing rule at
//! [`crate::api::conflictscan`]'s module doc). It is named `commands_total` rather than
//! `lines_total` because that is the unit the panel quotes — 「共 N 条命令」 — and the field
//! finally counts commands rather than retained list entries.
//! [`JobTraceDto::capacity_bytes`] is shipped as well so a panel can state the retention the
//! list *is* bounded by, not just the fact that it is bounded.
//!
//! Numeric rule (repo-wide): no bare `u64`/`i64` crosses here — every one is
//! `#[specta(type = f64)]` with an inline proof that its lossy range is unreachable. No
//! `#[specta::specta]` attributes: these are plain data carriers; `main.rs` owns annotation.

use crate::domain::trace::{TraceLine, TraceSnapshot, TRACE_JOB_MAX_BYTES};
use serde::{Deserialize, Serialize};

/// The IPC message cap this projection must fit inside: DESIGN 4.12.4
/// 「单条消息上限 1MB，超出分块」 = 1 MiB, pinned by
/// [`the_wire_budget_is_the_clause_it_cites`] because editing it moves a published contract
/// rather than tuning a knob. The number is read from [`crate::api::frames::IPC_MESSAGE_CAP_BYTES`]
/// rather than restated: the frame codec owns that clause, and a second literal for one clause
/// is two constants that can disagree — and the day they do, this lane is silently over a
/// published cap while its tests stay green. Chunking is the spec's own follow-up, now built
/// ([`crate::api::frames`]); a trace keeps truncating instead, because a trace is a *pull*
/// answer, so dropping the oldest middle and self-reporting it is honest where chunking would
/// be a second protocol (same posture as [`crate::domain::imagediff`]'s 1 MiB cap, which
/// likewise declines to invent a second number).
pub const TRACE_WIRE_BUDGET_BYTES: usize = crate::api::frames::IPC_MESSAGE_CAP_BYTES;

/// One spawn, as the task centre and the Git console display it.
///
/// Field order follows [`TraceLine`]'s so the projection reads as a diff against the domain
/// type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct JobTraceLineDto {
    /// Executable file name, `.exe` dropped (domain doc: install layout does not belong in a
    /// shared screenshot, and `git.exe`/`git` are the same command).
    pub program: String,
    /// Masked argv. Shipped alongside [`Self::command_line`] because 4.12.8 asks for the
    /// parameter *array* and a pane renders one chip per argument — the two are one fact in
    /// two shapes, not two sources of truth.
    pub args: Vec<String>,
    /// The engine's own single-line spelling, ready for 复制命令. See the module doc.
    pub command_line: String,
    /// `None` = killed by the Stop button, or the child produced no status. Kept distinct
    /// from `Some(0)` and `Some(1)` because "I stopped it", "it worked" and "it failed" are
    /// three answers to the question the user is actually asking; the UI renders `None` as
    /// 「已被停止」 rather than as a blank slot.
    pub exit_code: Option<i32>,
    /// Spawn-to-reap wall clock (4.12.8 lists 耗时 as required). `u64` → `f64` is lossless to
    /// 2^53 ms ≈ 285 000 years, so no measured duration can round.
    #[specta(type = f64)]
    pub duration_ms: u64,
    /// Masked stdout+stderr in read order (git's progress goes to stderr, so a real
    /// transcript interleaves the streams and they cannot be split by meaning).
    pub output: String,
    /// Self-report: `output` was cut by the domain's per-line cap. The marker sentence is
    /// already inside `output`; the flag carries the *fact* so the pane can style the row as
    /// partial without re-reading the text for a literal.
    pub truncated: bool,
}

/// Everything the task centre asked about one job.
///
/// The "why is this list short" channels stay separate because they need three different
/// sentences, and the panel must not infer one from the absence of another:
/// [`Self::unknown_job`] (not tracked any more), [`Self::trace_available`] (tracked, tracing
/// off), [`Self::lines_retention_capped`] (recorded more than the job's record cap keeps) and
/// [`Self::lines_truncated`] (recorded, retained, cut to fit this message).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct JobTraceDto {
    /// The job this answer is about, echoed so a panel that fired three of these cannot
    /// attach the wrong transcript to the wrong row.
    #[specta(type = f64)]
    pub job_id: u64,
    /// `true` ⇒ the id is not in the router's job list. Carried in the payload rather than
    /// returned as an `ApiError` because the panel is *already* showing this row: a job that
    /// aged out of retention between paint and click must answer 「这条已经不记了」, not raise
    /// a failure dialog for a click the user was entitled to make.
    pub unknown_job: bool,
    /// `false` ⇒ the job was tracked but no trace is retained for it. Two ways to get there,
    /// one sentence (「这条作业没有留下命令记录」): the job ran before tracing existed (D90 ①:
    /// a store is created from the first spawn of a *traced* job onward), or its trace was
    /// evicted by the process-wide budget while the job row itself is still listed. Neither
    /// is a race against the writer, and the panel must not render either as "the job ran no
    /// commands" — that claim belongs to `trace_available: true` with an empty `lines`.
    pub trace_available: bool,
    /// Lines carried, oldest first. A newest-last contiguous suffix of the recorded trace
    /// when [`Self::lines_retention_capped`] or [`Self::lines_truncated`] is set.
    pub lines: Vec<JobTraceLineDto>,
    /// Every spawn this job recorded, including the ones the store's retention dropped and the
    /// ones this message dropped. Never derived from [`Self::lines`] — 被截断的列表不得再喂给
    /// 任何计数 (the standing rule at [`crate::api::conflictscan`]'s module doc) — which is why
    /// it is read from the store's push counter rather than counted here.
    ///
    /// `u32` rather than the counter's `u64`: the store's own cap is reached after roughly
    /// 4 096 records of the maximum line size, and one record per spawn means a job would have
    /// to spawn four billion child processes to reach the difference. Saturated rather than
    /// truncated so the unreachable case degrades to a wrong-but-bounded number.
    pub commands_total: u32,
    /// Self-report: this message could not carry every line the store still had.
    pub lines_truncated: bool,
    /// Self-report: the store had already dropped this job's oldest records before this
    /// projection ran ([`crate::domain::trace::TRACE_JOB_MAX_BYTES`]).
    ///
    /// Its own field rather than a consequence of [`Self::lines_truncated`], because the two
    /// need two sentences and the user's next action differs. A retention cut is a property of
    /// the *job* — 「共 500 条命令，这里显示最新 40 条」 — and nothing the user can do about it
    /// from this dialog; a message cut is a property of *this answer*, so the panel offers the
    /// refresh that actually changes the answer. Collapsing them would either deny the retry
    /// where it works or promise a retry where it cannot.
    pub lines_retention_capped: bool,
    /// The per-job retention this trace is bounded by
    /// ([`crate::domain::trace::TRACE_JOB_MAX_BYTES`]), so a panel can say 「最新 N 条（保留
    /// 上限 512 KiB）」 rather than implying the list is the complete transcript. `u64` rather
    /// than `usize`-sized because the wire has no bare-integer type: the value is a
    /// compile-time constant far below f64's exact-integer ceiling, and the wider type is
    /// what lets the sentence survive a future cap increase without a wire change.
    #[specta(type = f64)]
    pub capacity_bytes: u64,
}

/// The three-state answer for one job id, built from the two facts the router holds.
///
/// `recorded` is `None` when the trace ledger knows nothing about the job; `job_known` is
/// whether the *job list* still does. Keeping the pair here rather than inside the projection
/// is what lets [`project`] stay a pure function of a snapshot, testable without a registry.
#[must_use]
pub fn answer(job_id: u64, recorded: Option<TraceSnapshot>, job_known: bool) -> JobTraceDto {
    match recorded {
        Some(snapshot) => project(job_id, snapshot),
        None if job_known => empty(job_id, false, false),
        None => empty(job_id, true, false),
    }
}

/// Project one trace snapshot into a single IPC answer that fits the message budget.
///
/// The fit is found by measuring serialisations, not by estimating them (module doc). The
/// search keeps a *contiguous newest suffix*, because a trace is read as a timeline: a
/// middle-cut transcript reads as "the job stopped talking", which fabricates a fact about
/// the child process rather than reporting one about this message.
#[must_use]
fn project(job_id: u64, snapshot: TraceSnapshot) -> JobTraceDto {
    let TraceSnapshot { lines, pushed } = snapshot;
    let mut dto = empty(job_id, false, true);
    dto.commands_total = total_of(pushed);
    // Derived, not reported: the store's counter and its deque are one atomic read
    // (`TraceStore::snapshot`), so "recorded more than kept" is exactly `pushed > len` and
    // there is no second counter that could disagree with the first.
    dto.lines_retention_capped = pushed > u64::try_from(lines.len()).unwrap_or(u64::MAX);
    if lines.is_empty() {
        return dto;
    }

    // Everything fits — the common case, and the only case worth one measurement.
    dto.lines = lines.iter().map(project_line).collect();
    if fits(&dto) {
        return dto;
    }

    // Largest fitting newest suffix, by bisection. The predicate is monotone in the kept
    // count (every line only adds bytes), which is what makes a search rather than a loop
    // correct. Probing `keep == 0` deliberately keeps one extra measurement in the search
    // instead of a guarded subtraction that underflows when `keep` reaches zero.
    let all = lines.len();
    let mut low = 0usize;
    let mut high = all;
    let mut best: Option<JobTraceDto> = None;
    while low <= high {
        let keep = low + (high - low) / 2;
        let mut candidate = empty(job_id, false, true);
        candidate.commands_total = dto.commands_total;
        candidate.lines_retention_capped = dto.lines_retention_capped;
        candidate.lines = lines[all - keep..].iter().map(project_line).collect();
        candidate.lines_truncated = keep != all;
        if fits(&candidate) {
            best = Some(candidate);
            low = keep + 1;
        } else if keep == 0 {
            break;
        } else {
            high = keep - 1;
        }
    }

    best.unwrap_or_else(|| {
        // Even an empty list does not fit, so the budget is smaller than the fixed fields:
        // report the truncation rather than pretend the job produced nothing.
        dto.lines_truncated = true;
        dto.lines = Vec::new();
        dto
    })
}

/// An answer with no lines, for the three states that have none.
fn empty(job_id: u64, unknown_job: bool, trace_available: bool) -> JobTraceDto {
    JobTraceDto {
        job_id,
        unknown_job,
        trace_available,
        lines: Vec::new(),
        commands_total: 0,
        lines_truncated: false,
        lines_retention_capped: false,
        capacity_bytes: u64::try_from(TRACE_JOB_MAX_BYTES).unwrap_or(u64::MAX),
    }
}

/// `u64` → `u32` saturation for a command count. Unreachable in practice (the store's own cap
/// is reached long before four billion records) and saturated rather than truncated so an
/// unreachable case degrades to a wrong-but-bounded number rather than a wrapped one.
fn total_of(count: u64) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// One domain line → one wire line. A free function rather than a `From` impl so the
/// rendered field is a visible argument of the projection rather than hidden in a trait.
fn project_line(line: &TraceLine) -> JobTraceLineDto {
    JobTraceLineDto {
        program: line.program.clone(),
        args: line.args.clone(),
        command_line: line.command_line(),
        exit_code: line.exit_code,
        duration_ms: line.duration_ms,
        output: line.output.clone(),
        truncated: line.truncated,
    }
}

fn fits(dto: &JobTraceDto) -> bool {
    // `to_string` because the contract is about bytes on the wire; a `serde_json::Value` is
    // a tree, not a size. Infallible for this type (no maps with non-string keys, no floats),
    // and `usize::MAX` on the impossible error makes an oversized answer rather than a
    // silently accepted one.
    serde_json::to_string(dto)
        .map(|text| text.len() <= TRACE_WIRE_BUDGET_BYTES)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::trace::TRACE_LINE_MAX_BYTES;

    fn line(program: &str, args: &[&str], exit_code: Option<i32>, output: String) -> TraceLine {
        TraceLine::new(std::path::Path::new(program), args, exit_code, 42, output)
    }

    /// A snapshot where nothing was evicted: every line the store holds is one it was given.
    fn kept(lines: Vec<TraceLine>) -> TraceSnapshot {
        TraceSnapshot {
            pushed: lines.len() as u64,
            lines,
        }
    }

    /// A snapshot that *has* dropped records, so the retention flag has something to report.
    /// The gap is passed rather than derived so a test can state the history it means; the
    /// callers keep each snapshot one a real store could be in (see the sizing notes there).
    fn evicted(lines: Vec<TraceLine>, pushed: u64) -> TraceSnapshot {
        TraceSnapshot { pushed, lines }
    }

    fn wire(dto: &JobTraceDto) -> serde_json::Value {
        serde_json::to_value(dto).expect("DTO always serialises")
    }

    #[test]
    fn the_wire_budget_is_the_clause_it_cites() {
        // DESIGN 4.12.4 「单条消息上限 1MB」 — 1 MiB, not 10^6. Editing this changes the
        // published contract and has to be argued against the spec text, not tuned.
        assert_eq!(TRACE_WIRE_BUDGET_BYTES, 1_048_576);
    }

    #[test]
    fn every_field_of_a_spawn_crosses_the_wire_under_camel_case() {
        let dto = answer(
            7,
            Some(kept(vec![line(
                "git",
                &["fetch", "--progress"],
                Some(1),
                "boom".into(),
            )])),
            true,
        );
        let json = wire(&dto);
        let row = &json["lines"][0];
        assert_eq!(row["program"], "git");
        assert_eq!(row["args"][1], "--progress");
        assert_eq!(row["commandLine"], "git fetch --progress");
        assert_eq!(row["exitCode"], 1);
        assert_eq!(row["durationMs"], 42);
        assert_eq!(row["output"], "boom");
        assert_eq!(row["truncated"], false);
        assert_eq!(json["jobId"], 7);
        assert_eq!(json["commandsTotal"], 1);
        assert_eq!(json["linesTruncated"], false);
        assert_eq!(json["linesRetentionCapped"], false);
        assert_eq!(json["unknownJob"], false);
        assert_eq!(json["traceAvailable"], true);
        assert_eq!(json["capacityBytes"], TRACE_JOB_MAX_BYTES as u64);
        // The snake_case spellings must be *absent*, not merely unused: a stale TS mirror
        // only fails loudly if the old key is not also served. `linesTotal` is checked too
        // because that was this field's name before the push counter made "total" honest —
        // a mirror still reading it would silently pin the count at the retained length.
        assert!(row.get("command_line").is_none());
        assert!(json.get("commands_total").is_none());
        assert!(json.get("lines_total").is_none());
        assert!(json.get("linesTotal").is_none());
    }

    #[test]
    fn a_killed_child_stays_distinguishable_from_a_successful_one() {
        let killed = answer(
            9,
            Some(kept(vec![line("git", &["fetch"], None, String::new())])),
            true,
        );
        let ok = answer(
            9,
            Some(kept(vec![line("git", &["fetch"], Some(0), String::new())])),
            true,
        );
        assert_eq!(killed.lines[0].exit_code, None);
        assert_eq!(ok.lines[0].exit_code, Some(0));
        assert_eq!(
            wire(&killed)["lines"][0]["exitCode"],
            serde_json::Value::Null
        );
        assert_ne!(
            wire(&killed),
            wire(&ok),
            "killed and exit-0 must not collapse into one answer on the wire"
        );
    }

    #[test]
    fn the_engines_own_quoting_is_what_the_copy_gets() {
        let dto = answer(
            3,
            Some(kept(vec![line(
                "git",
                &["commit", "-m", "two words"],
                Some(0),
                String::new(),
            )])),
            true,
        );
        // Pinned against a re-implementation: an unquoted copy would run as two arguments on
        // the machine it is pasted into.
        assert_eq!(dto.lines[0].command_line, "git commit -m \"two words\"");
        assert_eq!(
            dto.lines[0].args[2], "two words",
            "the array stays unquoted and whole"
        );
    }

    #[test]
    fn credentials_never_reach_the_copy_fields() {
        // The mask is applied inside `TraceLine::new`, and `command_line` is derived from the
        // masked argv — this pins that the derivation cannot reintroduce a secret.
        let dto = answer(
            4,
            Some(kept(vec![line(
                "git",
                &["fetch", "https://user:sekret@host.example/r.git"],
                Some(0),
                "remote: ok".into(),
            )])),
            true,
        );
        let text = serde_json::to_string(&dto).unwrap();
        assert!(
            !text.contains("sekret"),
            "masked trace leaked a credential: {text}"
        );
        assert!(
            text.contains("host.example"),
            "masking must not eat the host"
        );
    }

    /// The honesty this DTO exists to provide.
    ///
    /// A long job used to answer with a short list and a total that matched the list, so the
    /// panel could only print 「共 40 条」 for a job that ran 500 commands — and its row
    /// numbering, which counts up from `total - shown`, silently relabelled the oldest visible
    /// command as command 1. Both halves are pinned here: the count is the history, and the
    /// flag says which cap produced the gap.
    ///
    /// The fixture is sized from the caps it is exercising, not from a made-up list length: the
    /// store keeps records until their output passes [`TRACE_JOB_MAX_BYTES`], and one record's
    /// output is capped at [`TRACE_LINE_MAX_BYTES`], so a saturated store holds
    /// `TRACE_JOB_MAX_BYTES / TRACE_LINE_MAX_BYTES` records and every further push evicts one.
    /// Anything longer than that ratio would be a store state that cannot exist.
    #[test]
    fn a_saturated_store_reports_its_history_and_says_which_cap_cut_it() {
        let retained = (TRACE_JOB_MAX_BYTES / TRACE_LINE_MAX_BYTES) as u64;
        assert!(retained >= 2, "the ratio the fixture relies on: {retained}");
        let lines: Vec<TraceLine> = (0..retained)
            .map(|_| {
                line(
                    "git",
                    &["status"],
                    Some(0),
                    "x".repeat(TRACE_LINE_MAX_BYTES.saturating_sub(2)),
                )
            })
            .collect();
        // One push beyond a saturated store: the domain's own eviction test
        // (`a_job_cap_overflow_drops_the_oldest_and_keeps_the_newest`) pins that shape.
        let dto = answer(21, Some(evicted(lines, retained + 1)), true);
        assert_eq!(dto.commands_total, u32::try_from(retained + 1).unwrap());
        assert_eq!(dto.lines.len(), retained as usize);
        assert!(
            dto.lines_retention_capped,
            "one record was dropped before this call"
        );
        assert!(
            !dto.lines_truncated,
            "this message carried everything the store still had, so a refresh cannot help"
        );
        // The exact arithmetic the panel performs for its first visible row number.
        assert_eq!(dto.commands_total - dto.lines.len() as u32, 1);
        assert_eq!(wire(&dto)["commandsTotal"].as_u64(), Some(retained + 1));
        assert_eq!(wire(&dto)["linesRetentionCapped"], true);
    }

    /// The two shortfalls are independent facts, reported apart so the panel can offer the one
    /// action that changes each answer: a retention cut is a property of the job, a message cut
    /// is a property of this answer and a refresh may well fix it.
    ///
    /// The input is a projection input rather than a claim about a store state — see the
    /// sizing note on [`an_oversized_transcript_keeps_the_newest_contiguous_suffix_and_says_so`]
    /// for what a store can actually hand over. What this pins is that the projection carries
    /// the retention verdict through the bisection instead of overwriting it with its own.
    #[test]
    fn a_message_cut_does_not_overwrite_a_retention_cut() {
        let fat = "w".repeat(TRACE_LINE_MAX_BYTES - 2);
        let lines: Vec<TraceLine> = (0..8)
            .map(|index| line("git", &["log"], Some(0), format!("{index}:{fat}")))
            .collect();
        let pushed = lines.len() as u64 + 1;
        let dto = answer(22, Some(evicted(lines, pushed)), true);
        assert!(
            dto.lines_retention_capped,
            "the store's verdict survives the search"
        );
        assert!(dto.lines_truncated, "and the tail alone is over the budget");
        assert_eq!(dto.commands_total, u32::try_from(pushed).unwrap());
        assert!(
            dto.lines.len() < 8,
            "the answer kept {} of 8 fat lines, so nothing was cut",
            dto.lines.len()
        );
    }

    #[test]
    fn an_oversized_transcript_keeps_the_newest_contiguous_suffix_and_says_so() {
        // Eight lines sized to the domain's own per-line cap: 8 × `TRACE_LINE_MAX_BYTES` is
        // exactly `TRACE_WIRE_BUDGET_BYTES` of payload before any JSON syntax, so the answer
        // cannot fit and the projection must degrade by line count. `TRACE_LINE_MAX_BYTES - 2`
        // rather than the cap itself because the `"{index}:"` prefix is two bytes for every
        // index below 10: one byte over would make [`TraceLine::new`] truncate first, and then
        // this test would be measuring the domain cap instead of the message budget.
        let fat = "x".repeat(TRACE_LINE_MAX_BYTES - 2);
        let lines: Vec<TraceLine> = (0..8)
            .map(|index| line("git", &["log"], Some(0), format!("{index}:{fat}")))
            .collect();
        let dto = answer(11, Some(kept(lines)), true);
        let text = serde_json::to_string(&dto).unwrap();
        assert!(
            text.len() <= TRACE_WIRE_BUDGET_BYTES,
            "message is {} bytes, budget is {TRACE_WIRE_BUDGET_BYTES}",
            text.len()
        );
        assert!(dto.lines_truncated);
        assert_eq!(
            dto.commands_total, 8,
            "the header keeps counting the whole recorded trace"
        );
        assert!(
            !dto.lines_retention_capped,
            "the store gave this projection all eight"
        );
        assert!(
            !dto.lines.is_empty(),
            "a budget this far over must still carry the newest line"
        );
        assert_eq!(
            dto.lines.last().unwrap().output,
            format!("7:{fat}"),
            "the newest line is never the one that gets dropped"
        );
        // Contiguity in ascending order: a middle-cut transcript would read as the job going
        // quiet, which is a claim about the child process rather than about this message.
        let numbers: Vec<u32> = dto
            .lines
            .iter()
            .map(|row| {
                row.output
                    .split(':')
                    .next()
                    .unwrap()
                    .parse()
                    .expect("index prefix")
            })
            .collect();
        for pair in numbers.windows(2) {
            assert_eq!(
                pair[1],
                pair[0] + 1,
                "kept suffix must be contiguous: {numbers:?}"
            );
        }
    }

    #[test]
    fn truncation_never_silently_renumbers_the_header() {
        // Eight lines at the cap: 8 × 128 KiB is the message budget in payload alone, so the
        // JSON envelope by itself puts the answer over and something must be cut. Below eight
        // the answer fits and this test would assert nothing.
        let fat = "z".repeat(TRACE_LINE_MAX_BYTES);
        let lines: Vec<TraceLine> = (0..8)
            .map(|_| line("git", &["push"], Some(1), fat.clone()))
            .collect();
        let dto = answer(13, Some(kept(lines)), true);
        assert_eq!(dto.commands_total, 8);
        assert!(
            dto.lines.len() < 8,
            "body kept {}, so nothing was truncated",
            dto.lines.len()
        );
        assert_eq!(
            wire(&dto)["commandsTotal"].as_u64(),
            Some(8),
            "a truncated body must not feed the count"
        );
    }

    #[test]
    fn the_three_short_answers_stay_distinguishable() {
        let unknown = answer(0, None, false);
        let untraced = answer(0, None, true);
        let traced_empty = answer(0, Some(kept(Vec::new())), true);
        for dto in [&unknown, &untraced, &traced_empty] {
            assert!(dto.lines.is_empty());
            assert!(
                !dto.lines_truncated,
                "nothing to cut is not the same as something cut"
            );
            assert!(
                !dto.lines_retention_capped,
                "an empty trace cannot have been evicted from"
            );
            assert_eq!(dto.commands_total, 0);
        }
        assert!(unknown.unknown_job && !unknown.trace_available);
        assert!(!untraced.unknown_job && !untraced.trace_available);
        assert!(!traced_empty.unknown_job && traced_empty.trace_available);
        // Three different sentences, so three different payloads.
        assert_ne!(wire(&unknown), wire(&untraced));
        assert_ne!(wire(&untraced), wire(&traced_empty));
    }

    #[test]
    fn a_line_larger_than_the_whole_budget_degrades_without_panicking() {
        // Reachable only if the spec budget were cut below the domain's line cap, which the
        // first test pins. Written as an implication so it cannot fail today and cannot rot:
        // whatever the answer, it must fit and it must not claim completeness.
        let fat = "y".repeat(TRACE_WIRE_BUDGET_BYTES * 4);
        let dto = answer(
            12,
            Some(kept(vec![line("git", &["fsck"], Some(0), fat)])),
            true,
        );
        let text = serde_json::to_string(&dto).unwrap();
        assert!(
            text.len() <= TRACE_WIRE_BUDGET_BYTES,
            "message is {}",
            text.len()
        );
        if dto.lines.is_empty() {
            assert!(dto.lines_truncated, "an empty answer must say why");
            assert_eq!(dto.commands_total, 1);
        }
    }
}
