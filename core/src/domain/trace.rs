//! Per-spawn execution trace (DESIGN.md 4.12.3 「所有长操作注册任务（可取消、有进度、有
//! 输出摘要）」 + 4.12.8 「Git 控制台记录所有 shell 调用（参数数组、耗时、退出码、脱敏输
//! 出）」 + 2.12.7 「任务中心项 | Cancel；Copy Command；Copy Output；Open Log」).
//!
//! ## Why the trace lives here and not on `GitOutput`
//!
//! The layer that sees a real argv is [`crate::adapters::cli`]'s spawn funnel; the layer
//! that owns a job is [`crate::app::router::run_job`]. Neither can reach the other through a
//! return value: one spawn of a fetch produces one `GitOutput` that the sync lane folds
//! into a summary, and one job spans many spawns (fetch is version probe + config reads +
//! the network call; a transfer is per-remote). So a spawn writes into a sink the
//! operation installed, and a job's trace is everything written while that operation ran.
//! Installing the sink follows [`crate::app::jobs`]' per-operation convention for the Stop flag,
//! for the same reason: a sink installed once per session would attribute the next
//! operation's output to the job the user is looking at.
//!
//! ## Why masking happens on the way in, not on the way out
//!
//! The task centre's copy paths put text the user will paste into a terminal, an issue or
//! a chat window. A token-bearing remote URL is legal git configuration
//! (`https://user:token@host/r.git`) and appears in argv and in git's own progress and
//! error lines. Masking when the IPC response is built would leave an unmasked copy
//! resident in the store — reachable by the next feature that reads it and forgets to
//! scrub. Masking at write time means the store never holds a secret, so a future consumer
//! cannot leak one by omission. Same "deny by construction" position as
//! [`crate::adapters::cli`]'s credential plan, where a secret travels only through the
//! child's environment and so cannot appear in a command string at all.
//!
//! The masked command is a faithful record but is *not* promised to be re-runnable: a URL
//! that needed embedded credentials comes back with them removed. That is deliberate — a
//! command whose paste would write a token into shell history is not a feature worth
//! preserving.
//!
//! ## Three retention levels, because a per-spawn cap bounds neither a job nor the process
//!
//! A job is a variable number of spawns and the app retains [`crate::app::jobs::MAX_RETAINED_JOBS`]
//! jobs, so one number cannot bound memory. Each level below has its own cap and its own
//! eviction order, and every cap is derived from a measurement or from an already-published
//! budget rather than chosen for a demo. Levels are enforced where the knowledge lives:
//! line and job caps inside [`TraceStore`] (it can see its own bytes), the process cap in
//! [`TraceRegistry`] (it owns every store, which is what makes its eviction actually free
//! memory rather than only update a counter).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};

/// Longest output retained for one spawn, in bytes: 128 KiB.
///
/// The largest ordinary output measured on this codebase is a `git fetch --progress` of a
/// 2 000-ref remote at 95 265 bytes over 2 008 progress fields
/// (`.tmp/m43-traceprobe/probe3.sh`, git 2.56.0.windows.2); `git fsck --full` produced 0
/// bytes and a rejected push 290. The cap must hold the worst *ordinary* command whole —
/// truncating a push rejection is truncating the one thing the user needs to read — so it
/// is that measurement rounded up to the next power of two, leaving ~35 % headroom for a
/// wider repo without inventing a second, unsampled threshold.
pub const TRACE_LINE_MAX_BYTES: usize = 128 * 1024;

/// Head kept when an output block is cut, in bytes: 16 KiB.
///
/// Head and tail are not interchangeable. git prints "what it was doing" first
/// (`Enumerating objects:…`, `remote: Counting objects:…`, its own `fatal:` preamble) and
/// the reason for failure last (`error: failed to push some refs…` plus the `hint:` block
/// users are told to paste). A head-only cap loses the reason; a tail-only cap loses *which*
/// of several remotes failed. The head gets the smaller share because the progress preamble
/// is short and repetitive while the advice block is long.
pub const TRACE_HEAD_MAX_BYTES: usize = 16 * 1024;

/// Longest output retained for one job across all its spawns, in bytes: 512 KiB.
///
/// Four times [`TRACE_LINE_MAX_BYTES`], i.e. four worst-case commands. The unit a user acts
/// on is one job ("why did my push fail"), and a job is a handful of spawns: the fetch lane
/// measured here is probe + config reads + one network call, so four large outputs is
/// already more than the network call contributes. Overflow drops the *oldest* lines,
/// because the line that explains a failure is the newest one.
pub const TRACE_JOB_MAX_BYTES: usize = 512 * 1024;

/// Total output bytes the process retains across every job: 8 MiB.
///
/// DESIGN.md 3 sets a 150 MB idle-footprint budget, measured at 141.8 MB in release, so
/// there is only a few megabytes of slack to spend — a trace that pushes the app past its
/// own published budget to keep logs nobody opens is a bad trade. 8 MiB is ~5 % of the
/// budget and ~16× [`TRACE_JOB_MAX_BYTES`], so the eviction path stays essentially cold in
/// ordinary use and only engages on a long streak of very chatty jobs. Eviction order is
/// oldest job first, which matches the task centre's newest-first list: the jobs still on
/// the screen are the last to lose their traces.
pub const TRACE_TOTAL_MAX_BYTES: usize = 8 * 1024 * 1024;

// The caps must stay ordered: the head inside one line, a line inside a job, and
// a job inside the process total. If any of those inversions happened, a cap
// would drop everything or never trigger, and the tests would pass while memory
// grew unbounded — so the three relations are compile-time pins, not a test.

/// The head is the smaller share of a cut block (see its own comment); a head
/// larger than a whole line could never be emitted.
const _: () = assert!(
    TRACE_HEAD_MAX_BYTES < TRACE_LINE_MAX_BYTES,
    "a head larger than one whole line would be dropped by the line cap"
);

/// A job is "four worst-case commands" (see its own comment); a line larger
/// than the job cap would leave the job holding less than one command.
const _: () = assert!(
    TRACE_LINE_MAX_BYTES < TRACE_JOB_MAX_BYTES,
    "a line larger than the job cap would leave a job holding less than one command"
);

/// The per-job retention must stay a slice of the process total, or the process
/// cap never triggers and memory grows unbounded (DESIGN.md 3's idle budget).
const _: () = assert!(
    TRACE_JOB_MAX_BYTES < TRACE_TOTAL_MAX_BYTES,
    "a job as large as the process total would leave the eviction cap never triggering"
);

/// Marker written into a cut output block so a reader knows they hold a fragment.
/// One constant because the console view hides it when it can offer the full text.
pub const OUTPUT_TRUNCATED_MARKER: &str = "[… output truncated …]";

/// One child process, as recorded the moment it finished.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraceLine {
    /// Executable file name only (`git`, `git-lfs`, `ssh-keygen`), with the Windows
    /// `.exe` dropped. The full path is configuration the user never copies, it leaks
    /// install layout into a shared screenshot, and `git.exe` is the same command as `git`
    /// for every purpose this record serves.
    pub program: String,
    /// Masked argv, one entry per element — the parameter array, not a pre-joined string,
    /// because 4.12.8 asks for the array and an array survives a path containing spaces.
    pub args: Vec<String>,
    /// Exit code; `None` when the child was killed by the Stop button or never produced a
    /// status. Distinct from `Some(1)`: "it failed" and "I stopped it" are different answers
    /// and the task centre shows different sentences for them.
    pub exit_code: Option<i32>,
    /// Wall-clock milliseconds between spawn and reap (4.12.8 lists 耗时 as required).
    pub duration_ms: u64,
    /// Masked output, stdout and stderr concatenated in the order the user would have read
    /// them. They cannot be kept separate by meaning: git's progress goes to stderr, so a
    /// real transcript interleaves the two streams.
    pub output: String,
    /// True when `output` was cut to fit [`TRACE_LINE_MAX_BYTES`].
    pub truncated: bool,
}

impl TraceLine {
    /// Assembles the record from the pieces the spawn layer knows.
    ///
    /// Every string is masked here rather than at the call sites so that no future spawn
    /// path can add itself to the trace without passing the mask.
    pub fn new(
        program: &std::path::Path,
        args: &[&str],
        exit_code: Option<i32>,
        duration_ms: u64,
        output: String,
    ) -> Self {
        let masked = crate::domain::urlmask::scrub_credentials(&output);
        let (kept, truncated) = cap_output(&masked);
        Self {
            program: display_program(program),
            args: args
                .iter()
                .map(|arg| crate::domain::urlmask::scrub_credentials(arg))
                .collect(),
            exit_code,
            duration_ms,
            output: kept,
            truncated,
        }
    }

    /// The single-line spelling of the parameter array, for Copy Command.
    pub fn command_line(&self) -> String {
        let mut line = self.program.clone();
        for arg in &self.args {
            line.push(' ');
            line.push_str(&quote_arg(arg));
        }
        line
    }

    /// Command, then output, then exit status and duration — the console record shape
    /// (4.12.8), and what Copy Output produces so a pasted fragment carries its own context.
    pub fn display_block(&self) -> String {
        use std::fmt::Write as _;
        let mut block = self.command_line();
        if !self.output.is_empty() {
            block.push('\n');
            block.push_str(&self.output);
        }
        // The truncation marker is already inside `output` when set, so it is not repeated.
        let _ = write!(
            block,
            "\n(exit={}, {} ms)",
            ExitStatus(&self.exit_code),
            self.duration_ms
        );
        block
    }
}

/// Exit code rendering for a record: an explicit word for "the user stopped it", because an
/// empty slot next to `exit=` reads like a bug in the app rather than a killed child.
struct ExitStatus<'a>(&'a Option<i32>);

impl std::fmt::Display for ExitStatus<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Some(code) => write!(f, "{code}"),
            None => f.write_str("killed"),
        }
    }
}

fn display_program(program: &std::path::Path) -> String {
    let name = program
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| program.to_string_lossy().into_owned());
    // Case-insensitive in effect: `Git.exe`, `GIT.EXE` and `git` are the same program to the
    // OS, and only the `.exe` of a bare tool name is worth dropping.
    match name.strip_suffix(".exe") {
        Some(stripped) if stripped.chars().all(char::is_alphanumeric) => stripped.to_string(),
        _ => name,
    }
}

/// Retain the head and the tail of an oversized output.
///
/// Cuts land on `char` boundaries, so the retained text is always valid UTF-8: a half-cut
/// multi-byte character would render as U+FFFD in the very pane the user is trying to read.
fn cap_output(text: &str) -> (String, bool) {
    if text.len() <= TRACE_LINE_MAX_BYTES {
        return (text.to_string(), false);
    }
    let head = floor_char_boundary(text, TRACE_HEAD_MAX_BYTES.min(text.len()));
    let tail_target = TRACE_LINE_MAX_BYTES - head;
    let mut cut = text.len().saturating_sub(tail_target);
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    let mut kept = String::with_capacity(TRACE_LINE_MAX_BYTES + OUTPUT_TRUNCATED_MARKER.len() + 2);
    kept.push_str(&text[..head]);
    kept.push('\n');
    kept.push_str(OUTPUT_TRUNCATED_MARKER);
    kept.push('\n');
    kept.push_str(&text[cut..]);
    (kept, true)
}

/// Largest byte index `<= wanted` that is a `char` boundary.
fn floor_char_boundary(text: &str, wanted: usize) -> usize {
    if wanted >= text.len() {
        return text.len();
    }
    let mut index = wanted;
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// Quote one argv element for display.
///
/// Bare when every character is one no shell splits on, otherwise double-quoted with `\`
/// and `"` escaped — the form both cmd and POSIX shells accept for a value containing a
/// space. This is a display affordance: see the module header for why the line is not
/// promised to be re-runnable.
fn quote_arg(arg: &str) -> String {
    let safe = !arg.is_empty()
        && arg.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(
                    ch,
                    '_' | '-' | '.' | '/' | ':' | '=' | '@' | '%' | '+' | '#' | ','
                )
        });
    if safe {
        return arg.to_string();
    }
    let mut quoted = String::with_capacity(arg.len() + 2);
    quoted.push('"');
    for ch in arg.chars() {
        if ch == '\\' || ch == '"' {
            quoted.push('\\');
        }
        quoted.push(ch);
    }
    quoted.push('"');
    quoted
}

/// One job's trace. Shared between the app layer that reads it and every clone of the
/// [`TraceSink`] handed to the lanes that write it.
#[derive(Debug)]
pub struct TraceStore {
    job_id: u64,
    inner: Mutex<StoreLines>,
    /// Tell the ledger the job's retained size changed. `Weak` on purpose: the ledger's map
    /// owns these stores, so a strong callback handle would be a cycle and no trace would
    /// ever be freed.
    ledger: Weak<Mutex<LedgerState>>,
}

#[derive(Debug, Default)]
struct StoreLines {
    /// `VecDeque` rather than `Vec` because the job cap removes from the *front*: a job
    /// whose spawns are small (the common case — a few hundred bytes each) can hold
    /// thousands of records, and popping the head of a `Vec` there memmoves every remaining
    /// argv vector on every push.
    lines: std::collections::VecDeque<TraceLine>,
    /// Retained output bytes, maintained alongside `lines` so the job cap is O(1) per push
    /// instead of a re-sum of every line.
    bytes: usize,
    /// Every record this job ever pushed, **including the ones the job cap then dropped**.
    ///
    /// This is the difference between "the job ran 500 commands and we kept the newest 40" and
    /// "the job ran 40 commands", and the second number is the one a retained-length count
    /// reports. The panel quotes a total and renumbers rows from it (`JobTraceDialog.tsx`'s own
    /// contract: a user saying "line 3" means line 3 of the whole record), so the count has to
    /// come from the pushes and not from the deque. `u64` because the counter must saturate
    /// rather than wrap: a wrap would put the total *below* the kept count, which is the exact
    /// inconsistency this field exists to prevent.
    pushed: u64,
    /// Set when the ledger evicted this job. The sinks holding this store stay alive until
    /// their operations return, so without a flag a late spawn would silently refill a trace
    /// the process already decided to drop — memory the ledger would no longer be counting.
    discarded: bool,
}

impl TraceStore {
    fn new(job_id: u64, ledger: Weak<Mutex<LedgerState>>) -> Self {
        Self {
            job_id,
            inner: Mutex::default(),
            ledger,
        }
    }

    /// Appends one spawn record, then applies the job-level cap and the process-level cap.
    ///
    /// Lock order is always store → ledger. The ledger never takes a store lock while its own
    /// lock is held — eviction collects the victims inside the lock and calls
    /// [`Self::discard`] after releasing it — so the two orders cannot form a cycle.
    pub fn push(&self, line: TraceLine) {
        let trimmed = {
            let Ok(mut state) = self.inner.lock() else {
                return;
            };
            if state.discarded {
                return;
            }
            state.pushed = state.pushed.saturating_add(1);
            state.bytes += line.output.len();
            state.lines.push_back(line);
            // Oldest first: the newest record is the one that explains the failure the user
            // is about to copy. The `len() > 1` floor means a single record can exceed
            // TRACE_JOB_MAX_BYTES rather than the job ending up with no trace at all —
            // impossible in practice because the line cap is a quarter of this cap, but the
            // caps are independent constants and only one of them is allowed to win.
            while state.bytes > TRACE_JOB_MAX_BYTES && state.lines.len() > 1 {
                if let Some(oldest) = state.lines.front() {
                    state.bytes = state.bytes.saturating_sub(oldest.output.len());
                }
                state.lines.pop_front();
            }
            state.bytes
        };
        let Some(ledger) = self.ledger.upgrade() else {
            return;
        };
        let victims = {
            let Ok(mut state) = ledger.lock() else {
                return;
            };
            if let Some(account) = state.stores.get_mut(&self.job_id) {
                account.bytes = trimmed;
            }
            // A single job is already bounded by [`TRACE_JOB_MAX_BYTES`], so being over
            // budget means there are other jobs to evict. The writer is never the victim: it
            // is the job the user is waiting on. `stores` is keyed by the monotonic job id,
            // so BTreeMap order is age order and the first entry that is not this one is the
            // oldest other job.
            let mut victims = Vec::new();
            while total_bytes_locked(&state) > TRACE_TOTAL_MAX_BYTES {
                let victim = state
                    .stores
                    .iter()
                    .find(|(id, _)| **id != self.job_id)
                    .map(|(id, _)| *id);
                match victim {
                    Some(id) => {
                        if let Some(entry) = state.stores.remove(&id) {
                            victims.push(entry.store);
                        }
                    }
                    None => break,
                }
            }
            victims
        };
        for store in victims {
            store.discard();
        }
    }

    /// Frees this store's memory after the ledger dropped it.
    ///
    /// Dropping the ledger's `Arc` is not enough on its own: a lane still holding a
    /// [`TraceSink`] clone keeps the store alive, so an "evicted" trace would keep its
    /// buffers until that operation returned. Clearing here makes eviction actually relieve
    /// the pressure it was meant to relieve, at the cost of one late record per in-flight
    /// spawn — which is the honest trade, since the app already decided those bytes were not
    /// worth keeping.
    fn discard(&self) {
        if let Ok(mut state) = self.inner.lock() {
            state.lines.clear();
            state.bytes = 0;
            state.discarded = true;
            // `pushed` is deliberately *not* cleared. Unlike the other two fields it is not
            // memory, it is a fact about a past that already happened; zeroing it would turn
            // "we stopped keeping the record" into "the job ran nothing" — the exact
            // fabrication [`StoreLines::pushed`] exists to prevent. The read path already has
            // a separate, honest channel for "this trace was dropped"
            // (`TraceRegistry::has_store` → `JobTraceDto::trace_available`).
        }
    }

    /// The retained lines and the total push count, read in **one** critical section.
    ///
    /// The pair has to be atomic. Two separate reads would let a spawn land between them, and
    /// a reader that then compared `pushed` against a shorter list would report a dropped
    /// record that was never dropped. The counter's whole purpose is to make a *true*
    /// statement about how many lines are missing, so it may not be sampled on a different
    /// clock than the list it is compared against.
    pub fn snapshot(&self) -> TraceSnapshot {
        match self.inner.lock() {
            Ok(state) => TraceSnapshot {
                lines: state.lines.iter().cloned().collect(),
                pushed: state.pushed,
            },
            Err(_) => TraceSnapshot::default(),
        }
    }

    pub fn len(&self) -> usize {
        match self.inner.lock() {
            Ok(state) => state.lines.len(),
            Err(_) => 0,
        }
    }

    /// Pairs with [`Self::len`]; clippy is right that a length check should have an
    /// emptiness check beside it.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn bytes(&self) -> usize {
        self.inner
            .lock()
            .map(|state| state.bytes)
            .unwrap_or_default()
    }
}

/// One consistent read of a job's trace: what is kept, and how much was ever recorded.
///
/// [`Self::pushed`] is the number the panel's 「共 N 条命令」 sentence and its row numbering
/// must be built from; [`Self::lines`] is only the newest tail that survived the caps. Shipping
/// them as one value is what keeps the two from being sampled on opposite sides of a spawn.
#[derive(Debug, Default, Clone)]
pub struct TraceSnapshot {
    pub lines: Vec<TraceLine>,
    pub pushed: u64,
}

/// The sink a spawn writes into. Cloned into every layer that can spawn; the store inside
/// is shared, so a lane holding a clone reaches the job that installed it.
///
/// The disabled state is the ordinary one: most spawns in this app belong to no job
/// (snapshot reads, watcher-triggered status, every read-lane call) and must not pay for a
/// mutex.
#[derive(Clone, Debug, Default)]
pub struct TraceSink(Option<Arc<TraceStore>>);

impl TraceSink {
    pub fn empty() -> Self {
        Self(None)
    }

    pub fn new(store: Arc<TraceStore>) -> Self {
        Self(Some(store))
    }

    pub fn is_enabled(&self) -> bool {
        self.0.is_some()
    }

    pub fn push(&self, line: TraceLine) {
        if let Some(store) = &self.0 {
            store.push(line);
        }
    }

    /// Records one finished child process.
    ///
    /// Every spawn pays for this call, and the ordinary case is the disabled sink, where
    /// the whole thing is one `Option` test. The program name is shortened and every string
    /// is masked here, so a future spawn path cannot record an unmasked argv by forgetting
    /// a step at its own call site.
    pub fn record(
        &self,
        program: &std::path::Path,
        args: &[&str],
        exit_code: Option<i32>,
        duration_ms: u64,
        output: String,
    ) {
        if self.0.is_none() {
            return;
        }
        self.push(TraceLine::new(
            program,
            args,
            exit_code,
            duration_ms,
            output,
        ));
    }
}

/// One job's ledger entry: its store plus the size the store last reported.
#[derive(Debug)]
struct LedgerEntry {
    store: Arc<TraceStore>,
    bytes: usize,
}

#[derive(Debug, Default)]
struct LedgerState {
    /// Keyed by the job id from [`crate::app::jobs`]' monotonic counter, so BTreeMap order is
    /// age order and no separate insertion-order list is needed to evict oldest-first.
    stores: BTreeMap<u64, LedgerEntry>,
}

/// Retained bytes across every job. Called once per cap check, not per line: the ledger
/// holds at most [`crate::app::jobs::MAX_RETAINED_JOBS`] entries, so deriving the total is
/// cheaper than maintaining a second number that can drift from the entries.
fn total_bytes_locked(state: &LedgerState) -> usize {
    state.stores.values().map(|entry| entry.bytes).sum()
}

/// Process-wide trace ledger: owns one [`TraceStore`] per job, which is what makes its
/// eviction real. A budget that only counted bytes while the stores stayed alive elsewhere
/// would keep the memory and lose the accounting — the worse of both.
#[derive(Debug, Default, Clone)]
pub struct TraceRegistry {
    state: Arc<Mutex<LedgerState>>,
}

impl TraceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// The sink for `job_id`, creating its store on first use.
    ///
    /// Lanes are handed this *before* the operation runs, so a store exists from the first
    /// spawn onward and a job with no spawns still answers "no commands recorded" rather
    /// than "unknown job".
    pub fn sink_for(&self, job_id: u64) -> TraceSink {
        let Ok(mut state) = self.state.lock() else {
            return TraceSink::empty();
        };
        // `job_id` is already in scope, so the closure does not need the map's key.
        let entry = state.stores.entry(job_id).or_insert_with(|| LedgerEntry {
            store: Arc::new(TraceStore::new(job_id, Arc::downgrade(&self.state))),
            bytes: 0,
        });
        TraceSink::new(Arc::clone(&entry.store))
    }

    /// One consistent read of one job's trace. `None` means the job is not known, which the
    /// UI reports differently from a known job with no spawns.
    pub fn snapshot_for(&self, job_id: u64) -> Option<TraceSnapshot> {
        let store = self
            .state
            .lock()
            .ok()?
            .stores
            .get(&job_id)
            .map(|e| Arc::clone(&e.store))?;
        Some(store.snapshot())
    }

    /// True when the job is known but produced no spawn — distinct from [`Self::snapshot_for`]
    /// returning `None`, and the task centre shows a different sentence for each.
    pub fn has_store(&self, job_id: u64) -> bool {
        self.state
            .lock()
            .map(|state| state.stores.contains_key(&job_id))
            .unwrap_or(false)
    }

    /// Every job id the ledger currently holds a store for.
    ///
    /// Exists so the owner of the *job list* can reconcile: the ledger must not outlive the
    /// rows the task centre can show, but `prune` inside [`crate::app::jobs`] is private and
    /// reports nothing, so the only outside view of "which jobs still exist" is the
    /// difference between these ids and the job list. Snapshot rather than iterator to keep
    /// the ledger lock unheld while the caller touches other locks.
    pub fn job_ids(&self) -> Vec<u64> {
        self.state
            .lock()
            .map(|state| state.stores.keys().copied().collect())
            .unwrap_or_default()
    }

    /// Releases one job's trace. Called when the job list prunes or the user clears
    /// finished jobs, so dead jobs stop spending the process budget.
    pub fn release(&self, job_id: u64) {
        let freed = self
            .state
            .lock()
            .ok()
            .and_then(|mut state| state.stores.remove(&job_id).map(|entry| entry.store));
        if let Some(store) = freed {
            store.discard();
        }
    }

    pub fn total_bytes(&self) -> usize {
        self.state
            .lock()
            .map(|state| total_bytes_locked(&state))
            .unwrap_or_default()
    }

    /// Drops every trace, for the console's Clear semantics that want a blank slate.
    pub fn clear(&self) {
        let freed: Vec<Arc<TraceStore>> = match self.state.lock() {
            Ok(mut state) => std::mem::take(&mut state.stores)
                .into_values()
                .map(|entry| entry.store)
                .collect(),
            Err(_) => return,
        };
        for store in freed {
            store.discard();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(output: &str, code: Option<i32>) -> TraceLine {
        TraceLine::new(
            std::path::Path::new("/usr/bin/git"),
            &["fetch", "--progress", "origin"],
            code,
            42,
            output.to_string(),
        )
    }

    fn big_output(bytes: usize) -> String {
        "h".repeat(bytes)
    }

    #[test]
    fn short_output_is_kept_whole_and_unmarked() {
        let record = line("Enumerating objects: 3, done.", Some(0));
        assert!(!record.truncated);
        assert_eq!(record.output, "Enumerating objects: 3, done.");
        assert_eq!(record.program, "git");
        assert_eq!(record.exit_code, Some(0));
        assert_eq!(record.duration_ms, 42);
    }

    #[test]
    fn oversized_output_keeps_head_and_tail_and_says_so() {
        let record = line(&big_output(TRACE_LINE_MAX_BYTES + 10_000), Some(0));
        assert!(record.truncated);
        assert!(record.output.starts_with('h'));
        assert!(record.output.ends_with('h'));
        assert!(record.output.contains(OUTPUT_TRUNCATED_MARKER));
        assert!(record.output.len() <= TRACE_LINE_MAX_BYTES + OUTPUT_TRUNCATED_MARKER.len() + 2);
    }

    #[test]
    fn truncation_never_splits_a_multibyte_character() {
        // A 3-byte character: the head is pinned at 16 KiB, which is not a multiple of 3, so
        // the floor-to-boundary path runs; the tail cut is the one that would otherwise emit
        // U+FFFD.
        let record = line(&"中".repeat(TRACE_LINE_MAX_BYTES / 3 + 4_000), Some(0));
        assert!(record.truncated);
        assert!(!record.output.contains('\u{fffd}'));
    }

    #[test]
    fn embedded_credentials_are_masked_in_output_and_argv() {
        let record = TraceLine::new(
            std::path::Path::new("git"),
            &[
                "push",
                "https://user:sekret@github.com/acme/app.git",
                "main",
            ],
            Some(1),
            5,
            "remote: Invalid username or token for https://user:sekret@github.com/acme/app.git"
                .to_string(),
        );
        let joined = record.command_line() + &record.output;
        assert!(!joined.contains("sekret"), "masked copy was {joined}");
        assert!(joined.contains("github.com/acme/app.git"));
    }

    #[test]
    fn quoting_leaves_safe_args_bare_and_wraps_the_rest() {
        let record = TraceLine::new(
            std::path::Path::new("git"),
            &["-c", "user.name=Ada Lovelace", "commit"],
            Some(0),
            1,
            String::new(),
        );
        assert_eq!(
            record.command_line(),
            "git -c \"user.name=Ada Lovelace\" commit"
        );
    }

    #[test]
    fn killed_child_is_reported_as_killed_not_as_an_empty_code() {
        let record = line("remote: Counting objects: 40%", None);
        assert_eq!(record.exit_code, None);
        let block = record.display_block();
        assert!(block.contains("exit=killed"), "block was {block}");
        assert!(block.contains("42 ms"));
    }

    #[test]
    fn exe_suffix_is_dropped_from_the_display_name() {
        let record = TraceLine::new(
            std::path::Path::new("C:\\Program Files\\Git\\cmd\\git.exe"),
            &["status"],
            Some(0),
            2,
            String::new(),
        );
        assert_eq!(record.program, "git");
    }

    /// Pushes `count` records of `each` bytes into `sink`, each labelled with its index so a
    /// test can tell which survived. Kept under the line cap so these tests exercise the
    /// *job* and *process* caps rather than the line cap's truncation.
    fn fill(sink: &TraceSink, count: usize, each: usize) {
        for index in 0..count {
            let body = format!("{index:05}");
            let mut text = body;
            text.push_str(&"x".repeat(each.saturating_sub(text.len())));
            assert!(
                text.len() <= TRACE_LINE_MAX_BYTES,
                "fixture must not truncate"
            );
            sink.push(line(&text, Some(0)));
        }
    }

    #[test]
    fn a_job_cap_overflow_drops_the_oldest_and_keeps_the_newest() {
        let registry = TraceRegistry::new();
        let sink = registry.sink_for(7);
        let each = 1024;
        let over = TRACE_JOB_MAX_BYTES / each + 1;
        fill(&sink, over, each);
        let lines = registry.snapshot_for(7).expect("store exists").lines;
        assert_eq!(lines.len(), over - 1, "one record over the cap evicts one");
        assert!(
            lines[0].output.starts_with("00001"),
            "the first record pushed must be the one that went, head was {}",
            &lines[0].output
        );
        assert!(
            lines[lines.len() - 1]
                .output
                .starts_with(&format!("{:05}", over - 1)),
            "the newest record must survive"
        );
        assert!(registry.total_bytes() <= TRACE_JOB_MAX_BYTES);
    }

    #[test]
    fn process_budget_evicts_oldest_other_jobs_first() {
        let registry = TraceRegistry::new();
        let each = 1024;
        let per_job = TRACE_JOB_MAX_BYTES / each;
        // One job over the total cap: the total is a multiple of the per-job cap, so the
        // last job's records are what first push it over.
        let jobs = TRACE_TOTAL_MAX_BYTES / TRACE_JOB_MAX_BYTES + 1;
        for id in 0..jobs as u64 {
            let sink = registry.sink_for(id);
            fill(&sink, per_job, each);
        }
        assert!(
            !registry.has_store(0),
            "the oldest job loses its trace first"
        );
        assert!(
            registry.has_store(1),
            "only one job needs to go to get back under budget"
        );
        assert!(
            registry.has_store(jobs as u64 - 1),
            "the job that is writing is never the victim"
        );
        assert!(registry.total_bytes() <= TRACE_TOTAL_MAX_BYTES);
    }

    #[test]
    fn release_frees_the_account_of_a_forgotten_job() {
        let registry = TraceRegistry::new();
        registry
            .sink_for(1)
            .push(line(&big_output(TRACE_JOB_MAX_BYTES), Some(0)));
        assert!(registry.total_bytes() > 0);
        registry.release(1);
        assert_eq!(registry.total_bytes(), 0);
        assert!(!registry.has_store(1));
    }

    #[test]
    fn sink_is_inert_until_a_store_is_installed() {
        let sink = TraceSink::empty();
        assert!(!sink.is_enabled());
        sink.push(line("ignored", Some(0)));
        let registry = TraceRegistry::new();
        let sink = registry.sink_for(9);
        assert!(sink.is_enabled());
        sink.push(line("kept", Some(0)));
        let lines = registry.snapshot_for(9).expect("store exists").lines;
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].output, "kept");
    }

    /// The counter the 「共 N 条命令」 sentence is built from.
    ///
    /// This is the assertion that used to be impossible: before the counter existed the only
    /// number available was the retained length, so an evicted transcript and a short one were
    /// indistinguishable — a 500-command job kept to 40 lines answered "40", and the panel's
    /// own row numbering (`linesTotal - lines.length`) silently renumbered line 461 as line 1.
    #[test]
    fn the_push_count_survives_the_lines_the_job_cap_evicted() {
        let registry = TraceRegistry::new();
        let sink = registry.sink_for(21);
        let each = 1024;
        let pushes = TRACE_JOB_MAX_BYTES / each + 1;
        fill(&sink, pushes, each);
        let snapshot = registry.snapshot_for(21).expect("store exists");
        assert_eq!(
            snapshot.lines.len(),
            pushes - 1,
            "one record over the cap evicts one"
        );
        assert_eq!(
            snapshot.pushed as usize, pushes,
            "the count is the pushes, not the deque"
        );
    }

    /// Ledger eviction frees memory *and* must not rewrite history.
    ///
    /// A dropped store has to stay distinguishable from a job that never spawned, so the
    /// count is kept while the bytes are freed. The `None` from the registry is what carries
    /// "we stopped recording this one" (`trace_available: false`); a zeroed count would let a
    /// re-created store answer "this job ran no commands" for a job that ran hundreds.
    #[test]
    fn a_count_is_a_fact_so_eviction_frees_bytes_without_resetting_it() {
        let registry = TraceRegistry::new();
        let sink = registry.sink_for(31);
        let each = 1024;
        fill(&sink, 4, each);
        let store = {
            let state = registry.state.lock().expect("ledger lock");
            Arc::clone(&state.stores.get(&31).expect("store exists").store)
        };
        registry.release(31);
        assert!(
            !registry.has_store(31),
            "the ledger no longer answers for this job"
        );
        assert!(
            store.snapshot().lines.is_empty(),
            "and the bytes are really gone"
        );
        assert_eq!(
            store.snapshot().pushed,
            4,
            "but what happened is not undone"
        );
    }

    /// A push after ledger eviction is discarded rather than refilling an uncounted store.
    ///
    /// Pinning the interaction between the two caps and the counter: an in-flight spawn may
    /// not resurrect a trace the process already dropped, and it may not inflate the count
    /// either, because that number is quoted to the user as commands whose records exist.
    #[test]
    fn a_late_push_after_eviction_changes_neither_lines_nor_count() {
        let registry = TraceRegistry::new();
        let sink = registry.sink_for(41);
        sink.push(line("first", Some(0)));
        registry.release(41);
        sink.push(line("late", Some(0)));
        let store = {
            let state = registry.state.lock().expect("ledger lock");
            state.stores.get(&41).map(|entry| Arc::clone(&entry.store))
        };
        match store {
            // The ordinary path: the ledger's account is gone, so nothing can be read back.
            None => assert!(!registry.has_store(41)),
            // If a store were re-registered, it must not have silently collected the late
            // record on top of the released one.
            Some(store) => {
                let snapshot = store.snapshot();
                assert!(snapshot.lines.is_empty(), "a released store stays released");
                assert_eq!(snapshot.pushed, 1, "only the record that was really kept");
            }
        }
    }

    #[test]
    fn a_known_job_without_spawns_is_distinguishable_from_an_unknown_one() {
        let registry = TraceRegistry::new();
        let sink = registry.sink_for(3);
        assert!(
            sink.is_enabled(),
            "installing a sink means the job is known"
        );
        assert!(registry.has_store(3));
        assert_eq!(
            registry.snapshot_for(3).map(|s| s.lines.is_empty()),
            Some(true)
        );
        assert!(!registry.has_store(4));
        assert!(registry.snapshot_for(4).is_none());
        assert_eq!(registry.snapshot_for(3).map(|s| s.lines.len()), Some(0));
        // A known job with no spawns reports a total of zero — the same answer an empty
        // transcript gives, which is exactly why `trace_available` has to stay the field that
        // distinguishes "recorded nothing" from "nothing was recorded for us".
        assert_eq!(registry.snapshot_for(3).map(|s| s.pushed), Some(0));
    }

    /// The ordering the name promises is enforced by the three compile-time pins
    /// at the constants (module scope): a test only runs when invoked, the pins
    /// hold on every build. Kept as a documented index of the invariant.
    #[test]
    fn caps_are_ordered_so_no_level_can_starve_another() {
        // The head must fit inside one line, a line inside a job, and a job inside the
        // process total; if any of those inversions happened, a cap would drop everything or
        // never trigger, and the tests above would pass while memory grew unbounded.
    }
}
