//! The request correlation id and the one place a command record is produced.
//!
//! DESIGN.md 4.12.4 promises 「统一信封 `{ requestId, command: { type, payload } }」. The
//! envelope's *command* half is what [`git_core::api::RepoCommand`] already is; the id half
//! is this file. Its whole job is the support conversation: the user reads a 「诊断编号」
//! out of the failure dialog, pastes it into an email, and one grep of `request_id=` finds
//! the line that recorded the failure. Three consequences shape everything below.
//!
//! # Why a [`CommandArg`] implementation rather than an `Option<String>` argument
//!
//! The id arrives over the boundary from a webview, so it has to be checked somewhere, and
//! a check written at every call site is a check that eventually gets forgotten at the
//! sixty-fourth. Tauri's blanket `impl<T: Deserialize> CommandArg` is the framework's own
//! per-argument hook, and this type opts out of it by not implementing `Deserialize` —
//! which is legal (tauri 2.13.0 `ipc/command.rs` lists the blanket impl as one among
//! several provided impls) — so the vetting exists exactly once, in [`CommandArg::from_command`].
//! A handler that declares `request_id: RequestId` cannot skip it, cannot get a raw string
//! past it, and does not need a doc comment reminding the next author to validate.
//!
//! # Why the reply does not carry the id back
//!
//! `tauri::ipc::Response` has no public header a handler could set, and there is no
//! inbound or outbound IPC hook in 2.13.0 that could add one centrally (`on_api_request`
//! exists for the JS side only, and the Rust side's `message_handler` is not configurable).
//! The id is therefore one-way: the webview minted it, so the webview keeps its own copy
//! and is the only thing that can show it in the failure dialog. That is why
//! [`git_core::api::ApiError`] has no id field — a correlation id inside an *error
//! contract* would put a transport detail in front of the code that handles failures, and
//! the same string is already available where it is actually useful.
//!
//! # Why the clock stops where it does
//!
//! [`timed`] measures the command, not the delivery: the dispatch lane stops its clock
//! before framing for the same reason (see `repo_dispatch`), and a field named
//! `duration_ms` has to mean one thing across both lanes or a slow-fringe answer and a slow
//! repository start to look like the same finding.

use git_core::api::ApiError;
use std::future::Future;

use crate::logging;

/// A vetted request correlation id, read off the IPC arguments of a command.
///
/// Deliberately opaque: there is no way to build one from a string inside the shell,
/// because every id the shell sees comes from the webview and the vetting is the point of
/// the type. Handlers never need the text — they hand the value to [`timed`], which is
/// where it becomes a log field.
pub(crate) struct RequestId {
    /// `None` means "absent or rejected", and both cases record no id rather than a
    /// placeholder: `request_id=` with a made-up value would be greppable, which is the
    /// one property a wrong id must not have.
    inner: Option<Box<str>>,
}

impl RequestId {
    /// The vetted text, if there is any.
    ///
    /// `pub(crate)` for the dispatch lane, which opens its own span and writes its own
    /// record rather than going through [`timed`]; it still may not see an unvetted
    /// value, which is the whole point of the type.
    pub(crate) fn as_str(&self) -> Option<&str> {
        self.inner.as_deref()
    }
}

impl<'de, R: tauri::Runtime> tauri::ipc::CommandArg<'de, R> for RequestId {
    /// Reads the id without deserializing, so that a wrong type is a missing id instead
    /// of a failed command.
    ///
    /// The distinction is the product decision behind this whole file. An id that does
    /// not parse is a bug in the minter; refusing the user's checkout because of it
    /// would turn a diagnostic nicety into an outage, so rejection downgrades to "no id"
    /// and the command runs. The debug line carries the *length* and never the text:
    /// length is what identifies a broken minter (every id 36 characters means somebody
    /// switched to UUIDs) while the raw value is webview-supplied text, and the app's own
    /// logging rule is that foreign text only reaches disk through [`sanitize`]'s
    /// sibling, which a per-command debug line is not.
    fn from_command(
        command: tauri::ipc::CommandItem<'de, R>,
    ) -> Result<Self, tauri::ipc::InvokeError> {
        let raw = match command.message.payload() {
            tauri::ipc::InvokeBody::Json(value) => match value.get(command.key) {
                Some(serde_json::Value::String(text)) => Some(text.as_str()),
                _ => None,
            },
            // The bytes payload belongs to the frame-pull lane, which is the one lane
            // that carries no id, for the reason given at the top of this module.
            tauri::ipc::InvokeBody::Raw(_) => None,
        };
        Ok(match raw {
            Some(text) if git_core::domain::ids::is_well_formed_request_id(text) => Self {
                inner: Some(Box::from(text)),
            },
            other => {
                if let Some(rejected) = other {
                    tracing::debug!(
                        command = command.name,
                        rejected_len = rejected.len(),
                        "request id rejected"
                    );
                }
                Self { inner: None }
            }
        })
    }
}

/// The seam itself: runs `work` inside one command span, writes the record DESIGN.md
/// 4.12.8 asks for (「每条命令一个 tracing span」 plus 「慢命令 >200ms 记 warn」), then hands
/// back whatever the command produced.
///
/// `command` is the command name as the webview typed it, which is what a support thread
/// quotes: the handler's own name for a named handler, the `RepoCommand` tag for the
/// dispatch lane. The ledger in [`crate::blocking`] pins the first to the function name,
/// so the string is never a free choice. `repo_id` is the raw id, masked here rather than
/// at the call site so masking cannot be forgotten by the handler that forgot to read this
/// doc.
///
/// # Why three seams and not one function
///
/// Two independent constraints, and neither one is a matter of taste.
///
/// **The span name cannot be a parameter.** The two lanes genuinely are different routes: a
/// named handler never builds a `RepoCommand`, never chooses a lane from
/// `command_tags::command_lane`, and never enters `RepoRouter::dispatch`, and a span that
/// claimed otherwise would be a lie in the one artifact support trusts. So the lane has to
/// be in the span name, and the name has to be written where the macro is: [`tracing`]
/// expands a span macro into a `static __CALLSITE` whose metadata embeds `name: $name`,
/// which makes the name a const-evaluable expression. Naming one of [`crate::logging`]'s
/// constants is legal, and forwarding a parameter that happens to be a `&'static str` is not
/// — `error[E0435]`, 「attempt to use a non-constant value in a constant」. That is why
/// [`timed_dispatch`] exists beside [`timed`] rather than being `timed` with an argument,
/// and why each seam repeats the `info_span!` call instead of sharing an opener.
///
/// **The clock cannot be a guard.** [`timed_answer`] is separate from [`timed`] for the
/// reason in its own header — a command that answers `Option` while holding `State` cannot be
/// `async` and carry the id at the same time.
///
/// What the log line gives up by not naming the lane at run time it does not lose, because
/// the cross-lane key is the id: a support thread greps `request_id=`, gets both lanes'
/// lines, and reads the lane off the span column that this file fills in.
///
/// # Why a function and not a guard
///
/// A guard that records on `Drop` reads better at the call site and is wrong here, twice
/// over. Handlers end with `framed(…)`, so a guard dropped at the end of the body would
/// measure framing as part of the command — see the module header. And handlers early-return
/// through `?` on the way to that framing, so a guard would record the *success* line for a
/// command that failed, which is worse than a guard that measured too much.
///
/// # Why the record lives here and not in each handler
///
/// Same reason as [`RequestId`]: six-odd fields of logging at every exit of every command is
/// a contract kept by discipline, and the field ledger in [`logging::DISPATCH_FIELDS`] is
/// how that discipline gets checked rather than expressed.
pub(crate) async fn timed<T, F, Fut>(
    command: &str,
    repo_id: Option<&str>,
    request_id: &RequestId,
    work: F,
) -> Result<T, ApiError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<T, ApiError>>,
{
    let repo = repo_id.map(logging::mask_path);
    let span = tracing::info_span!(
        logging::COMMAND_SPAN,
        command,
        repo_id = repo.as_deref().unwrap_or(logging::NO_REPO_FIELD)
    );
    let started = std::time::Instant::now();
    let outcome = work().await;
    finish(
        &span,
        started,
        request_id,
        command,
        repo.as_deref(),
        outcome_of(&outcome),
    );
    outcome
}

/// [`timed`] under [`logging::DISPATCH_SPAN`], the one spelling the dispatch lane may use.
///
/// A separate function only because the span name must be written here (see the section in
/// [`timed`]); every other decision, including which fields the record carries, is shared.
pub(crate) async fn timed_dispatch<T, F, Fut>(
    command: &str,
    repo_id: Option<&str>,
    request_id: &RequestId,
    work: F,
) -> Result<T, ApiError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<T, ApiError>>,
{
    let repo = repo_id.map(logging::mask_path);
    let span = tracing::info_span!(
        logging::DISPATCH_SPAN,
        command,
        repo_id = repo.as_deref().unwrap_or(logging::NO_REPO_FIELD)
    );
    let started = std::time::Instant::now();
    let outcome = work().await;
    finish(
        &span,
        started,
        request_id,
        command,
        repo.as_deref(),
        outcome_of(&outcome),
    );
    outcome
}

/// The same record for a command whose work is already finished when it answers.
///
/// A handful of commands read process state — the launch hand-off, the window registry —
/// and answer without touching the filesystem or git. They still get one line each,
/// because 「每条命令一个 tracing span」 is about the command the user issued, and because a
/// support thread that greps an id and finds only half the commands is worse than one that
/// finds none.
///
/// The split from [`timed`] is not stylistic. `tauri_macros` refuses an `async` command
/// whose written argument type contains a lifetime or is a reference, unless the command
/// returns `Result` (`AsyncCommandMustReturnResult`, upstream tauri#2533). The check is
/// syntactic, so what trips it is `State<'_, AppState>` and not [`RequestId`] — which is
/// written without a lifetime even though its [`tauri::ipc::CommandArg`] impl has one.
/// These three handlers hold `State` and answer `Option`, so they cannot be `async` and
/// carry the id at the same time. Staying sync is also what their own headers argue for on
/// latency grounds, and the alternative — wrapping an answer that cannot fail in a `Result`
/// it never uses — would buy nothing.
pub(crate) fn timed_answer<T>(
    command: &str,
    repo_id: Option<&str>,
    request_id: &RequestId,
    work: impl FnOnce() -> T,
) -> T {
    let repo = repo_id.map(logging::mask_path);
    let span = tracing::info_span!(
        logging::COMMAND_SPAN,
        command,
        repo_id = repo.as_deref().unwrap_or(logging::NO_REPO_FIELD)
    );
    let started = std::time::Instant::now();
    let answer = work();
    finish(
        &span,
        started,
        request_id,
        command,
        repo.as_deref(),
        (true, None),
    );
    answer
}

/// The one place the record is written, so the field set and the slow-command rule are
/// stated once for all three seams.
///
/// Entered here rather than at the seam so the guard cannot be held across a suspension
/// point: this function contains no await, so the entry is opened and left inside one poll,
/// which is also why the record is the span's last word and not whatever task runs next.
/// The slow line follows a success only: a failure already wrote a `warn` carrying its code,
/// and a second line for the same command would spend the retained-history budget on a fact
/// the first line could have carried.
fn finish(
    span: &tracing::Span,
    started: std::time::Instant,
    request_id: &RequestId,
    command: &str,
    repo_id: Option<&str>,
    (ok, error_code): (bool, Option<&str>),
) {
    let elapsed = started.elapsed().as_millis();
    let _entered = span.enter();
    logging::record_dispatch(
        request_id.as_str(),
        command,
        repo_id,
        elapsed,
        ok,
        error_code,
    );
    if ok && elapsed >= logging::SLOW_COMMAND_MS {
        logging::record_slow(command, elapsed);
    }
    drop(_entered);
}

/// Splits a command's answer into the two fields the record carries, without consuming it —
/// which is what lets a seam hand out `&outcome` and still `return outcome`.
fn outcome_of<T>(outcome: &Result<T, ApiError>) -> (bool, Option<&str>) {
    match outcome {
        Ok(_) => (true, None),
        Err(error) => (false, Some(error.code.as_str())),
    }
}

/// The one case that deliberately takes no id: the frame-pull lane
/// (`repo_frame_chunk`, `repo_frame_release`).
///
/// Those two commands are the transport for one answer that was already recorded — the
/// command that parked the transfer wrote a line with its own id, and the frames join to it
/// through the span id and the token rather than through a second correlation id. Minting
/// one per pull would multiply the record count by the number of frames, the difference
/// between one line and one line per megabyte, in the lane that exists precisely because an
/// answer was too big to send at once. [`logging`]'s budget is a promise about retained
/// history, so that lane is the one that would break the promise first — and it breaks it
/// while adding nothing a support thread could search for.
#[cfg(test)]
mod tests {
    /// The minter's widest possible id, from the two bounds that meet in
    /// [`git_core::domain::ids::REQUEST_ID_MAX_BYTES`]: the widest label the shell can mint
    /// (`main-d10`, see `cmdline`) and the largest counter JavaScript can hold exactly.
    const WIDEST_ID: &str = "main-d10-9007199254740991";

    /// The minter's widest possible id is exactly the bound the gate enforces, and the
    /// two numbers come from different files: the bound from `domain::ids`, the widest
    /// label from `cmdline`. If either moves without the other, the widest window's ids
    /// start being dropped in silence, so the equality is asserted rather than trusted.
    #[test]
    fn the_widest_mintable_id_is_exactly_the_bound() {
        assert_eq!(
            git_core::domain::ids::REQUEST_ID_MAX_BYTES,
            WIDEST_ID.len(),
            "the id bound and the widest mintable id disagree, so one of the two \
             derivations behind them went stale"
        );
        assert!(git_core::domain::ids::is_well_formed_request_id(WIDEST_ID));
    }

    /// The vetting is a usefulness gate, and this pins what it lets through and what it
    /// drops — including the two shapes a real minter gets wrong: an id with no counter
    /// (`main`) and a counter with no separator (`main1`).
    #[test]
    fn the_gate_accepts_the_minting_shape_only() {
        for good in ["main-1", "main-10", "main-d1-9", WIDEST_ID] {
            assert!(
                git_core::domain::ids::is_well_formed_request_id(good),
                "{good}"
            );
        }
        // The shortest id that is one byte over the bound, so the gate is pinned at its
        // edge rather than at some length that happens to be longer: `main-` plus a
        // counter one digit past what the remaining budget allows.
        let over = "9".repeat(git_core::domain::ids::REQUEST_ID_MAX_BYTES - "main-".len() + 1);
        let too_long = format!("main-{over}");
        assert_eq!(
            too_long.len(),
            git_core::domain::ids::REQUEST_ID_MAX_BYTES + 1,
            "the over-length case has to be exactly one byte past the bound to test the edge"
        );
        for bad in ["", "main", "main1", "main-", "main-a", "-1", &too_long] {
            assert!(
                !git_core::domain::ids::is_well_formed_request_id(bad),
                "{bad}"
            );
        }
    }

    // ---------------------------------------------------------------------
    // The coverage ledger.
    //
    // 「每条命令一个 tracing span」 is a property of the whole command surface, and the two
    // ways to break it are both invisible: a handler that never declares the argument still
    // compiles (an absent key is simply not read), and a handler that declares it and then
    // forgets the seam compiles and answers perfectly while quietly writing no line. Neither
    // a runtime probe nor a review catches those — the first 40 handlers looked fine by both.
    // So the inventory is read off the source, the same way [`crate::blocking`]'s lane
    // ledger reads the lane classification: the property is about call sites, and the only
    // tool that sees every call site is the text.
    //
    // The registry, not the file list, is the ground truth for 「a command the user can
    // reach」: a registered command whose definition the walk cannot find is a failure, which
    // is what turns "someone added a command in a new file" into a pointer to add that file
    // here instead of a permanent silent gap.
    // ---------------------------------------------------------------------

    /// The shell sources that define commands, relative to this crate's manifest.
    const LEDGER_SOURCES: &[&str] = &[
        "src/main.rs",
        "src/discover.rs",
        "src/launch.rs",
        "src/external_tools.rs",
        "src/update.rs",
        "src/clipboard.rs",
        "src/remoteopen.rs",
        "src/uierror.rs",
    ];

    /// The whole of the exemption from the record, with the reason stated in the module
    /// header above [`timed`]: the frame-pull lane carries the frames of one answer that was
    /// already recorded, so an id per pull would multiply the record count by the number of
    /// frames in the one lane that exists because an answer was too big to send at once.
    ///
    /// A command belongs here only for a reason the module header already carries. Nothing
    /// else is exempt, including the commands that cannot fail — they take
    /// [`timed_answer`].
    const UNRECORDED: &[&str] = &["repo_frame_chunk", "repo_frame_release"];

    /// Commands that run through the dispatch lane rather than naming themselves.
    ///
    /// The dispatch lane records the `RepoCommand` tag, which is a run-time value (`command_tag`),
    /// so the literal-name pin below cannot apply to it; what is pinned instead is that the
    /// lane takes the id argument and goes through [`timed_dispatch`], and the tag-to-command
    /// correspondence is owned by `command_tags`' own table.
    const DISPATCH_LANED: &[&str] = &["repo_dispatch"];

    /// Reads one shell source, the same way [`crate::blocking`]'s ledger does — from disk,
    /// so one file list serves every source. A renamed file panics here with the path in the
    /// message, which is a failure rather than a silent pass.
    fn read_source(source: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(source)
            .display()
            .to_string();
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("cannot read {path} for the record ledger: {error}"));
        // The ledger's own tests contain command-shaped text; the walker must not read them
        // back as call sites.
        without_test_items(&text)
    }

    /// Delegates to [`crate::srcwalk::without_test_items`], where the rule and the two cases
    /// that proved the obvious implementations wrong both live.
    ///
    /// A one-line wrapper rather than direct calls at the two sites below because the ledger's
    /// readers should not have to know which module of the crate owns text walking.
    fn without_test_items(text: &str) -> String {
        crate::srcwalk::without_test_items(text)
    }

    /// One `#[tauri::command]` as the ledger needs it: name, argument list, body text.
    struct Handler {
        source: &'static str,
        name: String,
        args: String,
        body: String,
    }

    impl Handler {
        /// Whether the handler takes the vetted id.
        fn takes_id(&self) -> bool {
            // Whitespace-insensitive: the argument list is formatted by rustfmt and wraps.
            let flat: String = self.args.chars().filter(|c| !c.is_whitespace()).collect();
            flat.contains("request_id:")
                && (flat.contains("request::RequestId")
                    || flat.contains("crate::request::RequestId"))
        }

        /// Whether the handler records through a seam naming itself.
        ///
        /// Three seams, one per shape the answer can take: [`timed`] and [`timed_dispatch`]
        /// for the async commands that return `Result`, [`timed_answer`] for the synchronous
        /// ones that answer with a plain value. Which one a handler uses is the handler's
        /// business; the ledger only requires that the label is the handler's own name.
        ///
        /// Whitespace-insensitive for the same reason [`Self::takes_id`] is, and the round-91
        /// full run is what proved it necessary: `cargo fmt` wrapped eight long calls so the
        /// label landed on the line after the opening parenthesis, and a match that demanded
        /// `timed("name"` adjacently reported all eight as unrecorded. The handlers were
        /// correct — each one's label is its own name, one call, right seam — so the defect
        /// was here, and it had been latent since the calls were short enough to fit a line.
        /// Widening the match is safe in the direction that matters: the label still has to be
        /// the handler's own name, which is the copy-paste error this check exists to catch,
        /// and neither `timed_answer(` nor `timed_dispatch(` contains `timed(` as a prefix, so
        /// no seam can borrow another seam's match.
        fn records_as(&self, name: &str) -> bool {
            let flat: String = self.body.chars().filter(|c| !c.is_whitespace()).collect();
            ["timed(", "timed_answer(", "timed_dispatch("]
                .iter()
                .any(|seam| flat.contains(&format!("{seam}\"{name}\"")))
        }
    }

    /// Walks one source for `#[tauri::command]` items, taking the name, the argument list
    /// between the first balanced pair of parentheses, and the body between the following
    /// balanced pair of braces.
    ///
    /// Deliberately a character walk rather than a line regexp: the argument list wraps, and
    /// the shape that breaks a line-based reader is the one a handler gains by adding a
    /// parameter — exactly the event the ledger exists to catch.
    fn handlers(source: &'static str, text: &str) -> Vec<Handler> {
        const MARK: &str = "#[tauri::command]";
        // Cut here as well as in [`read_source`]: the ledger must not read its own fixtures
        // back as call sites, and the walker is the place that knows what a call site is. The
        // cut removes the test *items* rather than a tail — see [`crate::srcwalk`].
        let owned = without_test_items(text);
        let text = owned.as_str();
        let mut out = Vec::new();
        let mut from = 0usize;
        while let Some(rel) = text[from..].find(MARK) {
            let start = from + rel + MARK.len();
            let rest = &text[start..];
            let fn_at = rest.find("fn ").unwrap_or_else(|| {
                panic!("a #[tauri::command] in {source} is not followed by an `fn`")
            });
            let after_fn = &rest[fn_at + "fn ".len()..];
            let name: String = after_fn
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            assert!(
                !name.is_empty(),
                "a #[tauri::command] in {source} is followed by an `fn` with no readable name"
            );
            let paren = after_fn
                .find('(')
                .unwrap_or_else(|| panic!("`{name}` in {source} has no argument list"));
            let (args, after_args) = split_balanced(&after_fn[paren..], '(', ')');
            let brace = after_args.find('{').unwrap_or_else(|| {
                panic!("`{name}` in {source} has no body for the ledger to read")
            });
            let (body, _) = split_balanced(&after_args[brace..], '{', '}');
            out.push(Handler {
                source,
                name,
                args,
                body,
            });
            from = start + fn_at + "fn ".len();
        }
        out
    }

    /// Returns the text inside the first balanced `open`/`close` pair in `text`, which must
    /// start with `open`, plus the remainder after the matching `close`.
    ///
    /// Strings and line comments are skipped rather than counted, because a body containing
    /// `"{"` or `// }` would otherwise end the handler early — and the failure mode of an
    /// early end is a *shorter* body read, which is the silent kind.
    fn split_balanced(text: &str, open: char, close: char) -> (String, String) {
        let chars: Vec<char> = text.chars().collect();
        debug_assert_eq!(chars.first(), Some(&open));
        let mut depth = 0usize;
        let mut state = Scan::Code;
        let mut index = 0usize;
        while index < chars.len() {
            let ch = chars[index];
            match state {
                Scan::LineComment => {
                    if ch == '\n' {
                        state = Scan::Code;
                    }
                }
                Scan::String => match ch {
                    '\\' => index += 1,
                    '"' => state = Scan::Code,
                    _ => {}
                },
                Scan::Code => match ch {
                    '"' => state = Scan::String,
                    '\'' => match quote_kind(&chars, index) {
                        Quote::Char(used) => index += used,
                        Quote::Lifetime(used) => index += used,
                    },
                    '/' if chars.get(index + 1) == Some(&'/') => state = Scan::LineComment,
                    c if c == open => depth += 1,
                    c if c == close => {
                        depth -= 1;
                        if depth == 0 {
                            return (
                                chars[1..index].iter().collect(),
                                chars[index + 1..].iter().collect(),
                            );
                        }
                    }
                    _ => {}
                },
            }
            index += 1;
        }
        panic!("no balanced {open}…{close} pair in the text handed to the ledger walker");
    }

    /// What an apostrophe opens.
    ///
    /// The distinction is not pedantry, it is the difference between a walker and a hang:
    /// this codebase's argument lists are full of lifetimes (`CommandItem<'de, R>`,
    /// `&'static str`, `Outcome<'_>`), and treating one as the start of a character literal
    /// makes the scan look for a closing quote that only appears kilobytes later — swallowing
    /// the parentheses it was counting. A character literal closes inside its first four
    /// characters; anything else that opens with an apostrophe is a lifetime, and a lifetime
    /// is the identifier after it and nothing more.
    enum Quote {
        /// Characters consumed past the apostrophe.
        Char(usize),
        Lifetime(usize),
    }

    fn quote_kind(chars: &[char], at: usize) -> Quote {
        let next = chars.get(at + 1).copied();
        let after = chars.get(at + 2).copied();
        match (next, after) {
            // `'a'`, `'('`, `'_'`.
            (Some(_), Some('\'')) => Quote::Char(2),
            // `'\n'`, `'\''`, `'\u{1F600}'`: the escape decides where it ends, so scan for
            // the closing quote instead of assuming a width.
            (Some('\\'), Some(_)) => {
                let mut scan = at + 2;
                while scan < chars.len() && chars[scan] != '\'' {
                    scan += 1;
                }
                Quote::Char(scan.saturating_sub(at))
            }
            // A lifetime: consume the identifier, which cannot contain a brace.
            (Some(first), _) if first == '_' || first.is_alphanumeric() => {
                let mut scan = at + 1;
                while scan < chars.len() && (chars[scan] == '_' || chars[scan].is_alphanumeric()) {
                    scan += 1;
                }
                Quote::Lifetime(scan - at)
            }
            (Some(first), _) if first.is_whitespace() || first == '\n' => Quote::Lifetime(1),
            _ => Quote::Char(0),
        }
    }

    /// What the walker considers itself to be inside, so that a brace in a string or a
    /// comment does not end a handler early. A character literal never becomes a state:
    /// [`quote_kind`] consumes it in place, which is what keeps a lifetime from being
    /// mistaken for one.
    enum Scan {
        Code,
        String,
        LineComment,
    }

    /// The names listed in `main.rs`'s `generate_handler!` block — the commands the webview
    /// can actually invoke, and therefore the population the ledger has to cover.
    fn registered() -> Vec<String> {
        let text = read_source("src/main.rs");
        let lines: Vec<&str> = text.lines().collect();
        let at = lines
            .iter()
            .position(|line| line.contains("generate_handler!"))
            .expect("main.rs has no generate_handler! block");
        let mut out = Vec::new();
        for line in &lines[at + 1..] {
            let token = line.trim().trim_end_matches(',').trim().to_string();
            if token.starts_with(']') || token.starts_with(')') {
                break;
            }
            if token.is_empty() {
                continue;
            }
            assert!(
                token
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == ':'),
                "the registry parser met {token:?}; the block is no longer one path per line"
            );
            out.push(token.rsplit(':').next().unwrap_or(&token).to_string());
        }
        out
    }

    fn all_handlers() -> Vec<Handler> {
        LEDGER_SOURCES
            .iter()
            .flat_map(|source| handlers(source, &read_source(source)))
            .collect()
    }

    /// The walker against the text shapes that actually occur in this crate's handlers,
    /// rather than only against them.
    ///
    /// Every coverage assertion below is a universal over what the walk returned, so a walk
    /// that silently reads half a body turns those assertions into tautologies. This is the
    /// one test that checks the instrument itself, and each case here is a shape the crate
    /// really has, not a hypothetical.
    #[test]
    fn the_walker_reads_the_shapes_the_handlers_use() {
        const SRC: &str = "src/fixture.rs";
        let source = r#"
impl Store {
    /// A test-only helper on an ordinary item: nested, so the cut must ignore it.
    #[cfg(test)]
    pub fn seed(&self) {}
}

#[tauri::command]
pub(crate) async fn plain(path: String, request_id: request::RequestId) -> Result<u32, ApiError> {
    request::timed("plain", None, &request_id, move || blocking(move || Ok(1))).await
}

#[tauri::command]
pub(crate) async fn wrapped(
    state: State<'_, AppState>,
    repo_id: String,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    // a } brace in a comment must not end the body
    let text = "a { brace in a string";
    let quote = '}';
    let life: &'static str = "x";
    request::timed("wrapped", Some(&repo_id), &request_id, move || async move {
        drop(text);
        drop(quote);
        drop(life);
        state.thing()
    })
    .await
}

#[tauri::command]
pub(crate) async fn split_call(
    state: State<'_, AppState>,
    repo_id: String,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let owner = repo_id.clone();
    request::timed(
        "split_call",
        Some(&owner),
        &request_id,
        move || blocking_read(move || state.thing(&repo_id)),
    )
    .await
}

#[cfg(test)]
mod tests {
    #[tauri::command]
    fn inside_the_test_module_never_counts() {}
}
"#;
        let found = handlers(SRC, source);
        assert_eq!(
            found.iter().map(|h| h.name.as_str()).collect::<Vec<_>>(),
            vec!["plain", "wrapped", "split_call"],
            "the walk missed a handler or read into the test module"
        );
        assert!(
            found[0].takes_id() && found[1].takes_id() && found[2].takes_id(),
            "the id argument"
        );
        assert!(
            found[0].records_as("plain") && found[1].records_as("wrapped"),
            "the seam"
        );
        // The case the round-91 full run actually produced: `cargo fmt` pushed the label onto
        // the line after the parenthesis. Without this fixture the whitespace-tolerant match is
        // untested, and the next formatter change silently re-breaks eight commands' coverage.
        assert!(
            found[2].records_as("split_call"),
            "a seam whose label sits on its own line must still count: {:?}",
            found[2].body
        );
        // The wrapped one is the case the line-based reader gets wrong: the argument list
        // spans lines, and the body holds a brace in a comment, a brace in a string, a brace
        // as a character literal, and a lifetime.
        assert!(found[1].args.contains("state:") && found[1].args.contains("request_id:"));
        assert!(
            found[1].body.contains("state.thing()"),
            "the body ended early: {:?}",
            found[1].body
        );
        assert!(
            !found[1].records_as("plain"),
            "a body that reads as another handler's name makes the copy-paste check useless"
        );
    }

    /// The ledger's own numbers, printed once so a coverage change is visible in the log
    /// rather than only in a diff. A lower bound rather than an exact count: the surface grows
    /// during development, and a test that fails because a command was *added* trains people
    /// to delete assertions.
    #[test]
    fn the_ledger_reads_the_whole_command_surface() {
        let all = all_handlers();
        let registry = registered();
        println!(
            "ledger: {} definitions across {}",
            all.len(),
            LEDGER_SOURCES.len()
        );
        assert!(
            all.len() >= 50,
            "the sources expose {} commands; the registry has {}, so LEDGER_SOURCES is \
             missing a file",
            all.len(),
            registry.len()
        );
    }

    /// Every command the webview can invoke is either recorded or on the exemption list —
    /// the check that a missing `LEDGER_SOURCES` entry cannot hide a command.
    #[test]
    fn every_registered_command_is_covered() {
        let all = all_handlers();
        let mut gaps = Vec::new();
        for name in registered() {
            if UNRECORDED.contains(&name.as_str()) {
                continue;
            }
            let Some(handler) = all.iter().find(|h| h.name == name) else {
                gaps.push(format!(
                    "`{name}` is registered in generate_handler! but the ledger cannot find its \
                     definition: add its file to LEDGER_SOURCES"
                ));
                continue;
            };
            if DISPATCH_LANED.contains(&name.as_str()) {
                if !handler.body.contains("timed_dispatch(") {
                    gaps.push(format!(
                        "`{name}` ({}) is the dispatch lane and must record through \
                         `timed_dispatch`, the seam that names the dispatch span",
                        handler.source
                    ));
                }
            } else if !handler.records_as(&name) {
                gaps.push(format!(
                    "`{name}` ({}) answers without recording: wrap its work in `request::timed` \
                     (async, `Result`) or `request::timed_answer` (sync, plain value) with its \
                     own name as the command label",
                    handler.source
                ));
            }
            if !handler.takes_id() {
                gaps.push(format!(
                    "`{name}` ({}) records but does not declare `request_id: request::RequestId`, \
                     so the line it writes carries no id a support thread could grep",
                    handler.source
                ));
            }
        }
        assert!(
            gaps.is_empty(),
            "{} command(s) are outside the record:\n{}",
            gaps.len(),
            gaps.join("\n")
        );
    }

    /// The label has to be the handler's own name, which is what a support thread quotes.
    ///
    /// This is the copy-paste check: a handler cloned from its neighbour records under the
    /// neighbour's name and looks healthy in the log, so a grep for the failing command finds
    /// nothing and support concludes the command never ran.
    #[test]
    fn no_handler_records_under_another_name() {
        let mut wrong = Vec::new();
        for handler in &all_handlers() {
            if UNRECORDED.contains(&handler.name.as_str())
                || DISPATCH_LANED.contains(&handler.name.as_str())
            {
                continue;
            }
            for label in seam_labels(&handler.body) {
                if label != handler.name {
                    wrong.push(format!(
                        "`{}` ({}) records under `{label}`",
                        handler.name, handler.source
                    ));
                }
            }
        }
        assert!(
            wrong.is_empty(),
            "{} handler(s) name the wrong command:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    /// The command labels a body passes to a seam, in the order they appear.
    ///
    /// Read out rather than probed per candidate name, because the probe cannot tell "this
    /// body mentions a neighbour's name inside a string" from "this body records under it",
    /// and a check with false positives next to 64 handlers gets silenced rather than read.
    fn seam_labels(body: &str) -> Vec<String> {
        const CALLS: [&str; 3] = ["timed(\"", "timed_answer(\"", "timed_dispatch(\""];
        let chars: Vec<char> = body.chars().collect();
        let mut out = Vec::new();
        for call in CALLS {
            let needle: Vec<char> = call.chars().collect();
            let mut from = 0usize;
            while from + needle.len() <= chars.len() {
                let at = chars[from..]
                    .windows(needle.len())
                    .position(|window| window == needle);
                let Some(offset) = at else { break };
                let start = from + offset + needle.len();
                let mut end = start;
                while end < chars.len() && chars[end] != '"' {
                    end += 1;
                }
                out.push(chars[start..end].iter().collect());
                from = end + 1;
            }
        }
        out
    }

    /// The exemption is exactly the frame-pull lane, and the commands on it really do without
    /// the argument.
    ///
    /// Both halves matter. A name added here is a command that stopped being greppable, and
    /// the module header has to carry the reason; and an exemption that quietly started taking
    /// the id is dead text that makes the next widening look cheaper than it is.
    #[test]
    fn the_exemption_is_only_the_frame_pull_lane() {
        let all = all_handlers();
        let mut stale = Vec::new();
        for name in UNRECORDED {
            match all.iter().find(|h| h.name == *name) {
                None => stale.push(format!("`{name}` is exempt but no longer defined")),
                Some(handler) if handler.takes_id() => stale.push(format!(
                    "`{name}` is on the exemption list and yet declares `request_id`; delete the \
                     exemption rather than leave a reason nobody still needs"
                )),
                Some(_) => {}
            }
        }
        for handler in &all {
            if handler.name.starts_with("repo_frame_")
                && !UNRECORDED.contains(&handler.name.as_str())
            {
                stale.push(format!(
                    "`{}` is a frame-pull command that is not on the exemption list — either it \
                     takes the id and the list is stale, or the naming is misleading",
                    handler.name
                ));
            }
        }
        assert!(
            stale.is_empty(),
            "{} problem(s) with the exemption:\n{}",
            stale.len(),
            stale.join("\n")
        );
    }

    /// The record is written by the seams and by nothing else.
    ///
    /// A handler that calls [`logging::record_dispatch`] directly can pass any fields it
    /// likes — an unmasked path, a duration that includes framing, a `result=ok` on a failure
    /// — and the field ledger in [`logging::DISPATCH_FIELDS`] checks the shape of the line,
    /// not who wrote it. This is the check that keeps the masking and the clock in this file.
    ///
    /// The three seams are not covered by a matching "every seam has a caller" test: an
    /// unused one is a `dead_code` warning the build already emits and the closing ritual
    /// already reads, and a source-text search for a second spelling would be a worse version
    /// of the same fact.
    #[test]
    fn only_the_seams_write_the_record() {
        for source in LEDGER_SOURCES {
            let text = read_source(source);
            assert!(
                !text.contains("record_dispatch("),
                "{source} calls `record_dispatch` directly; the record belongs to `request::timed`"
            );
        }
    }
}
