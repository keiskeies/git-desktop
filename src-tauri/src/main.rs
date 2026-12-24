#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod blocking;
mod clipboard;
mod cmdline;
mod discover;
mod eventsink;
mod external_tools;
mod launch;
mod logging;
mod remoteopen;
mod request;
mod scenarios;
#[cfg(test)]
mod srcwalk;
mod uierror;
mod update;

use blocking::{blocking_on, blocking_read, blocking_write};
use git_core::adapters::cli::{self as cli_lane, CliGit, CliSync, GitProgram};
use git_core::adapters::git2::Git2Repo;
use git_core::adapters::gix::GixRepo;
use git_core::adapters::modules::FsModuleDetector;
use git_core::api::advanced::{
    AppDirDto, AppDirKind, ToolCandidateDto, ToolCheckDto, ToolKindDto, ToolLaunchDto,
};
use git_core::api::{
    AmendOptionsDto, ApiError, CommitAndPushResultDto, CommitOptionsDto, CommitResultDto,
    EditFinalNewlineDto, EditTerminatorDto, EolProfileDto, GitCapabilitiesDto, GitProbeDto,
    IgnoreResultDto, IgnoredListDto, LogFilterDto, LogFrontierDto, RollbackResultDto, ShellEvent,
    WorktreeFileSaveDto,
};
use git_core::app::router::RepoRouter;
use git_core::app::{DetectorFactory, ReadFactory, SyncFactory, WriteFactory};
use git_core::domain::tools as tool_lane;
use std::sync::{Arc, Mutex};
use tauri::ipc::Channel;
use tauri::Manager;
use tauri::State;

struct AppState {
    router: Arc<RepoRouter>,
    /// Process-wide git executable handle (4.10 "设置页可手动切换").
    git: GitProgram,
    /// Process-wide external tool templates (2.14.4), applied from settings at
    /// startup and after every save so already-open repositories follow along.
    tools: Arc<Mutex<git_core::settings::ToolSettings>>,
    /// CLI launches no webview has collected yet (2.13.4). A cold start has to be
    /// remembered rather than emitted: the window's listener does not exist yet
    /// when argv is read.
    pending: launch::PendingLaunches,
}
/// Product identifier, mirroring "identifier" in tauri.conf.json: the log
/// directory is derived from it by the logging plugin, and the privacy panel
/// must show the directory the plugin actually writes to.
const APP_IDENTIFIER: &str = "top.keiskei.git-desktop";

/// Sends one JSON answer under 「单条消息上限 1MB，超出分块」 (DESIGN.md 4.10).
///
/// `owner` is the repository the answer came from when it came from one, so closing that
/// repository reaps a parked copy (see [`RepoRouter::frames`]); `None` is for the answers that
/// belong to no repository. Only the two lanes that answer about a repository pass `Some`.
///
/// # The two arms, and why the UI needs no branch for the common one
///
/// An at-or-under-cap answer's bytes are the answer itself, byte-identical to what the un-framed
/// host sent, so every existing call site resolves exactly as it does today. Only an over-cap
/// answer becomes a `{"__frame":…}` descriptor, and `ui/src/api/frames.ts` turns that back into
/// the same value by pulling the pieces — the unwrap lives in one place instead of at the
/// ~140 `api.dispatch` call sites.
///
/// # Why `Json` and not `Raw`
///
/// `InvokeResponseBody::Json(text)` is what the blanket `impl<T: Serialize> IpcResponse` already
/// produces for a `serde_json::Value` return (tauri 2.13.0 `ipc/mod.rs`: `serde_json::to_string`
/// → `Json`), so this is the same wire form spelled by hand in order to measure it first — not a
/// new one. `Raw` is reserved for the chunk command, whose body is a frame and therefore not
/// text; handing a frame to the JSON arm would put non-UTF-8 bytes through a `String`.
///
/// # Why a lossy UTF-8 conversion cannot corrupt an answer
///
/// The bytes come from `serde_json`, which emits ASCII-safe UTF-8 and escapes the control range,
/// so the conversion is infallible in practice. It is lossy rather than an `unwrap` because the
/// alternative fails a whole answer at the last step of a working request; and a body that *were*
/// somehow not UTF-8 would be damaged on both arms equally, so nothing is silently papered over.
/// The descriptor arm is UTF-8 by construction (three scalars).
async fn framed<T>(
    state: &State<'_, AppState>,
    owner: Option<String>,
    answer: T,
) -> Result<tauri::ipc::Response, ApiError>
where
    T: serde::Serialize + Send + 'static,
{
    let vault = state.router.frames();
    // Serialized off the webview thread, and deliberately on the shared escape rather
    // than on the read lane the answer just came back from — two reasons, both about the
    // user's wait. First, this is a *second* submission per command: if framing could
    // refuse, a twenty-second fetch would end in 「重试」 after the repository work had
    // already succeeded, which is the one refusal the user cannot rationalise. Second,
    // serialization is transport work, not repository work; putting it on the read lane
    // would make the next status scan queue behind the act of delivering the last answer,
    // slowing the repaint the lane exists to protect. The queue sizing in
    // `git_core::app::executors` counts one submission per in-flight request for the same
    // reason.
    let outcome =
        blocking(move || git_core::app::frames::answer(&vault, owner.as_deref(), &answer)).await?;
    Ok(tauri::ipc::Response::new(
        tauri::ipc::InvokeResponseBody::Json(
            String::from_utf8_lossy(&outcome.into_body()).into_owned(),
        ),
    ))
}

/// Shared off-thread escape for the shell's own work: the OS clipboard, opening a URL
/// or a file manager, spawning the configured editor, reading and writing the settings
/// file, and serialising a framed answer. `pub(crate)` so `clipboard.rs`,
/// `discover.rs`, `external_tools.rs` and `remoteopen.rs` join the same join-failure
/// contract instead of duplicating it.
///
/// This pool is the tokio blocking pool, which DESIGN.md 4.12.3 forbids for git — so
/// the boundary is the deliverable here, and it is drawn by cost rather than by which
/// module the code lives in. What may run here is work that (a) never opens a repository
/// session and never execs git, and (b) has a cost bounded by a size the shell itself
/// controls — one syscall, one bounded local file, one in-memory serialisation — rather
/// than by repository scale or a network round trip. Both halves matter: an unbounded
/// shared pool is acceptable only while its tasks stay short, and a bounded lane with
/// 「重试」 copy is acceptable only when a refusal is a sentence the user can act on.
/// Every router call and every git exec therefore belong to
/// `blocking_read`/`blocking_write`; the two editor commands originally sat here and
/// were moved because `resolve_editor` takes a repository session. The forbidden-symbol
/// rule is checked by `shell_pool_holds_nothing_that_touches_a_repo`.
pub(crate) async fn blocking<T, F>(task: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|error| {
            ApiError::new("internal.join", "error.internal").with_context(error.to_string())
        })?
}

/// Opens a repository. The answer embeds the first [`git_core::api::Snapshot`], so it is framed like every
/// other `Snapshot` lane — with the *returned* id as its owner, because before this call the
/// shell does not know the repository's id and a parked payload for a repository that failed to
/// open would have no close event to reap it.
#[tauri::command]
async fn repo_open(
    state: State<'_, AppState>,
    path: String,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    // `None` for the repository half of the record: the id is minted by this very answer,
    // so a failure line for a repository that never opened could only carry a made-up one.
    let answer = request::timed("repo_open", None, &request_id, move || {
        blocking_write(move || router.open(&path))
    })
    .await?;
    let owner = answer.repo_id.clone();
    framed(&state, Some(owner), answer).await
}

#[tauri::command]
async fn repo_close(
    state: State<'_, AppState>,
    repo_id: String,
    request_id: request::RequestId,
) -> Result<(), ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    request::timed("repo_close", Some(&owner), &request_id, move || {
        blocking_write(move || router.close(&repo_id))
    })
    .await
}

#[tauri::command]
async fn repo_refresh(
    state: State<'_, AppState>,
    repo_id: String,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed("repo_refresh", Some(&owner), &request_id, move || {
        blocking_read(move || router.refresh(&repo_id))
    })
    .await?;
    framed(&state, Some(owner), answer).await
}

/// Attaches this window's channel to the engine's event stream.
///
/// The work is in [`eventsink`]: DESIGN.md 4.12.3 batches status/log events per 16ms frame,
/// and that coalescer is process-wide with a delivery target that moves on every
/// subscription — so nothing here may build or drop one per call. Inline is also the only
/// possible shape: submitting would put a pointer swap behind a queue for no gain, and the
/// handler touches no repository.
#[tauri::command]
async fn repo_subscribe(
    state: State<'_, AppState>,
    channel: Channel<ShellEvent>,
    request_id: request::RequestId,
) -> Result<(), ApiError> {
    // Timed like every other command even though the work is a pointer swap: the record is
    // for the support thread that greps the id, and 「我的窗口收不到更新」 is exactly the
    // report whose only evidence is whether this command ran at all.
    request::timed("repo_subscribe", None, &request_id, || async {
        eventsink::attach(&state.router, channel);
        Ok(())
    })
    .await
}

/// One page of history. Framed because a page is `limit` commits plus the frontier and the
/// path filter, and 1000 rows of a wide repository is a payload the cap exists for.
///
/// The unused `_channel` stays: it is how the UI's older call shape kept the subscription
/// argument alive, and removing it is an IPC-surface change with no bearing on framing.
#[tauri::command]
async fn repo_log(
    state: State<'_, AppState>,
    repo_id: String,
    frontier: Vec<LogFrontierDto>,
    starts: Vec<String>,
    limit: u32,
    filter: LogFilterDto,
    _channel: Channel<ShellEvent>,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed("repo_log", Some(&owner), &request_id, move || {
        blocking_read(move || router.log(&repo_id, &frontier, &starts, limit, &filter))
    })
    .await?;
    framed(&state, Some(owner), answer).await
}

/// One commit's detail, whose `changed_files` list is unbounded the way a snapshot's is.
#[tauri::command]
async fn repo_log_detail(
    state: State<'_, AppState>,
    repo_id: String,
    id: String,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed("repo_log_detail", Some(&owner), &request_id, move || {
        blocking_read(move || router.log_detail(&repo_id, &id))
    })
    .await?;
    framed(&state, Some(owner), answer).await
}

/// The whole ref graph — every local branch, remote group and tag in one answer, with no page
/// parameter to bound it.
#[tauri::command]
async fn repo_branch_tree(
    state: State<'_, AppState>,
    repo_id: String,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed("repo_branch_tree", Some(&owner), &request_id, move || {
        blocking_read(move || router.branch_tree(&repo_id))
    })
    .await?;
    framed(&state, Some(owner), answer).await
}

/// One file's diff. The hunks are capped per side at [`git_core::domain::diff::LARGE_FILE_BYTES`]
/// — 1 MiB each — which is a bound several times larger than the message cap once both sides and
/// JSON escaping are counted. The diff lane is therefore the case 「超出分块」 was written for.
#[tauri::command]
async fn repo_diff(
    state: State<'_, AppState>,
    repo_id: String,
    path: String,
    base: git_core::api::DiffBaselineDto,
    strategy: Option<git_core::api::WhitespaceStrategyDto>,
    context: Option<u8>,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed("repo_diff", Some(&owner), &request_id, move || {
        blocking_read(move || router.diff(&repo_id, &path, &base, strategy, context))
    })
    .await?;
    framed(&state, Some(owner), answer).await
}

/// Same payload as [`repo_diff`], reached from the history side.
#[tauri::command]
async fn repo_commit_diff(
    state: State<'_, AppState>,
    repo_id: String,
    id: String,
    path: String,
    strategy: Option<git_core::api::WhitespaceStrategyDto>,
    context: Option<u8>,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed("repo_commit_diff", Some(&owner), &request_id, move || {
        blocking_read(move || router.commit_diff(&repo_id, &id, &path, strategy, context))
    })
    .await?;
    framed(&state, Some(owner), answer).await
}

/// Raw bytes for one side of an image pair (2.12.4).
///
/// Deliberately outside the specta registry: `Result<tauri::ipc::Response, E>`
/// is not `Serialize`, so there is nothing for `specta::Command` to describe —
/// the hand-written `api.commands.repoImageBytes` in `commands.ts` is the
/// signature of record, and `check-bindings.mjs` cannot see this at all.
///
/// Raw rather than JSON because a base64 string costs 4/3 the payload plus the
/// quote characters, and it costs it per pane: the viewer fetches both sides for
/// every file it opens. `tauri::ipc::Response::new(Vec<u8>)` produces
/// `InvokeResponseBody::Raw`, which the injected `ipc-protocol.js` answers with
/// `application/octet-stream`, so the webview hands JavaScript an `ArrayBuffer`
/// with no parse step (tauri 2.13.0 `ipc/protocol.rs`, `scripts/ipc-protocol.js`).
///
/// The failure half still returns `ApiError`, which is the point of routing
/// through `Result` rather than a status field: `toApiError()` in `commands.ts`
/// keeps working, so the viewer's refusal card gets the same
/// `messageKey`/`recovery` contract as every other command.
#[tauri::command]
async fn repo_image_bytes(
    state: State<'_, AppState>,
    repo_id: String,
    path: String,
    side: git_core::api::ImageSideDto,
    rev: Option<String>,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let bytes = request::timed("repo_image_bytes", Some(&owner), &request_id, move || {
        blocking_read(move || router.image_bytes(&repo_id, &path, side, rev.as_deref()))
    })
    .await?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// Stage or unstage paths. The answer is the full [`git_core::api::Snapshot`], so it is a framed lane: a
/// working tree with tens of thousands of changes is exactly the payload the cap exists for.
#[tauri::command]
async fn repo_stage(
    state: State<'_, AppState>,
    repo_id: String,
    paths: Vec<String>,
    stage: bool,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed("repo_stage", Some(&owner), &request_id, move || {
        blocking_write(move || router.stage(&repo_id, &paths, stage))
    })
    .await?;
    framed(&state, Some(owner), answer).await
}

#[tauri::command]
async fn repo_ignore(
    state: State<'_, AppState>,
    repo_id: String,
    paths: Vec<String>,
    target: git_core::api::IgnoreTargetDto,
    request_id: request::RequestId,
) -> Result<IgnoreResultDto, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    request::timed("repo_ignore", Some(&owner), &request_id, move || {
        blocking_write(move || router.ignore(&repo_id, &paths, target))
    })
    .await
}

/// Read-only ignored-path listing (DESIGN.md 2.11.1). Named `repo_list_ignored`
/// rather than `repo_ignored_files` because the verb matches the command enum
/// (`RepoCommand::ListIgnored`): the palette, the dispatcher and the IPC layer
/// must spell the same operation the same way.
#[tauri::command]
async fn repo_list_ignored(
    state: State<'_, AppState>,
    repo_id: String,
    request_id: request::RequestId,
) -> Result<IgnoredListDto, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    request::timed("repo_list_ignored", Some(&owner), &request_id, move || {
        blocking_read(move || router.list_ignored(&repo_id))
    })
    .await
}

/// Read one ignore file's body for the editor (DESIGN.md gap ④). Verb matches
/// the command enum (`RepoCommand::ReadIgnore`), same naming rule as
/// `repo_list_ignored` above.
///
/// Framed because `body` is the whole file and the read lane applies no size ceiling of its own:
/// a `.gitignore` is normally a few hundred bytes, but a repository-wide ignore file generated by
/// a tool is a real artifact, and an editor that silently truncated it would be a corruption
/// the user cannot see.
#[tauri::command]
async fn repo_read_ignore(
    state: State<'_, AppState>,
    repo_id: String,
    address: String,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed("repo_read_ignore", Some(&owner), &request_id, move || {
        blocking_read(move || router.read_ignore_file(&repo_id, &address))
    })
    .await?;
    framed(&state, Some(owner), answer).await
}

/// Replace one ignore file's body, gated on the staleness token from the read
/// (DESIGN.md gap ④). Verb matches `RepoCommand::SaveIgnore`.
///
/// Framed for the same reason as the read: the answer echoes the saved file, so it inherits the
/// file's size rather than the request's.
#[tauri::command]
async fn repo_save_ignore(
    state: State<'_, AppState>,
    repo_id: String,
    address: String,
    body: String,
    token: Option<String>,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed("repo_save_ignore", Some(&owner), &request_id, move || {
        blocking_write(move || router.save_ignore_file(&repo_id, &address, &body, token.as_deref()))
    })
    .await?;
    framed(&state, Some(owner), answer).await
}

/// Read one worktree file for the inline editor (DESIGN.md 2.3 「✎ 编辑」). Verb
/// matches the command enum (`RepoCommand::ReadFile`), same naming rule as
/// `repo_read_ignore` above.
///
/// The most strongly required lane in the host: the read gate is
/// [`git_core::ports::WORKTREE_READ_LIMIT`] — a content-size limit, not a message-size one — so
/// an under-limit file is up to two orders of magnitude over one message.
#[tauri::command]
async fn repo_read_file(
    state: State<'_, AppState>,
    repo_id: String,
    path: String,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed("repo_read_file", Some(&owner), &request_id, move || {
        blocking_read(move || router.read_file_body(&repo_id, &path))
    })
    .await?;
    framed(&state, Some(owner), answer).await
}

/// Write one worktree file from the inline editor (DESIGN.md 2.3). Verb matches
/// `RepoCommand::SaveFile`. The parameters are the read answer's facts and
/// choices, not a patch: a whole-file replace is what makes an unchanged save
/// write the file back unchanged, and it is the shape that lets the staleness
/// token mean "the bytes you were shown".
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn repo_save_file(
    state: State<'_, AppState>,
    repo_id: String,
    path: String,
    text: String,
    terminator: EditTerminatorDto,
    final_newline: EditFinalNewlineDto,
    bom: bool,
    eol: EolProfileDto,
    token: Option<String>,
    request_id: request::RequestId,
) -> Result<WorktreeFileSaveDto, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    request::timed("repo_save_file", Some(&owner), &request_id, move || {
        blocking_write(move || {
            router.save_file_body(
                &repo_id,
                &path,
                &text,
                terminator,
                final_newline,
                bom,
                eol,
                token.as_deref(),
            )
        })
    })
    .await
}

#[tauri::command]
async fn repo_delete_untracked(
    state: State<'_, AppState>,
    repo_id: String,
    paths: Vec<String>,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed(
        "repo_delete_untracked",
        Some(&owner),
        &request_id,
        move || blocking_write(move || router.delete_untracked(&repo_id, &paths)),
    )
    .await?;
    framed(&state, Some(owner), answer).await
}

#[tauri::command]
async fn repo_reveal(
    state: State<'_, AppState>,
    repo_id: String,
    path: String,
    request_id: request::RequestId,
) -> Result<String, ApiError> {
    let router = state.router.clone();
    // Read lane, one submission. `RepoRouter::reveal` is a session read — a `RepoPath`
    // validation and a join against the root the session already holds — and the spawn
    // afterwards returns once the child exists, so the whole handler costs one lock plus
    // one syscall. The lane choice is what the second half of that sentence decides: on
    // the write lane, 「在文件管理器中显示」 would queue behind whatever commit is running
    // and appear frozen for its whole duration, and a context-menu item has no business
    // waiting behind a repository mutation it does not participate in.
    let owner = repo_id.clone();
    request::timed("repo_reveal", Some(&owner), &request_id, move || {
        blocking_read(move || {
            let absolute = router.reveal(&repo_id, &path)?;
            open_in_file_manager(&absolute);
            Ok(absolute)
        })
    })
    .await
}

/// Reveals an *absolute* path in the OS file manager without a repository
/// session (2.12.2 「最近仓库 → 在文件管理器中显示」: the context menu runs on a
/// recents row that was never opened, so there is no `repo_id` to route through).
///
/// The session gate is deliberately absent: `repo_reveal` needs one because it
/// resolves *repo-relative* paths and must not escape the working tree; this
/// command takes an absolute path the UI already displays on the row, hands it to
/// the file manager read-only, and changes nothing on disk. Existence is still
/// checked — a stale recents entry (folder moved or deleted since it was recorded)
/// must surface the same `router.invalid_path` card the rest of the shell shows,
/// not a silently spawning `explorer` on a dead path.
///
/// `async` because every command in this shell is: the stat, the canonicalise and the
/// spawn all run on the shell pool rather than inline, because an async command body
/// runs on a runtime worker thread and 4.12.3 asks the handler to validate and dispatch
/// only. A dead network mount is the case that matters — `explorer` waits on the target
/// folder, and inline here that stall would be paid by every other command queued on the
/// same worker, which is exactly the 「避免饿死运行时」 the clause names.
#[tauri::command]
async fn path_reveal(path: String, request_id: request::RequestId) -> Result<String, ApiError> {
    request::timed("path_reveal", None, &request_id, move || {
        blocking(move || {
            let parsed = std::path::Path::new(&path);
            if std::fs::metadata(parsed).is_err() {
                return Err(ApiError::invalid_path(path));
            }
            let absolute = parsed
                .canonicalize()
                .unwrap_or_else(|_| parsed.to_path_buf())
                .display()
                .to_string();
            open_in_file_manager(&absolute);
            Ok(absolute)
        })
    })
    .await
}

/// Resolves the configured editor template for one repository file *without*
/// running it (2.14.4 with 4.10 "模板命令执行前展示完整命令"): the UI shows the
/// returned command line and only then calls `repo_open_external`, so what the
/// user confirmed and what starts cannot drift apart.
#[tauri::command]
async fn tool_preview(
    state: State<'_, AppState>,
    repo_id: String,
    path: String,
    line: Option<u64>,
    request_id: request::RequestId,
) -> Result<ToolLaunchDto, ApiError> {
    let router = state.router.clone();
    let tools = current_tools(&state.tools);
    let owner = repo_id.clone();
    // Read lane, not the shell pool: `resolve_editor` opens a session on the repository,
    // and a session is the thing the mutation lane exists to keep away from.
    request::timed("tool_preview", Some(&owner), &request_id, move || {
        blocking_read(move || {
            let absolute = resolve_editor(&router, &repo_id, &path)?;
            // Previewed through the pure lane, so a wrapper that would be refused at
            // launch is refused for the preview too (4.10).
            let display = tool_lane::preview_command(
                tools.external_editor.as_deref(),
                &target_for(&absolute, line),
            )
            .map_err(|error| launch_error(tool_lane::ToolKind::Editor, error))?;
            Ok(ToolLaunchDto { command: display })
        })
    })
    .await
}

#[tauri::command]
async fn repo_open_external(
    state: State<'_, AppState>,
    repo_id: String,
    path: String,
    line: Option<u64>,
    request_id: request::RequestId,
) -> Result<ToolLaunchDto, ApiError> {
    let router = state.router.clone();
    let tools = current_tools(&state.tools);
    let owner = repo_id.clone();
    // Read lane for the same reason as `tool_preview`: the path comes from a repository
    // session. The spawn itself is shell work, but it cannot start before the session
    // answers, and one submission per press is cheaper than splitting the handler.
    request::timed("repo_open_external", Some(&owner), &request_id, move || {
        blocking_read(move || {
            let absolute = resolve_editor(&router, &repo_id, &path)?;
            let command = command_for(&tools, &absolute, line)?;
            Ok(ToolLaunchDto {
                command: spawn_tool(&command)?,
            })
        })
    })
    .await
}
/// Extensions a bare template word can resolve to when it has none.
///
/// Mirrors how the OS resolves a name, because a preview that claimed "found" for
/// a program the OS cannot find would be a lie: Windows appends the extensions from
/// `PATHEXT` (falling back to the default `cmd` documents), POSIX needs none.
/// Reads the environment, so it lives here rather than in the pure lane (4.12.2).
fn executable_suffixes() -> Vec<String> {
    if cfg!(windows) {
        let raw = std::env::var_os("PATHEXT")
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD;.VBS;.VBE;.JS;.JSE;.WSF;.WSH;.MSC".to_string());
        raw.split(';')
            .filter(|ext| !ext.is_empty())
            .map(|ext| ext.to_ascii_lowercase())
            .collect()
    } else {
        vec![String::new()]
    }
}

/// Whether a template program exists, checked the way a spawn would check it: an
/// absolute path must be a file, a bare name is searched on `PATH` with the
/// platform extensions applied. Display-only, so an unreadable directory is simply
/// not a hit rather than an error.
fn program_is_available(program: &std::ffi::OsStr) -> bool {
    let name = std::path::Path::new(program);
    if name.is_absolute() || name.components().count() > 1 {
        return name.is_file();
    }
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    let suffixes = executable_suffixes();
    let stem = name.as_os_str().to_string_lossy().into_owned();
    let has_extension = std::path::Path::new(&stem).extension().is_some();
    std::env::split_paths(&path).any(|dir| {
        suffixes.iter().any(|ext| {
            let candidate = if has_extension {
                dir.join(&stem)
            } else {
                dir.join(format!("{stem}{ext}"))
            };
            candidate.is_file()
        })
    })
}

/// Expands one `{ENV}` marker path from the table of 2.14.4. A marker whose
/// variable is unset (the usual case for `PROGRAMFILES(X86)` on a 32-bit system)
/// yields None so the caller skips the row instead of probing a relative path.
fn expand_candidate_path(marker: &str) -> Option<std::path::PathBuf> {
    let mut out = std::ffi::OsString::new();
    for part in tool_lane::candidate_parts(marker) {
        match part {
            tool_lane::CandidatePart::Literal(text) => out.push(text),
            tool_lane::CandidatePart::Env(variable) => {
                let value = std::env::var_os(variable)?;
                out.push(value);
            }
        }
    }
    (!out.is_empty()).then_some(std::path::PathBuf::from(out))
}

/// Auto-detection for the settings page (2.14.4 自动检测常见工具). Probing the file
/// system is the shell's job; the table, the marker syntax and the template shape
/// all come from the pure lane, so what is detected is exactly what validates.
#[tauri::command]
async fn tools_detect(request_id: request::RequestId) -> Result<Vec<ToolCandidateDto>, ApiError> {
    request::timed("tools_detect", None, &request_id, || {
        blocking(|| {
            let mut found: Vec<ToolCandidateDto> = Vec::new();
            for row in tool_lane::TOOL_CANDIDATES {
                let paths: &[&str] = if cfg!(windows) {
                    row.windows
                } else {
                    row.posix
                };
                let mut hit: Option<std::path::PathBuf> = None;
                for marker in paths {
                    if let Some(path) = expand_candidate_path(marker) {
                        if path.is_file() {
                            hit = Some(path);
                            break;
                        }
                    }
                }
                // PATH is consulted only after the documented install directories, so a
                // shim in a temporary directory does not shadow the machine-wide install.
                if hit.is_none() {
                    for name in row.path_names {
                        if program_is_available(std::ffi::OsStr::new(name)) {
                            hit = Some(std::path::PathBuf::from(name));
                            break;
                        }
                    }
                }
                if let Some(program) = hit {
                    let text = program.to_string_lossy().into_owned();
                    found.push(ToolCandidateDto {
                        name: row.name.to_string(),
                        kind: match row.kind {
                            tool_lane::ToolKind::Editor => ToolKindDto::Editor,
                            tool_lane::ToolKind::Diff => ToolKindDto::Diff,
                            tool_lane::ToolKind::Merge => ToolKindDto::Merge,
                            tool_lane::ToolKind::Terminal => ToolKindDto::Terminal,
                        },
                        program: text.clone(),
                        template: tool_lane::candidate_template(row, &text),
                    });
                }
            }
            Ok(found)
        })
    })
    .await
}

/// Validates a template the user is editing and returns the exact command line it
/// produces against a sample target (2.14.4 「测试」). Nothing is spawned: testing a
/// template must not open an editor on a random file, and 4.10 forbids running
/// anything from a context that has no trusted repository behind it.
#[tauri::command]
async fn tools_check(
    template: String,
    request_id: request::RequestId,
) -> Result<ToolCheckDto, ApiError> {
    request::timed("tools_check", None, &request_id, move || {
        blocking(move || {
            let target = tool_lane::sample_target();
            let template = tool_lane::configured_template(Some(&template))
                .ok_or(tool_lane::ToolLaunchError::Missing)
                .map_err(|error| launch_error(tool_lane::ToolKind::Editor, error))?;
            let command = tool_lane::resolve_command(template, &target)
                .map_err(|error| launch_error(tool_lane::ToolKind::Editor, error))?;
            Ok(ToolCheckDto {
                program_found: program_is_available(command.program()),
                // Same flattening the launch applies, so the tested line and the
                // launched line are the same string (4.10).
                command: plan_launch(&command)?.2,
            })
        })
    })
    .await
}

#[tauri::command]
async fn repo_rollback(
    state: State<'_, AppState>,
    repo_id: String,
    paths: Vec<String>,
    delete_added: bool,
    request_id: request::RequestId,
) -> Result<RollbackResultDto, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    request::timed("repo_rollback", Some(&owner), &request_id, move || {
        blocking_write(move || router.rollback(&repo_id, &paths, delete_added))
    })
    .await
}

#[tauri::command]
async fn repo_commit(
    state: State<'_, AppState>,
    repo_id: String,
    message: String,
    paths: Vec<String>,
    amend: bool,
    amend_options: Option<AmendOptionsDto>,
    options: Option<CommitOptionsDto>,
    _channel: Channel<ShellEvent>,
    request_id: request::RequestId,
) -> Result<CommitResultDto, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    request::timed("repo_commit", Some(&owner), &request_id, move || {
        blocking_write(move || {
            router.commit(
                &repo_id,
                &message,
                &paths,
                amend,
                amend_options,
                options.unwrap_or_default(),
            )
        })
    })
    .await
}

#[tauri::command]
async fn repo_commit_and_push(
    state: State<'_, AppState>,
    repo_id: String,
    message: String,
    paths: Vec<String>,
    amend: bool,
    amend_options: Option<AmendOptionsDto>,
    options: Option<CommitOptionsDto>,
    _channel: Channel<ShellEvent>,
    request_id: request::RequestId,
) -> Result<CommitAndPushResultDto, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    request::timed(
        "repo_commit_and_push",
        Some(&owner),
        &request_id,
        move || {
            blocking_write(move || {
                router.commit_and_push(
                    &repo_id,
                    &message,
                    &paths,
                    amend,
                    amend_options,
                    options.unwrap_or_default(),
                )
            })
        },
    )
    .await
}

/// History-dropdown messages. Framed even though the count is clamped to
/// [`git_core::app::RECENT_MESSAGES_LIMIT`]: the clamp bounds how *many* messages come back, not
/// how long each one is, and a commit message is free text with no byte ceiling in git. Twenty
/// 60 KB messages would exceed one message, and the dropdown would show a truncated history
/// rather than the honest descriptor-and-pull path.
#[tauri::command]
async fn repo_recent_messages(
    state: State<'_, AppState>,
    repo_id: String,
    limit: u32,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed(
        "repo_recent_messages",
        Some(&owner),
        &request_id,
        move || blocking_read(move || router.recent_messages(&repo_id, limit)),
    )
    .await?;
    framed(&state, Some(owner), answer).await
}

#[tauri::command]
async fn repo_checkout_branch(
    state: State<'_, AppState>,
    repo_id: String,
    name: String,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed(
        "repo_checkout_branch",
        Some(&owner),
        &request_id,
        move || blocking_write(move || router.checkout_branch(&repo_id, &name)),
    )
    .await?;
    framed(&state, Some(owner), answer).await
}

/// Pre-checked checkout (DESIGN.md 2.10.4): returns the blocked list instead of
/// sending a command git would refuse, so the shell can offer a fix.
///
/// Framed for both arms: `Blocked` carries a path list that is capped in count but not in bytes,
/// and `Switched` carries a full [`git_core::api::Snapshot`].
#[tauri::command]
async fn repo_checkout_branch_smart(
    state: State<'_, AppState>,
    repo_id: String,
    name: String,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed(
        "repo_checkout_branch_smart",
        Some(&owner),
        &request_id,
        move || blocking_write(move || router.checkout_branch_smart(&repo_id, &name)),
    )
    .await?;
    framed(&state, Some(owner), answer).await
}

/// Smart Checkout: stash the blocking work, switch, bring it back (2.10.4).
#[tauri::command]
async fn repo_checkout_branch_stash(
    state: State<'_, AppState>,
    repo_id: String,
    name: String,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed(
        "repo_checkout_branch_stash",
        Some(&owner),
        &request_id,
        move || blocking_write(move || router.checkout_branch_stashing(&repo_id, &name)),
    )
    .await?;
    framed(&state, Some(owner), answer).await
}

/// Discard Checkout: drop the blocking work, then switch (2.10.4). Destructive;
/// the shell confirms first (behavior.confirmDangerousActions).
#[tauri::command]
async fn repo_checkout_branch_discard(
    state: State<'_, AppState>,
    repo_id: String,
    name: String,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed(
        "repo_checkout_branch_discard",
        Some(&owner),
        &request_id,
        move || blocking_write(move || router.checkout_branch_discarding(&repo_id, &name)),
    )
    .await?;
    framed(&state, Some(owner), answer).await
}

/// Unstage Checkout: move the staged removals the refusal names back into the
/// working state, then switch (2.10.4 「已暂存的删除」). Not destructive — only the index
/// moves — so it carries no confirmation gate; the stash verb is refused for these rows
/// because popping them loses the removal.
#[tauri::command]
async fn repo_checkout_branch_unstage(
    state: State<'_, AppState>,
    repo_id: String,
    name: String,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let owner = repo_id.clone();
    let answer = request::timed(
        "repo_checkout_branch_unstage",
        Some(&owner),
        &request_id,
        move || blocking_write(move || router.checkout_branch_unstaging(&repo_id, &name)),
    )
    .await?;
    framed(&state, Some(owner), answer).await
}

/// Single typed entry point for the M4/M5 command registry (DESIGN.md 4.12.4).
/// `command` is the tagged `RepoCommand` union; results are the serialized DTO.
///
/// Framed because this one lane carries most of the uncapped answers in the
/// product: the log pages, commit details, branch trees, stash lists, conflict
/// previews and remote listings all leave `RepoRouter::dispatch` as a
/// `serde_json::Value` whose size is a property of the user's repository, not of
/// the code (DESIGN.md 4.10 「单条消息上限 1MB，超出分块」). Under 1 MiB the reply is
/// the same JSON text it always was, so the ~140 UI call sites are untouched.
///
/// `request_id` is DESIGN.md 4.12.4's 「统一信封 `{ requestId, command }」 arriving as a
/// sibling argument rather than inside the envelope object, for two reasons that are
/// about the transport, not taste. Tauri deserializes the argument object key by key
/// from camelCase names, so an absent key costs nothing — which means every existing call
/// site keeps working untouched, and a caller opts in by adding one key. And it cannot come
/// back on the reply: `ipc::Response` has no header a handler could set, the ~111 command
/// fns build their own response bodies, and adding a field to `ApiError` would put a
/// correlation id in front of users as part of an error contract it does not belong to. The
/// id is therefore one-way, from the UI that minted it, and the UI keeps its own copy to
/// show in the failure dialog.
///
/// The argument is a [`request::RequestId`], not an `Option<String>`, so the vetting lives
/// in the type that every handler reads it through; see that module for why a rejected id
/// means "no id" rather than a failed command.
#[tauri::command]
async fn repo_dispatch(
    state: State<'_, AppState>,
    command: git_core::api::RepoCommand,
    request_id: request::RequestId,
) -> Result<tauri::ipc::Response, ApiError> {
    let router = state.router.clone();
    let tag = git_core::api::command_tags::command_tag(&command);
    // The unmasked id, taken before `command` moves: the vault keys a parked
    // transfer by repository so `close` can reap it, and the reaper compares
    // against the id it closed.
    let owner = git_core::api::command_tags::command_repo_id(&command).map(str::to_string);
    // The lane is chosen before `command` moves, from the table beside the enum
    // (`command_tags::command_lane`) rather than from a list here: a command added to
    // `RepoCommand` must fail to compile rather than default into the shared pool, and the
    // rule it is classified by (non-destructive, no network, bounded by this machine) is a
    // property of the command, not of this handler.
    let lane = git_core::api::command_tags::command_lane(&command);
    // The clock stops with the repository work, before the answer is measured: 「每条命令一个
    // tracing span」 is about the work the engine did, not about the extra step that decides
    // whether the reply fits in one message — hence the `?` outside the seam.
    let answer = request::timed_dispatch(tag, owner.as_deref(), &request_id, move || {
        blocking_on(lane, move || router.dispatch(command))
    })
    .await?;
    framed(&state, owner, answer).await
}

/// Pulls frame `seq` of a parked answer (DESIGN.md 4.10 「超出分块」, the pull half of
/// [`git_core::app::frames`]).
///
/// # Why this lane answers `Raw` when every framed answer answers `Json`
///
/// The body is a frame — magic, header, CRC, then payload bytes that are a slice of arbitrary
/// file content. It is not UTF-8 by contract, so the JSON arm would have to invent a text form
/// (base64 costs a third of the budget; a lossy `String` corrupts it). `InvokeResponseBody::Raw`
/// is the arm the runtime reserves for exactly this, and the frame already carries its own length
/// and checksum, so the transport needs to add nothing.
///
/// # Why the answer is a response and not a channel
///
/// A `Channel<tauri::ipc::Response>` would deliver an `ArrayBuffer` on every platform, whereas a
/// raw *response* is an `ArrayBuffer` where the invoke transport carries binary (Windows, Linux,
/// Android) and a JSON number array on macOS/iOS, where the invoke reply path is text-only
/// (tauri 2.13.0 `ipc/protocol.rs`, the `InvokeResponse::Ok(InvokeResponseBody::Raw(_))` arm).
/// The response wins anyway: the UI's one decode has to accept both shapes either way (an
/// `ArrayBufferView` also arrives from some runtimes), the extra channel parameter would be
/// carried by every pull call for no user-visible gain, and a plain response keeps the runtime's
/// own request/response pairing and cancellation instead of a second, self-managed one. The cost
/// is real but bounded and one-sided — on macOS a 1 MiB frame arrives as a million-element JSON
/// array — and it buys a surface with no state to leak.
///
/// # Why no repository argument
///
/// The token is the whole address: the vault already records the owning repository, so an id
/// here would be a second, checkable-but-redundant statement of the same fact — and a request
/// that names another repository's token must fail as an unknown token, not as a mismatch.
#[tauri::command]
async fn repo_frame_chunk(
    state: State<'_, AppState>,
    token: String,
    seq: u32,
) -> Result<tauri::ipc::Response, ApiError> {
    let vault = state.router.frames();
    // No `blocking`: a pull copies at most one frame's bytes out of a mutex, which is a memory
    // move, not the kind of work the blocking pool exists to absorb. Sending it to the pool
    // would add a handoff to the most frequent call in the product.
    let frame = vault
        .pull(&token, seq)
        .map_err(|error| error.to_api_error())?;
    Ok(tauri::ipc::Response::new(frame))
}

/// Tells the host a pulled answer is finished with, so its bytes stop counting against the
/// transfer budget before the byte budget or a repository close reclaims them.
///
/// Always `Ok`: the release is a courtesy, and the two ways it can find nothing (the entry was
/// already evicted, or the UI is releasing after the repository closed) are races the UI cannot
/// prevent and cannot act on. Surfacing them would turn a harmless timing difference into an
/// error dialog about an operation the user already watched succeed.
#[tauri::command]
async fn repo_frame_release(state: State<'_, AppState>, token: String) -> Result<(), ApiError> {
    let vault = state.router.frames();
    if !vault.release_token(&token) {
        tracing::debug!(token, "frame release found nothing parked");
    }
    Ok(())
}

fn open_in_file_manager(absolute: &str) {
    #[cfg(target_os = "windows")]
    {
        // Argument array, no shell interpolation. `/select,` must be a single
        // argument with the path, otherwise explorer splits on spaces.
        let _ = std::process::Command::new("explorer")
            .arg(format!("/select,{absolute}"))
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg("-R")
            .arg(absolute)
            .spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let parent = std::path::Path::new(absolute)
            .parent()
            .map(|path| path.to_path_buf())
            .unwrap_or_else(|| std::path::PathBuf::from("/"));
        let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
    }
}

/// CREATE_NO_WINDOW: neither a git child nor a tool wrapper may flash a console.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn current_tools(
    handle: &Arc<Mutex<git_core::settings::ToolSettings>>,
) -> git_core::settings::ToolSettings {
    handle
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// Applies the tool templates from a settings document (2.14.4). Mirrors
/// `apply_git_program`: startup and every save go through the same function so
/// both paths behave identically (2.13.1).
fn apply_tool_settings(
    handle: &Arc<Mutex<git_core::settings::ToolSettings>>,
    settings: &git_core::settings::ToolSettings,
) {
    let mut guard = handle
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = settings.clone();
}

/// A template failure names the setting to fix, which is the only actionable
/// context this error can carry (2.10.4).
fn launch_error(kind: tool_lane::ToolKind, error: tool_lane::ToolLaunchError) -> ApiError {
    ApiError::new("tools.launch", error.message_key()).with_context(kind.settings_key())
}

/// Absolute path of a repository file, taken through the trust gate. Every external
/// tool call starts here, so an untrusted repository never reaches a program chosen
/// from a user template (2.13.2, 4.10).
fn resolve_editor(router: &RepoRouter, repo_id: &str, path: &str) -> Result<String, ApiError> {
    router.tool_path(repo_id, path)
}

/// Absolute path plus an optional line number: the placeholder target every
/// external tool call resolves against.
fn target_for(absolute: &str, line: Option<u64>) -> tool_lane::ToolTarget {
    let path = std::path::Path::new(absolute);
    match line {
        Some(line) => tool_lane::ToolTarget::with_line(path, line),
        None => tool_lane::ToolTarget::file(path),
    }
}

/// Configured template plus target turned into an argument array (4.10). A blank
/// setting is a configuration problem, not a launch failure, and says so.
fn command_for(
    tools: &git_core::settings::ToolSettings,
    absolute: &str,
    line: Option<u64>,
) -> Result<tool_lane::ToolCommand, ApiError> {
    let kind = tool_lane::ToolKind::Editor;
    let template = tool_lane::configured_template(tools.external_editor.as_deref())
        .ok_or(tool_lane::ToolLaunchError::Missing)
        .map_err(|error| launch_error(kind, error))?;
    tool_lane::resolve_command(template, &target_for(absolute, line))
        .map_err(|error| launch_error(kind, error))
}

/// Program, arguments and display line for a resolved command. Flattening happens
/// exactly once, so the confirmation dialog and the spawn cannot disagree.
fn plan_launch(
    command: &tool_lane::ToolCommand,
) -> Result<(std::ffi::OsString, Vec<String>, String), ApiError> {
    let program = command.program();
    if !tool_lane::is_cmd_wrapper(program) {
        let args = command
            .args()
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        return Ok((program.to_os_string(), args, command.display()));
    }
    let line = tool_lane::wrapper_command_line(program, command.args())
        .map_err(|error| launch_error(tool_lane::ToolKind::Editor, error))?;
    Ok((
        std::ffi::OsString::from(tool_lane::CMD_EXE),
        vec![
            "/d".to_string(),
            "/s".to_string(),
            "/c".to_string(),
            line.clone(),
        ],
        format!("{} /d /s /c {line}", tool_lane::CMD_EXE),
    ))
}

/// Detached spawn returning the command line that was started. Detached on
/// purpose: the editor owns the user's attention and a Git client must not block
/// on it closing.
fn spawn_tool(command: &tool_lane::ToolCommand) -> Result<String, ApiError> {
    let (program, args, display) = plan_launch(command)?;
    let mut process = std::process::Command::new(program);
    process.args(&args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        process.creation_flags(CREATE_NO_WINDOW);
    }
    match process.spawn() {
        Ok(_) => Ok(display),
        // The command line is the actionable context: it is what the user just
        // confirmed, so a failed spawn reports exactly that (2.10.4).
        Err(_) => {
            Err(ApiError::new("tools.launch_failed", "tools.launch_failed").with_context(display))
        }
    }
}

pub(crate) fn cache_dir() -> std::path::PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CACHE_HOME").map(std::path::PathBuf::from))
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".cache"))
        })
        .unwrap_or_else(std::env::temp_dir);
    base.join("ai-git").join("cache")
}

pub(crate) fn config_path() -> std::path::PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from))
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config"))
        })
        .unwrap_or_else(std::env::temp_dir);
    base.join("ai-git").join("settings.json")
}

/// Point the shared handle at the configured executable. An empty setting means
/// PATH, and a PATH without git falls back to a known install location instead of
/// shipping a client with no git at all (DESIGN.md 4.10 "启动探测 PATH → 常见安装
/// 路径"). Used at startup and after every settings save so both paths behave
/// identically (2.13.1).
fn apply_git_program(handle: &GitProgram, configured: Option<&str>) {
    let blank = configured.map(str::trim).unwrap_or_default().is_empty();
    cli_lane::set_program(handle, configured);
    if blank {
        if let Some(found) = cli_lane::discover() {
            cli_lane::set_program(handle, Some(found.to_string_lossy().as_ref()));
        }
    }
}

fn config_dir() -> std::path::PathBuf {
    config_path()
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir)
}

/// Why a settings document could not be turned into `Settings`.
///
/// The two UI-facing callers need this split rather than one error, because they
/// disagree about exactly one answer: a file that is not there. For the live
/// document that is a first run and the answer is the defaults; for an import it
/// is "the file you picked is gone" and the answer is an error the user has to see
/// before they believe an import succeeded.
enum SettingsRead {
    Loaded(git_core::settings::Settings),
    /// No document at that path.
    Absent,
    Refused(ApiError),
}

/// Stats a settings document through [`git_core::settings::SETTINGS_DOCUMENT_MAX_BYTES`],
/// then parses what it read.
///
/// Every read of this document goes through here — that is the point. A ceiling
/// that one caller skips is a ceiling that holds only until the next command is
/// added, and the settings paths are exactly the ones a future feature will add
/// (the export dialog already reads a second, user-chosen path). The refusal is
/// produced from the `stat`, so an oversized document never allocates; see the
/// constant's derivation for why the number is what it is.
fn read_settings_document(path: &std::path::Path) -> SettingsRead {
    use git_core::settings::SettingsDocument;
    match git_core::settings::read_settings_document(path) {
        SettingsDocument::Text(text) => git_core::settings::Settings::load(&text)
            .map(SettingsRead::Loaded)
            .map_err(|error| {
                ApiError::new("settings.parse", error.message_key()).with_context(error.to_string())
            })
            .unwrap_or_else(SettingsRead::Refused),
        SettingsDocument::Absent => SettingsRead::Absent,
        SettingsDocument::NotAFile => SettingsRead::Refused(
            ApiError::new("settings.io", "settings.io").with_context(path.display().to_string()),
        ),
        SettingsDocument::OverCap { length, cap } => SettingsRead::Refused(
            ApiError::new(
                git_core::settings::SETTINGS_OVER_CAP_KEY,
                git_core::settings::SETTINGS_OVER_CAP_KEY,
            )
            .with_context(format!(
                "{} > {}",
                git_core::settings::format_document_size(length),
                git_core::settings::format_document_size(cap as u64)
            )),
        ),
    }
}

#[tauri::command]
async fn settings_load(
    request_id: request::RequestId,
) -> Result<git_core::settings::Settings, ApiError> {
    request::timed("settings_load", None, &request_id, || {
        blocking(|| match read_settings_document(&config_path()) {
            SettingsRead::Loaded(settings) => Ok(settings),
            // A missing document is the state of a first run, not a failure.
            SettingsRead::Absent => Ok(git_core::settings::Settings::default()),
            SettingsRead::Refused(error) => Err(error),
        })
    })
    .await
}

/// Startup git probe (4.10 "启动探测 git.exe ... 缓存路径与版本"): reports the
/// executable in use, its version and whether it meets the minimum.
///
/// Read lane despite touching no repository: it execs git, and 4.12.3's prohibition is
/// on the exec, not on the session. The first call pays for a real `git --version`;
/// after that [`cli_lane::probe_handle`] answers from the adapter's process-wide probe
/// cache, so the lane costs one worker for the moment the app starts and nothing after.
#[tauri::command]
async fn git_probe(
    state: State<'_, AppState>,
    request_id: request::RequestId,
) -> Result<GitProbeDto, ApiError> {
    let program = state.git.clone();
    request::timed("git_probe", None, &request_id, move || {
        blocking_read(move || Ok(cli_lane::probe_handle(&program)))
    })
    .await
}

/// Capabilities of the git in use (lfs / ssh / gpg / credential helper), for
/// the settings page (DESIGN.md 4.10 "能力探测 ... 在设置页可见").
///
/// Same reasoning as [`git_probe`], with a larger first-call cost: several config reads
/// plus a `git lfs version`, all cached by the adapter. The settings page is the panel
/// that repaints from it, which makes it read work on both tests the lane rule uses.
#[tauri::command]
async fn git_capabilities(
    state: State<'_, AppState>,
    request_id: request::RequestId,
) -> Result<GitCapabilitiesDto, ApiError> {
    let handle = state.git.clone();
    request::timed("git_capabilities", None, &request_id, move || {
        blocking_read(move || Ok(cli_lane::capabilities_of(&handle)))
    })
    .await
}

/// Push one document's policies onto the live engine — the 「保存后立即生效」 set.
///
/// Extracted from `settings_save` because a second caller needs the identical list:
/// a startup read that was refused leaves the engine on defaults, and the user's
/// recovery from the settings dialog has to put the real values back in force *now*,
/// not after a restart. A retry that only re-read the file would leave the banner's
/// own promise false, which is worse than no promise.
///
/// One list, two callers, because the pair `settings_save` / `settings_reload`
/// disagreeing about *which* policies travel is exactly the defect the comments
/// below each push already guard against (a settings page showing one policy while
/// repositories act on another). The tab cap uses the mid-session setter rather than
/// the startup builder: shrinking has to re-decide residency immediately.
fn apply_runtime_policy(
    router: &RepoRouter,
    git: &GitProgram,
    tools: &Arc<Mutex<git_core::settings::ToolSettings>>,
    settings: &git_core::settings::Settings,
) -> Result<(), ApiError> {
    router.set_protected_branches(settings.git.protected());
    // The repository overrides travel with the global list, from the same document and
    // in the same write, so no open tab can be left enforcing a list the settings page no
    // longer shows — including the tab whose override was just restored to global
    // (2.13.1 作用域 "恢复全局" has to actually take effect).
    router.set_protected_branch_overrides(settings.repository_protected_branches());
    // Trust travels with the rest of the document for the same reason (2.13.2): the
    // checkbox is a security control, so a revocation that only applied after a
    // restart would let an already-open repository keep running its own hooks while
    // the settings page shows it as untrusted.
    router.set_trusted_repositories(settings.repository_trust_decisions());
    router.set_auto_fetch(if settings.git.auto_fetch_enabled {
        Some(settings.git.auto_fetch_minutes)
    } else {
        None
    });
    router.set_run_hooks(settings.git.run_hooks);
    // 「Git 文件监听」 travels with the same list for the same reason: an already-open
    // repository must answer the switch the page shows. The direction matters more here
    // than for the hooks switch, because turning it *off* is the branch that spawns the
    // neutralising `core.fsmonitor=false` — a repository opened before this line would
    // otherwise keep running a cloned `core.fsmonitor` hook through our own status while the
    // settings page says watching is off (2.13.2).
    router.set_file_watch(settings.git.file_watch);
    // 「保存后立即生效」 also covers signing: a user who turns the switch off must not
    // get one more signed commit because the router still holds the old value.
    router.set_sign_commits(settings.git.sign_commits);
    // The CRLF guard is global rather than per-repository (2.10.5 「设置可关闭」 is a
    // user-level escape hatch, not a repository property), and it is pushed from the
    // saved document rather than read per commit so the settings page and the next
    // commit cannot disagree. `None` is a real value — "follow the repository" — so
    // turning the switch back to 跟随仓库 has to travel too.
    router.set_crlf_guard(settings.behavior.crlf_guard);
    router.set_space_guard(settings.behavior.space_guard);
    // Same authority the startup path used, so the settings page cannot show one policy
    // while open repositories act on another (2.13.1 "保存后立即生效").
    router.set_credential_policy(settings.git.credential_mode.into());
    // The tab cap too: shrinking re-decides residency right now (LRU release of
    // background tabs, 4.7), growing only changes what the next open may admit.
    router.set_ledger_capacity(settings.behavior.max_open_repos as usize)?;
    // Applies immediately: open repositories keep their sessions (2.13.1).
    apply_git_program(git, settings.git.git_path.as_deref());
    apply_tool_settings(tools, &settings.tools);
    Ok(())
}

#[tauri::command]
async fn settings_save(
    state: State<'_, AppState>,
    settings: git_core::settings::Settings,
    request_id: request::RequestId,
) -> Result<git_core::api::advanced::OkDto, ApiError> {
    let router = state.router.clone();
    let git = state.git.clone();
    let tools = state.tools.clone();
    // Mutation lane: this writes the live document and then *applies* it, and applying
    // can evict an over-cap repository (`set_ledger_capacity` closes the LRU tabs). A
    // settings save that only looks like a file write is exactly the mistake this lane
    // choice prevents — inline on a runtime thread it would hold a worker across a disk
    // write, a git discovery spawn and a session close.
    request::timed("settings_save", None, &request_id, move || {
        blocking_write(move || {
            let mut settings = settings;
            write_settings_document(&mut settings)?;
            apply_runtime_policy(&router, &git, &tools, &settings)?;
            Ok(git_core::api::advanced::OkDto::new())
        })
    })
    .await
}

/// Re-read the live document and put it back in force.
///
/// Exists for the one state the startup path leaves behind: the document was refused
/// (oversized, not a file, unparseable) so the engine started on defaults, and the
/// user has since repaired the file — restored a backup, imported an export, or fixed
/// the JSON by hand. Without this command the only way back is to restart, which is
/// precisely what a banner that says 「重试」 would be lying about.
///
/// Returns the document it applied for the same reason `settings_load` returns one:
/// the settings page has to show the values that are actually in force, and after a
/// failed load it is showing defaults. A successful reload that left the page on
/// defaults would let the user "save" the defaults over the recovered document.
///
/// A missing document is an error here even though `settings_load` treats it as a
/// first run: this command is only reachable from a banner that says a document was
/// refused, so "there is no document now either" is the answer to a retry, not a
/// success. Silently returning defaults would clear the banner while the engine stays
/// on defaults — the exact false all-clear the refusal exists to prevent.
#[tauri::command]
async fn settings_reload(
    state: State<'_, AppState>,
    request_id: request::RequestId,
) -> Result<git_core::settings::Settings, ApiError> {
    let router = state.router.clone();
    let git = state.git.clone();
    let tools = state.tools.clone();
    // Mutation lane for the same reason as [`settings_save`]: the retry applies the
    // recovered document, and applying is repository work.
    request::timed("settings_reload", None, &request_id, move || {
        blocking_write(move || {
            let settings = match read_settings_document(&config_path()) {
                SettingsRead::Loaded(settings) => settings,
                SettingsRead::Absent => {
                    return Err(ApiError::new("settings.io", "settings.io")
                        .with_context(config_path().display().to_string()))
                }
                SettingsRead::Refused(error) => return Err(error),
            };
            apply_runtime_policy(&router, &git, &tools, &settings)?;
            Ok(settings)
        })
    })
    .await
}

/// The one writer of the live settings document.
///
/// Normalizes in place so a caller that goes on to apply the values to the router
/// applies exactly what landed on disk — otherwise the settings page could show the
/// trimmed value while the engine acted on the untrimmed one. Written to a sibling
/// temp file and renamed, so a crash or a full disk leaves the previous document
/// readable rather than a half-written one that `settings_load` would report as
/// corrupt (DESIGN.md 2.13.1 「配置损坏时提示并可重置」 is about *user* edits, not
/// about losing a working file because we were interrupted mid-write).
///
/// Public to this binary only (`pub(crate)`): a second writer would eventually lose a
/// field, which is why `update.rs` dismisses a version through here instead of
/// patching the JSON itself.
pub(crate) fn write_settings_document(
    settings: &mut git_core::settings::Settings,
) -> Result<(), ApiError> {
    settings.normalize();
    let path = config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            ApiError::new("settings.io", "settings.io").with_context(error.to_string())
        })?;
    }
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, settings.to_json()).map_err(|error| {
        ApiError::new("settings.io", "settings.io").with_context(error.to_string())
    })?;
    std::fs::rename(&temp, &path).map_err(|error| {
        ApiError::new("settings.io", "settings.io").with_context(error.to_string())
    })
}

/// Where the logging plugin writes. The plugin derives the directory from the
/// application identifier, so the privacy panel has to use that identifier
/// rather than the `ai-git` folder the settings and cache live in, or it would
/// point at a directory holding no logs (DESIGN.md 2.13.1 隐私).
/// The directory the writer actually resolved at startup, decided once (see
/// [`logging::choose_log_dir`]). Every reader -- the privacy panel, "open log",
/// and the writer itself -- goes through this, so all three name the directory
/// that holds the files, not the one the OS refused (D100: one path, one truth).
static RESOLVED_LOGS_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

fn logs_dir() -> std::path::PathBuf {
    RESOLVED_LOGS_DIR
        .get_or_init(|| logging::choose_log_dir(primary_logs_dir(), fallback_logs_dir()))
        .clone()
}

/// The fallback [`logging::choose_log_dir`] steps down to when the OS refuses
/// the preferred directory (an integrity label or inherited ACL on the profile
/// folder). The temp directory is the one location every process may write
/// without configuration; it is also what `primary_logs_dir` itself falls back
/// to, in which case `choose_log_dir` recognises the equal paths and does not
/// probe or announce twice.
fn fallback_logs_dir() -> std::path::PathBuf {
    std::env::temp_dir().join(APP_IDENTIFIER).join("logs")
}

fn primary_logs_dir() -> std::path::PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CACHE_HOME").map(std::path::PathBuf::from))
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|home| std::path::PathBuf::from(home).join(".local").join("state"))
        })
        .unwrap_or_else(std::env::temp_dir);
    base.join(APP_IDENTIFIER).join("logs")
}

/// Resolves the directories the application writes into. Shared by the privacy
/// command and the reveal command so the panel and the file manager agree.
fn app_dirs() -> Vec<AppDirDto> {
    // Order is the order the privacy panel lists them in: what the user
    // edits, what explains it, and what the app keeps behind the scenes.
    [AppDirKind::Config, AppDirKind::Logs, AppDirKind::Cache]
        .into_iter()
        .map(|kind| AppDirDto {
            kind,
            label_key: kind.message_key().to_string(),
            path: match kind {
                AppDirKind::Config => config_dir(),
                AppDirKind::Logs => logs_dir(),
                AppDirKind::Cache => cache_dir(),
            }
            .to_string_lossy()
            .to_string(),
        })
        .collect()
}

/// The directories holding settings, the operation log and the log files
/// (DESIGN.md 2.13.1 隐私 "不做遥测；日志仅本地" turns into a claim the user
/// can open and check instead of a sentence in a dialog).
#[tauri::command]
async fn settings_app_dirs(request_id: request::RequestId) -> Result<Vec<AppDirDto>, ApiError> {
    request::timed("settings_app_dirs", None, &request_id, || {
        blocking(|| Ok(app_dirs()))
    })
    .await
}

/// Opens one of those directories in the platform file manager. The command
/// takes the *kind* rather than a path, so the only directories it can reach are
/// the ones the backend resolved itself, and the spawn is a constant program
/// with an argument array, never a shell line (4.10).
#[tauri::command]
async fn settings_open_dir(
    kind: AppDirKind,
    request_id: request::RequestId,
) -> Result<String, ApiError> {
    request::timed("settings_open_dir", None, &request_id, move || {
        blocking(move || {
            let dto = app_dirs()
                .into_iter()
                .find(|entry| entry.kind == kind)
                .ok_or_else(|| ApiError::new("settings.io", "settings.io"))?;
            let dir = std::path::PathBuf::from(&dto.path);
            // Both directories are created lazily by their writers; opening one that
            // does not exist yet would read as a broken button.
            std::fs::create_dir_all(&dir).map_err(|error| {
                ApiError::new("settings.io", "settings.io").with_context(error.to_string())
            })?;
            reveal_dir(&dir).map(|()| dto.path)
        })
    })
    .await
}

/// The one place this shell asks the OS for a file manager. Kept a function
/// rather than inlined at each call site because the spawn has two guarantees
/// that every caller must get: the program is a constant (never a shell line,
/// 4.10) and a failure answers with a code, never with silence.
fn reveal_dir(dir: &std::path::Path) -> Result<(), ApiError> {
    let program = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut process = std::process::Command::new(program);
    process.arg(dir);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        process.creation_flags(CREATE_NO_WINDOW);
    }
    match process.spawn() {
        // `settings.launch_failed` rather than `tools.launch_failed`: that key's
        // sentence names the *external tool* the user configured (engineMessages
        // "The external tool command could not be started"), and nothing the
        // user configured is involved when the file manager itself refuses to
        // start. Both callers are settings-family commands.
        Ok(_) => Ok(()),
        Err(_) => Err(
            ApiError::new("settings.launch_failed", "settings.launch_failed")
                .with_context(program.to_string()),
        ),
    }
}

/// Reveals the diagnostic log — the newest file when there is one, the folder
/// when there is not yet (DESIGN.md 2.12.7 「Open Log」/「Open Log File」, the
/// fourth item D90 ③ deliberately held back until file logging existed).
///
/// One command for three surfaces (Toast, task center, git console) because the
/// answer to "open the log" is one fact owned by the writer, not three UI
/// opinions about which of the retained files matters. The newest file wins
/// because it is the one containing the failure the user is reporting; the
/// folder is the fallback for a fresh install and for a `RUST_LOG` so quiet that
/// nothing was written.
///
/// The path is resolved by the backend from the same [`logs_dir`] the writer was
/// installed with — never from a UI-supplied path — so this command cannot be
/// pointed at an arbitrary folder, and the reveal is read-only.
#[tauri::command]
async fn settings_open_log(request_id: request::RequestId) -> Result<String, ApiError> {
    request::timed("settings_open_log", None, &request_id, || {
        blocking(|| {
            let dir = logs_dir();
            match logging::newest_owned_log(&dir) {
                Some(name) => {
                    let path = dir.join(name);
                    open_in_file_manager(&path.to_string_lossy());
                    Ok(path.to_string_lossy().into_owned())
                }
                // No file: the folder is the honest target, but only once it exists —
                // `reveal_dir` on a path the file manager cannot resolve reads as a
                // broken button, the same reason `settings_open_dir` creates first.
                None => {
                    std::fs::create_dir_all(&dir).map_err(|error| {
                        // The reason there is no log and the reason it cannot be opened
                        // are the same failure here, and the copy says so: a user who
                        // was told "no log yet" would keep looking for one.
                        ApiError::new("settings.dir_unwritable", "settings.dir_unwritable")
                            .with_context(error.to_string())
                    })?;
                    reveal_dir(&dir).map(|()| dir.to_string_lossy().into_owned())
                }
            }
        })
    })
    .await
}

/// Writes an export through a sibling temp file and a rename.
///
/// `settings_export` is the one path that writes a settings document the app
/// does not own, and the save dialog may already name an existing file (the OS
/// dialog is the overwrite confirmation; the dialog does not ask twice). Writing
/// straight to the destination would truncate it before the new JSON is
/// complete: a crash or a full disk would leave neither the old export nor a
/// readable new one. The rename is the same guarantee
/// [`write_settings_document`] gives the live file.
///
/// The temp name is unique per call and does not use `with_extension`: two
/// exports to the same directory must not share one scratch file, and a target
/// such as `settings.bak` must not lose its own extension in the scratch name.
fn write_settings_export(target: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    let file_name = target.file_name().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "export path has no file name",
        )
    })?;
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    let temp = parent.join(format!(
        "{}.{}.{}.tmp",
        file_name.to_string_lossy(),
        std::process::id(),
        unique.wrapping_add(sequence as u128),
    ));

    let written = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    // On Unix the temp starts at the process umask (normally 0644) rather than
    // the permissions of the file being replaced; carry them over before the
    // rename so an export overwriting a private file does not widen it.
    #[cfg(unix)]
    {
        if let Ok(metadata) = std::fs::metadata(target) {
            let _ = std::fs::set_permissions(&temp, metadata.permissions());
        }
    }
    match std::fs::rename(&temp, target) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(&temp);
            Err(error)
        }
    }
}

/// Writes the settings document to a path chosen in the save dialog
/// (DESIGN.md 2.13.1 支持 "导入/导出/恢复默认"). Receives the settings the dialog
/// is showing rather than re-reading disk, so the file matches what was on
/// screen when Export was pressed.
#[tauri::command]
async fn settings_export(
    settings: git_core::settings::Settings,
    path: String,
    request_id: request::RequestId,
) -> Result<git_core::api::advanced::OkDto, ApiError> {
    // The empty-path refusal is inside the timed region on purpose: a refusal the user
    // sees as a dialog is the answer a support thread greps for, and the check costs a
    // `trim` — nothing the clock or the lane cares about.
    request::timed("settings_export", None, &request_id, move || async move {
        let target = std::path::PathBuf::from(path.trim());
        if target.as_os_str().is_empty() {
            return Err(ApiError::new("settings.io", "settings.io"));
        }
        let mut settings = settings;
        settings.normalize();
        // Same shape as the live file: pretty JSON carrying schemaVersion, so an
        // export can be read back, hand-edited or diffed.
        let text = settings.to_json();
        blocking(move || {
            write_settings_export(&target, &text).map_err(|error| {
                ApiError::new("settings.io", "settings.io").with_context(error.to_string())
            })?;
            Ok(git_core::api::advanced::OkDto::new())
        })
        .await
    })
    .await
}

/// Reads a settings document without writing anything: the dialog shows the
/// imported values and nothing is persisted until the user presses Save, so an
/// import can always be abandoned. `Settings::load` enforces the schema gate,
/// which is what rejects a file written by a newer version.
///
/// The size gate matters most here: this is the one path that reads a file the app
/// did not write, chosen from a dialog, so the "document" can be anything the user
/// can name — a log, a database, a whole export of something else. The dialog has
/// already told them the import worked by the time a parse error would surface;
/// refusing before allocating is what keeps that claim honest.
#[tauri::command]
async fn settings_import(
    path: String,
    request_id: request::RequestId,
) -> Result<git_core::settings::Settings, ApiError> {
    request::timed("settings_import", None, &request_id, move || async move {
        let source = std::path::PathBuf::from(path.trim());
        if source.as_os_str().is_empty() {
            return Err(ApiError::new("settings.io", "settings.io"));
        }
        blocking(move || match read_settings_document(&source) {
            SettingsRead::Loaded(settings) => Ok(settings),
            // For a document the user picked, "there is nothing there" is a failure of
            // the pick, not a first run. Nothing is applied, so the dialog keeps the
            // values that were already on screen.
            SettingsRead::Absent => Err(ApiError::new("settings.io", "settings.io")
                .with_context(source.display().to_string())),
            SettingsRead::Refused(error) => Err(error),
        })
        .await
    })
    .await
}

fn main() {
    // First, before any window or thread exists, so the earliest failure a user
    // reports is on disk by the time they are asked for it (DESIGN.md 4.10
    // 「诊断日志本地轮转」). A failure here is reported on stderr and ignored:
    // losing the log must not become a reason the app will not start.
    if let Err(reason) = logging::install(logs_dir()) {
        eprintln!("[git-desktop] diagnostic log not started: {reason}");
    }
    // One handle shared by every CLI-lane adapter, so saving a new
    // settings.git.git_path applies to already-open repositories.
    let git_program: GitProgram = cli_lane::shared_program(None);
    let read_factory: ReadFactory =
        Arc::new(|path| GixRepo::open(path).map(|repo| Box::new(repo) as Box<_>));
    let read_fallback: git_core::app::ReadFallbackFactory = {
        let program = git_program.clone();
        Arc::new(move |path| Ok(Box::new(CliGit::with_handle(path, program.clone())) as Box<_>))
    };
    let write_factory: WriteFactory =
        Arc::new(|path| Git2Repo::open(path).map(|repo| Box::new(repo) as Box<_>));
    let sync_factory: SyncFactory = {
        let program = git_program.clone();
        Arc::new(move |path| Ok(Box::new(CliSync::with_handle(path, program.clone())) as Box<_>))
    };
    let detector_factory: DetectorFactory =
        Arc::new(|| Box::new(FsModuleDetector::new()) as Box<_>);
    let clone_factory: git_core::app::CloneFactory = {
        let program = git_program.clone();
        Arc::new(move || Box::new(cli_lane::GitCli::with_handle(program.clone())) as Box<_>)
    };
    // Worktree management forwards to system git, like the read fallback does, and shares
    // the same program handle so `settings.git.git_path` applies here too. It is a separate
    // factory rather than a reuse of `read_fallback` because the traits differ and because
    // availability has to be a deliberate decision: without this line the panel reports
    // `worktree.unavailable`, which is the honest message, instead of an empty list.
    let worktree_factory: git_core::app::WorktreeFactory = {
        let program = git_program.clone();
        Arc::new(move |path| Ok(Box::new(CliGit::with_handle(path, program.clone())) as Box<_>))
    };
    // Submodule Init/Update/Sync forward to system git for the reason on
    // `git_core::app::SubmoduleFactory`: no in-process engine here can carry the argv-level
    // options the lane needs, and one that could would still be executing repository-
    // authored hooks. Separate from `worktree_factory` even though both close over the
    // same handle, because the two panels must be able to report unavailable
    // independently — see `RepoSession::submodule_lane`.
    let submodule_factory: git_core::app::SubmoduleFactory = {
        let program = git_program.clone();
        Arc::new(move |path| Ok(Box::new(CliGit::with_handle(path, program.clone())) as Box<_>))
    };
    // Git LFS is the one lane whose absence is routine rather than exotic: git-lfs is a
    // separate binary, so a machine with a working git can still answer 「'lfs' is not a
    // git command」. That is why the session reports `lfs.binary_missing` instead of an
    // empty table — an empty table claims 「本仓库没有 LFS 文件」, which is a different
    // fact (DESIGN.md 2.10.4). It is still its own factory rather than a reuse of
    // `sync_factory`, even though both close over `CliSync`: a push failure and an LFS
    // object upload failure have to stay reportable as two different facts, and the LFS
    // panel has to be able to say 「没装 git-lfs」 while push still works.
    let lfs_factory: git_core::app::LfsFactory = {
        let program = git_program.clone();
        Arc::new(move |path| Ok(Box::new(CliSync::with_handle(path, program.clone())) as Box<_>))
    };

    // Load persisted settings before the router exists: the tab cap is rebuilt
    // into the ledger by `with_ledger_capacity`, which is only legal before the
    // first open, so this read must precede the construction below. The rest of
    // the early policy pushes ride the same read (see the comments on each).
    //
    // Through `read_settings_document`, so the startup read answers the same
    // questions as `settings_load` and `settings_import` — one document, three
    // readers, one size gate and one classification of "unreadable". The refusal
    // still starts the app on defaults rather than refusing to launch, which is the
    // UI's documented policy for exactly this file (App.tsx keeps the window usable
    // so the user can reach 导入); what it no longer does is pass silently, because
    // the defaults here are not neutral: `repository_trust_decisions` is empty and
    // `git.protectedBranches` is empty, so every repository arrives untrusted *and*
    // unprotected. Trust fails safe and the banner says so; the protection list
    // failing open is why the same sentence has to be visible at all, and why
    // `settings_reload` exists to put the real document back in force.
    let initial_settings = match read_settings_document(&config_path()) {
        SettingsRead::Loaded(settings) => settings,
        SettingsRead::Absent => git_core::settings::Settings::default(),
        SettingsRead::Refused(error) => {
            tracing::warn!(
                target: "settings",
                code = %error.code,
                detail = error.context.as_deref().unwrap_or(""),
                "startup settings document refused; running on defaults"
            );
            git_core::settings::Settings::default()
        }
    };

    let router = Arc::new(
        RepoRouter::new(read_factory, write_factory, sync_factory, detector_factory)
            .with_cache_dir(cache_dir())
            .with_watching()
            .with_read_fallback(read_fallback)
            .with_clone(clone_factory)
            .with_worktree(worktree_factory)
            .with_submodule(submodule_factory)
            .with_lfs(lfs_factory)
            .with_oplog_dir(config_dir())
            // DESIGN.md 4.7's 「默认最多 10」 as a setting (2.13.1): the ledger
            // starts at the configured cap instead of the fallback constant.
            .with_ledger_capacity(initial_settings.behavior.max_open_repos as usize),
    );

    router.set_protected_branches(initial_settings.git.protected());
    // Same pair as `settings_save`: the per-repository lists must already be in place
    // before the first repository opens, otherwise the first force push in an
    // override-carrying repository is judged by the global list alone.
    router.set_protected_branch_overrides(initial_settings.repository_protected_branches());
    // Same accessor as `settings_save`, so the two trust pushes cannot disagree: the
    // document is the single authority for which repositories may run their own code.
    router.set_trusted_repositories(initial_settings.repository_trust_decisions());
    router.set_auto_fetch(if initial_settings.git.auto_fetch_enabled {
        Some(initial_settings.git.auto_fetch_minutes)
    } else {
        None
    });
    router.set_run_hooks(initial_settings.git.run_hooks);
    // Same accessor as `settings_save`, so the first repository opened cannot act on a
    // watching answer different from the one the settings page will show.
    router.set_file_watch(initial_settings.git.file_watch);
    // Signing uses the same accessor as `settings_save` so a commit made before the
    // first settings write cannot disagree with what the page shows (2.13.1).
    router.set_sign_commits(initial_settings.git.sign_commits);
    // Same accessor as `settings_save`, including its `None` ("follow the repository")
    // case, so a guard state can never differ between a fresh launch and a save.
    router.set_crlf_guard(initial_settings.behavior.crlf_guard);
    router.set_space_guard(initial_settings.behavior.space_guard);
    // Before the first repository opens: the policy decides whether an HTTPS remote may
    // write to the user's helper chain at all, so a session that starts with a `Session`
    // policy must never get a chance to persist first and obey later (2.11 / D36).
    router.set_credential_policy(initial_settings.git.credential_mode.into());
    apply_git_program(&git_program, initial_settings.git.git_path.as_deref());
    let tool_settings: Arc<Mutex<git_core::settings::ToolSettings>> =
        Arc::new(Mutex::new(git_core::settings::ToolSettings::default()));
    apply_tool_settings(&tool_settings, &initial_settings.tools);

    // Auto-fetch scheduler: one process-wide tick; the router decides which
    // repositories are due (2.10.5).
    //
    // The commit-graph maintenance pass rides the same tick rather than getting a thread of its
    // own (DESIGN.md 4.5 「缺失时后台生成」). It is the same shape of work — opportunistic, per open
    // repository, no user waiting — and a second sleeping thread would buy nothing: the graph pass
    // returns without spawning anything unless some walk already repaid the file, so the cost of
    // sharing a tick is one call that normally does nothing.
    {
        let scheduler_router = router.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
                .unwrap_or(0);
            scheduler_router.run_auto_fetch(now_ms);
            // After the fetches, because `run_auto_fetch` *waits* for each fetch it starts and a
            // repository whose remote is stalling holds this thread for the timeout. That ordering
            // means a hung remote can delay this pass by up to one fetch timeout per minute —
            // accepted deliberately: this work has no deadline (its trigger is accumulated evidence,
            // not a clock), whereas delaying the fetch the user configured in settings (2.10.5)
            // would change behaviour they asked for. Reversing the order would trade a delay nobody
            // observes for one the user set an interval to avoid.
            scheduler_router.run_commit_graph_maintenance();
        });
    }

    // A cold start reads its own argv. The request cannot be emitted yet — the
    // webview has not registered a listener — so it is parked for the primary
    // window and collected by `cli_take_open_path` when the UI mounts (2.13.4).
    // `--new-window` is *not* honoured on a cold start: the window the builder is
    // about to create already is a fresh window, and opening a second one next to
    // it would show the user two windows for one command. The payload still
    // belongs to that first window, so the request is parked unchanged.
    let startup = launch::startup_request();

    let app = tauri::Builder::default()
        // `tauri_plugin_log` is deliberately absent: it claims the global `log` slot
        // with its own worker, and `tracing`'s `try_init` fails once that slot is
        // taken — which would silently disable the file log this app depends on.
        // `logging::install` above owns the subscriber. (DESIGN.md 4.12.8 / D93)
        // `tauri_plugin_store` is absent for the same kind of reason: it was registered
        // and never read, while the settings it was nominally here for are written by
        // this app's own `settings_save` command, which lands the document through
        // `write_settings_document` — the one writer of `settings.json`. Registering a
        // plugin is what makes its command surface exist at all, so an unused
        // registration is reach the app does not need and would have to audit.
        // (DESIGN.md D193)
        // Window geometry is persisted per label, and a detached Diff pane must not
        // be one of the keys (DESIGN.md 缺口二 「在独立窗口中打开」). The labels come
        // and go with the user's panes — `main-d1` today, `main-d1`/`main-d3`
        // tomorrow — so the state file would accumulate a geometry entry per pane
        // *index*, and each entry is a window position the user never chose to name.
        // Worse, the plugin's default restores the cached frame as soon as the window
        // is ready, so a freshly detached pane would open at wherever some *earlier*
        // pane of the same index was closed, rather than cascading next to the main
        // window like every other new window.
        //
        // `with_filter` (not `with_denylist`) because the set is unbounded: a denylist
        // is a list of *names*, and there are up to `cmdline::MAX_EXTRA_WINDOWS` of
        // these. The label is the role — the same signal `lib/windowRole.ts` reads on
        // this window's other side, which is why the predicate is `is_detach_label`
        // rather than a re-derivation here.
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_filter(|label| !cmdline::is_detach_label(label))
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            // CLI contract (DESIGN.md 2.13.4): a second launch reuses the running
            // window — 「单实例默认在现有窗口开新标签」 — unless it asked for
            // `--new-window`, the 4.7 escape hatch. Relative arguments resolve
            // against the *calling shell's* directory, which the plugin hands over
            // as `cwd`; `argv` still carries the executable as element 0, exactly
            // like a cold start, so both entry points share one parser by design.
            let request = cmdline::parse(argv, std::path::Path::new(&cwd));
            if let Some(state) = app.try_state::<AppState>() {
                launch::apply(app, &state.pending, request);
            }
        }))
        .manage(AppState {
            router,
            git: git_program,
            tools: tool_settings,
            pending: {
                let pending = launch::PendingLaunches::new();
                if startup != cmdline::Launch::NoTarget {
                    pending.park(cmdline::MAIN_WINDOW_LABEL, startup);
                }
                pending
            },
        })
        .setup(|app| {
            // The update lane is constructed here rather than in the builder chain
            // because registering the updater plugin needs the `AppHandle` (it reads
            // the merged config) and must happen before any command can ask.
            // Registration is conditional on this build carrying a signing key and
            // an endpoint — see `update::Lane::startup`.
            let lane = update::Lane::new(crate::cache_dir());
            lane.startup(app.handle());
            app.manage(lane);
            // A launch with nothing to open is still a request to be seen, and a
            // first double-click of the icon never reaches the single-instance
            // callback, so the window is shown here. The parked payload stays
            // parked — the webview collects it itself.
            launch::focus_primary(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            launch::cli_take_open_path,
            launch::cli_take_clone_url,
            launch::cli_peek_detach,
            launch::window_new,
            launch::tab_detach,
            discover::repo_discover,
            repo_open,
            repo_close,
            repo_refresh,
            repo_subscribe,
            repo_log,
            repo_log_detail,
            repo_branch_tree,
            repo_diff,
            repo_commit_diff,
            repo_image_bytes,
            repo_stage,
            repo_ignore,
            repo_list_ignored,
            repo_read_ignore,
            repo_save_ignore,
            repo_read_file,
            repo_save_file,
            repo_delete_untracked,
            repo_reveal,
            path_reveal,
            tool_preview,
            repo_open_external,
            tools_detect,
            tools_check,
            external_tools::tool_diff_preview,
            external_tools::tool_diff_open,
            external_tools::tool_merge_preview,
            external_tools::tool_merge_open,
            external_tools::tool_check_kind,
            repo_rollback,
            repo_commit,
            repo_commit_and_push,
            repo_recent_messages,
            repo_checkout_branch,
            repo_checkout_branch_smart,
            repo_checkout_branch_stash,
            repo_checkout_branch_discard,
            repo_checkout_branch_unstage,
            repo_dispatch,
            repo_frame_chunk,
            repo_frame_release,
            settings_load,
            settings_reload,
            git_probe,
            git_capabilities,
            settings_save,
            settings_export,
            settings_import,
            settings_app_dirs,
            settings_open_dir,
            settings_open_log,
            uierror::ui_error,
            remoteopen::remote_open_web,
            clipboard::clipboard_probe_text,
            clipboard::clipboard_read_text,
            update::update_status,
            update::update_check,
            update::update_download,
            update::update_install,
            update::update_dismiss
        ])
        .build(tauri::generate_context!())
        .expect("failed to run git-desktop");
    // The quit path: stop both executors and give the work already running a bounded
    // grace to finish and flush before the process ends. DESIGN 4.12.3's 背压 clause is
    // what makes the lanes bounded in the first place; the grace itself is not in the
    // spec — it follows from 4.12.8's requirement that commands and shell calls be
    // recorded, which is worthless if the process is killed mid-write.
    // `RunEvent::Exit` rather than `ExitRequested` because by this point the exit is a
    // fact — `ExitRequested` can be prevented and is re-posted, and a drain that can be
    // asked twice would double-wait. `drain_lanes_for_quit` is idempotent and bounded
    // (see `blocking` for the budget derivation); workers still parked when it expires
    // are left to the process exit, which is what the OS does anyway.
    app.run(|_handle, event| {
        if matches!(event, tauri::RunEvent::Exit) {
            blocking::drain_lanes_for_quit();
        }
    });
}

#[cfg(test)]
mod settings_export_tests {
    use super::*;

    /// One scratch directory per test: the export helper leaves files next to the
    /// destination, so two tests in the same folder would see each other's temp
    /// names when they check for leftovers.
    fn scratch(tag: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // Under the workspace target/ rather than the OS temp directory: in this
        // repository the test binary's temp directory is not writable, and the
        // exported JSON belongs next to the other build scratch anyway.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target/ai-git-export-tests")
            .join(format!(
                "{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)
            .unwrap_or_else(|error| panic!("scratch dir {}: {error}", dir.display()));
        dir
    }

    fn temp_files(dir: &std::path::Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect()
    }

    #[test]
    fn export_writes_the_document_and_leaves_no_temp_file() {
        let dir = scratch("new");
        let target = dir.join("export.json");
        write_settings_export(&target, "{\"schemaVersion\":1}").expect("export");
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "{\"schemaVersion\":1}"
        );
        assert!(
            temp_files(&dir).is_empty(),
            "leftovers: {:?}",
            temp_files(&dir)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_replaces_an_existing_document_whole() {
        let dir = scratch("replace");
        let target = dir.join("export.json");
        std::fs::write(&target, "old document").unwrap();
        let new_text = "{\"schemaVersion\":2}";
        write_settings_export(&target, new_text).expect("export");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), new_text);
        assert!(
            temp_files(&dir).is_empty(),
            "leftovers: {:?}",
            temp_files(&dir)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_rename_removes_the_temp_file_and_keeps_the_destination() {
        let dir = scratch("failed");
        // A directory cannot be replaced by a file: the rename must fail, the
        // directory must survive untouched, and the half-written temp must go.
        let target = dir.join("occupied");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("keep.txt"), "keep").unwrap();
        let error = write_settings_export(&target, "new").unwrap_err();
        assert!(error.kind() != std::io::ErrorKind::NotFound, "{error:?}");
        assert_eq!(
            std::fs::read_to_string(target.join("keep.txt")).unwrap(),
            "keep"
        );
        assert!(
            temp_files(&dir).is_empty(),
            "leftovers: {:?}",
            temp_files(&dir)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod bindings {
    //! Single source of truth for the TS wire types (DESIGN.md 4.10 / 4.12.4).
    //! `cargo test -p git-desktop-app` regenerates `ui/src/api/bindings.ts` from the
    //! specta derives on the Rust DTOs.

    use git_core::api::advanced::*;
    use git_core::api::LineStatusDto;
    use git_core::api::*;
    use git_core::settings::*;

    fn types() -> specta::Types {
        let mut types = specta::Types::default();
        types
            .register_mut::<Snapshot>()
            .register_mut::<StatusDto>()
            .register_mut::<ChangeDto>()
            .register_mut::<ChangeKindDto>()
            .register_mut::<StageDto>()
            .register_mut::<ConflictStateDto>()
            .register_mut::<ShellEvent>()
            .register_mut::<SnapshotNotice>()
            .register_mut::<LogFrontierDto>()
            .register_mut::<LogFilterDto>()
            .register_mut::<CommitDto>()
            .register_mut::<RefBadgeDto>()
            .register_mut::<RefKindDto>()
            .register_mut::<LogPageDto>()
            .register_mut::<DivergenceDto>()
            .register_mut::<UpstreamDto>()
            .register_mut::<BranchDto>()
            .register_mut::<RemoteGroupDto>()
            .register_mut::<TagDto>()
            .register_mut::<BranchTreeDto>()
            .register_mut::<ChangedFileDto>()
            .register_mut::<CommitDetailDto>()
            .register_mut::<DiffStatusDto>()
            .register_mut::<FileDiffLineDto>()
            .register_mut::<LineStatusDto>()
            .register_mut::<FileDiffHunkDto>()
            .register_mut::<FileDiffDto>()
            // The baseline answer `FileDiffDto.base` carries and the request-side
            // tag `RepoCommand::Diff.base` accepts. Both are registered because
            // both reach the UI — one in the answer, one in the command union —
            // and `check-bindings.mjs` treats registration as that assertion.
            .register_mut::<git_core::api::DiffBaseDto>()
            .register_mut::<git_core::api::DiffBaselineDto>()
            // 缺口二 「在独立窗口中打开」: `DetachDto` is the argument of the
            // `tab_detach` shell command and `DiffTargetDto` is its only field's
            // type, so both cross the boundary as JSON the UI mirror has to match.
            .register_mut::<git_core::api::DetachDto>()
            .register_mut::<git_core::api::DiffTargetDto>()
            // The image pair `FileDiffDto` now carries. Registered even though the
            // bytes travel over a raw-IPC command with no specta signature: the
            // *description* of the pair is still JSON inside `FileDiffDto`, and
            // `check-bindings.mjs` treats a registration as the assertion "this
            // type reaches the UI", which for these four is true.
            .register_mut::<ImageFormatDto>()
            .register_mut::<ImageSideDto>()
            .register_mut::<ImageInfoDto>()
            .register_mut::<ImagePairInfoDto>()
            .register_mut::<WhitespaceStrategyDto>()
            .register_mut::<GroupModeDto>()
            .register_mut::<IgnoreTargetDto>()
            .register_mut::<AmendOptionsDto>()
            .register_mut::<CommitAuthorDto>()
            .register_mut::<CommitOptionsDto>()
            .register_mut::<CompareModeDto>()
            .register_mut::<ComparedFileDto>()
            .register_mut::<CompareDto>()
            // Registered rather than inferred: the dispatch is one generic command,
            // so no registered signature mentions this response type and the
            // generator would otherwise never emit it (DESIGN.md 4.10).
            .register_mut::<CompareLocalDto>()
            .register_mut::<CommitResultDto>()
            .register_mut::<PushStatusDto>()
            .register_mut::<PushHintDto>()
            .register_mut::<CommitAndPushResultDto>()
            .register_mut::<RecentMessagesDto>()
            .register_mut::<RollbackResultDto>()
            .register_mut::<IgnoreResultDto>()
            .register_mut::<IgnoreFileDto>()
            // The inline editor's wire (DESIGN.md 2.3). Registered rather than
            // inferred for the same reason as `CompareLocalDto`: the dispatch is
            // one generic command, so no registered signature mentions these
            // response types and the generator would never emit them.
            .register_mut::<WorktreeFileReadDto>()
            .register_mut::<WorktreeFileSaveDto>()
            .register_mut::<EditRefuseDto>()
            .register_mut::<EditTerminatorDto>()
            .register_mut::<EditFinalNewlineDto>()
            // Reachable from the read answer's `eol`, so it needs an emitting
            // registration too — previously inferred only through signatures that
            // no longer describe it.
            .register_mut::<EolProfileDto>()
            .register_mut::<BlockReasonDto>()
            .register_mut::<BlockedPathDto>()
            .register_mut::<CheckoutBlockedDto>()
            .register_mut::<CheckoutOutcomeDto>()
            .register_mut::<RestoreOutcomeDto>()
            // 「还原此 Hunk」 (DESIGN.md D101) — registered beside its sibling outcome
            // because the two DTOs answer the same shape of question (refuse / ask /
            // done) for two different grains. Innermost list first: `RevertRegionDto`
            // is reachable from the two lists, which are reachable from
            // `RevertRegionsDto`, which is reachable from the outcome — the same
            // reading-before-holder order the LFS block follows.
            .register_mut::<git_core::api::hunk_revert::RevertRegionDto>()
            .register_mut::<git_core::api::hunk_revert::RevertRegionListDto>()
            .register_mut::<git_core::api::hunk_revert::RevertRegionsDto>()
            .register_mut::<git_core::api::hunk_revert::RevertOutcomeDto>()
            .register_mut::<IgnoredListDto>()
            .register_mut::<IgnoredFileDto>()
            .register_mut::<IgnoreRuleDto>()
            .register_mut::<OpenRepositoryResultDto>()
            .register_mut::<WatchModeDto>()
            .register_mut::<WatchNoticeDto>()
            .register_mut::<WatchStatusEvent>()
            .register_mut::<TabLifecycleDto>()
            .register_mut::<TabStateDto>()
            .register_mut::<TabsStateDto>()
            .register_mut::<RepoCommand>()
            .register_mut::<ApiError>()
            // `ApiError.recovery` points at these, and `ApiError` is on every
            // command's error channel, so both are part of the wire contract
            // rather than an optional payload the generator may skip.
            .register_mut::<RecoveryDto>()
            .register_mut::<RecoveryActionDto>()
            .register_mut::<PullOptionsDto>()
            .register_mut::<PullResultDto>()
            .register_mut::<FetchResultDto>()
            .register_mut::<FailedRemoteDto>()
            .register_mut::<PushOptionsDto>()
            .register_mut::<TagPushModeDto>()
            .register_mut::<StashDto>()
            .register_mut::<StashListDto>()
            .register_mut::<StashFileDto>()
            .register_mut::<StashShowDto>()
            .register_mut::<StashApplyOutcomeDto>()
            .register_mut::<RemoteDto>()
            .register_mut::<RemoteEntryDto>()
            .register_mut::<RemoteListDto>()
            .register_mut::<CredentialInputDto>()
            .register_mut::<RemoteCredentialDto>()
            .register_mut::<CredentialTargetsDto>()
            .register_mut::<CredentialActionDto>()
            .register_mut::<WorktreeDto>()
            .register_mut::<WorktreeListDto>()
            .register_mut::<WorktreeAddTargetDto>()
            .register_mut::<WorktreeAddRequestDto>()
            .register_mut::<WorktreeMutationDto>()
            .register_mut::<WorktreeDirtiesDto>()
            .register_mut::<WorktreeDirtyDto>()
            .register_mut::<WorktreeDirtyStateDto>()
            .register_mut::<SubmoduleListDto>()
            .register_mut::<SubmoduleRowDto>()
            .register_mut::<SubmoduleStateDto>()
            .register_mut::<SubmoduleActionDto>()
            .register_mut::<SubmoduleUrlSyncDto>()
            .register_mut::<SubmoduleUpdateRequestDto>()
            .register_mut::<SubmoduleSyncRequestDto>()
            .register_mut::<SubmoduleMutationDto>()
            // Git LFS (DESIGN.md 2.10.4 / D88). Every one of these needs an explicit
            // line where the lanes above get one implicitly: repository work crosses
            // the wire as `RepoCommand` through the single `repo_dispatch` command, so
            // no registered signature mentions an LFS response type and the generator
            // would otherwise emit a `RepoCommand` union whose LFS arms carry
            // `unknown` payloads. Registered in the order the panel consumes them —
            // the reading first (`LfsStatusDto` and everything reachable from it), then
            // the plan the dialog shows, then the run answer, then the install preview —
            // so a missing line reads as a hole in the flow rather than an arbitrary
            // gap in an alphabetised list.
            .register_mut::<git_core::api::lfs::LfsStatusDto>()
            .register_mut::<git_core::api::lfs::LfsGateDto>()
            .register_mut::<git_core::api::lfs::LfsAvailabilityDto>()
            .register_mut::<git_core::api::lfs::LfsAvailabilityStateDto>()
            .register_mut::<git_core::api::lfs::LfsVersionDto>()
            .register_mut::<git_core::api::lfs::LfsBlockCauseDto>()
            .register_mut::<git_core::api::lfs::LfsInitialisedDto>()
            .register_mut::<git_core::api::lfs::LfsPathStatusDto>()
            .register_mut::<git_core::api::lfs::WorktreeKindDto>()
            .register_mut::<git_core::api::lfs::ObjectLocationDto>()
            .register_mut::<git_core::api::lfs::FilterAttributionDto>()
            .register_mut::<git_core::api::lfs::LfsPlanDecisionDto>()
            .register_mut::<git_core::api::lfs::LfsPlanDto>()
            .register_mut::<git_core::api::lfs::LfsPlanReasonDto>()
            .register_mut::<git_core::api::lfs::LfsPlanEntryDto>()
            .register_mut::<git_core::api::lfs::EntryActionDto>()
            .register_mut::<git_core::api::lfs::LfsVerbDto>()
            .register_mut::<git_core::api::lfs::LfsRunReportDto>()
            .register_mut::<git_core::api::lfs::LfsRunOutcomeDto>()
            .register_mut::<git_core::api::lfs::LfsFailureDto>()
            .register_mut::<git_core::api::lfs::LfsMissingObjectDto>()
            .register_mut::<git_core::api::lfs::LfsProgressHintDto>()
            .register_mut::<git_core::api::lfs::LfsDeliveryDto>()
            .register_mut::<git_core::api::lfs::LfsInstallPreviewDto>()
            .register_mut::<git_core::api::lfs::HookStateDto>()
            .register_mut::<git_core::api::lfs::LocalFilterStateDto>()
            // Request-side only: `LfsScopeDto` never comes back in an answer (the plan
            // echoes the paths it was built from), and `LfsPlanDto` goes back and forth
            // unchanged — `LfsRun` carries the previewed plan verbatim so the wire
            // cannot express 「run something other than what was previewed」.
            .register_mut::<git_core::api::lfs::LfsScopeDto>()
            // Git Console (DESIGN.md 4.12.8, D90). The line type is registered first
            // because it is reachable from the answer, matching the reading-before-holder
            // order the LFS block above follows.
            .register_mut::<git_core::api::trace::JobTraceLineDto>()
            .register_mut::<git_core::api::trace::JobTraceDto>()
            .register_mut::<DeviationClassDto>()
            .register_mut::<CommitDeviationDto>()
            .register_mut::<ResetModeDto>()
            .register_mut::<MergeOutcomeDto>()
            .register_mut::<MergeOutcomeKindDto>()
            .register_mut::<DropChangesDto>()
            .register_mut::<DropRouteDto>()
            .register_mut::<GitCapabilitiesDto>()
            .register_mut::<GitProbeDto>()
            .register_mut::<GitSupportDto>()
            .register_mut::<GitOpStateDto>()
            .register_mut::<RebasePauseDto>()
            .register_mut::<RebasePauseKindDto>()
            .register_mut::<ConflictContentDto>()
            .register_mut::<ConflictRegionDto>()
            .register_mut::<ConflictBlockDto>()
            .register_mut::<ConflictEditDto>()
            .register_mut::<ConflictEditOutcomeDto>()
            .register_mut::<ConflictDetailDto>()
            .register_mut::<ConflictSideDto>()
            .register_mut::<ConflictStyleDto>()
            .register_mut::<ConflictResolutionDto>()
            .register_mut::<ConflictScopeDto>()
            .register_mut::<ConflictClassDto>()
            .register_mut::<ConflictAutoDecisionDto>()
            .register_mut::<ConflictAutoApplyDto>()
            // 登记项 ⑥ 「Resolve All Simple Conflicts」: the scan answer is its own
            // module because it is a repository-wide read, not the per-file edit lane.
            // `ConflictRegionDto` / `ConflictClassDto` / `ConflictResolutionDto` are
            // deliberately *not* re-registered here — the scan reuses the very same
            // types the conflict dialog already consumes, so one TS interface serves
            // both and the two screens cannot drift apart.
            .register_mut::<git_core::api::conflictscan::ConflictScanDto>()
            .register_mut::<git_core::api::conflictscan::ConflictScanFileDto>()
            .register_mut::<git_core::api::conflictscan::ConflictScanCandidateDto>()
            .register_mut::<git_core::api::conflictscan::ConflictScanSkippedDto>()
            .register_mut::<git_core::api::conflictscan::ConflictScanTotalsDto>()
            .register_mut::<git_core::api::conflictscan::BlockPreviewDto>()
            .register_mut::<git_core::api::conflictscan::ConflictSkipReasonDto>()
            .register_mut::<git_core::api::conflictscan::ConflictSkipAudienceDto>()
            .register_mut::<git_core::api::conflictscan::ConflictScanRefusalDto>()
            .register_mut::<git_core::api::conflictscan::ConflictNotAppliedDto>()
            .register_mut::<BlameDto>()
            .register_mut::<ReflogDto>()
            .register_mut::<CommitListDto>()
            .register_mut::<RebaseTodoDto>()
            .register_mut::<RebaseStateDto>()
            .register_mut::<UndoRecordDto>()
            .register_mut::<UndoEligibilityDto>()
            .register_mut::<UndoStateDto>()
            .register_mut::<UndoHistoryDto>()
            .register_mut::<CloneRequestDto>()
            // `repo_dispatch`'s `clone` arm returns this rather than the bare open result, so
            // the UI can tell a complete clone from one that is missing children.
            .register_mut::<CloneResultDto>()
            .register_mut::<FailedSubmoduleDto>()
            .register_mut::<JobDto>()
            .register_mut::<Settings>()
            .register_mut::<AppearanceSettings>()
            .register_mut::<GitSettings>()
            .register_mut::<DiffSettings>()
            .register_mut::<ToolSettings>()
            .register_mut::<BehaviorSettings>()
            // 4.11 self-update: `Settings.software_update` is a named settings
            // struct, so the TS mirror of `Settings` needs all three of its types or
            // the `softwareUpdate` field has no referent. The panel edits the policy
            // and the channel; the update commands read both back.
            .register_mut::<SoftwareUpdateSettings>()
            .register_mut::<SoftwareUpdateCheck>()
            .register_mut::<SoftwareUpdateChannel>()
            .register_mut::<RepositoryOverrides>()
            .register_mut::<PartialDiffSettings>()
            .register_mut::<ThemeMode>()
            .register_mut::<LanguageMode>()
            .register_mut::<Density>()
            .register_mut::<ContrastMode>()
            .register_mut::<UpdateStrategy>()
            .register_mut::<CredentialMode>()
            .register_mut::<HighlightLevel>()
            .register_mut::<DoubleClickAction>()
            .register_mut::<WhitespaceStrategySetting>()
            .register_mut::<JobStatusDto>()
            .register_mut::<PatchDto>()
            .register_mut::<ConsoleResultDto>()
            .register_mut::<ConfigRepairResultDto>()
            .register_mut::<ConfigScopeDto>()
            .register_mut::<FsckResultDto>()
            .register_mut::<PushPreviewDto>()
            .register_mut::<StageLineDto>()
            .register_mut::<PatchRequestDto>()
            .register_mut::<PatchPreviewDto>()
            .register_mut::<PatchFilePreviewDto>()
            .register_mut::<PatchVerdictDto>()
            .register_mut::<PatchFileStatusDto>()
            .register_mut::<PatchChangeKindDto>()
            .register_mut::<IdentityScopeDto>()
            .register_mut::<IdentityDto>()
            .register_mut::<IdentityHalfDto>()
            .register_mut::<IdentityFieldDto>()
            .register_mut::<IdentitySourceDto>()
            // `:92` ✎ 提交模板. `CommitTemplateDto` rides on `RepoCommand`, and its
            // `scope` field is `IdentitySourceDto` above, so both halves of the
            // answer need TS mirrors or the panel cannot name the layer it found.
            .register_mut::<CommitTemplateDto>()
            .register_mut::<CommitTemplateProblemDto>()
            .register_mut::<AuthorFieldDto>()
            .register_mut::<ToolLaunchDto>()
            .register_mut::<ToolKindDto>()
            .register_mut::<ToolCandidateDto>()
            .register_mut::<ToolCheckDto>()
            // 2.14.4 diff/merge lane: the scenario union crosses the wire, so the
            // TS mirror lives here (scenarios.rs), not in the frozen core api DTOs.
            .register_mut::<crate::scenarios::DiffScenarioDto>()
            .register_mut::<OkDto>()
            .register_mut::<AppDirDto>()
            .register_mut::<AppDirKind>()
            // 2.13.4 open flow: the discovery answer is a tagged union, so all three
            // named types must exist in TS or the `DiscoveryDto` alias dangles.
            .register_mut::<git_core::domain::repo_locator::DiscoveryDto>()
            .register_mut::<git_core::domain::repo_locator::DiscoveryReasonDto>()
            .register_mut::<git_core::domain::repo_locator::RepoCandidateDto>()
            // 2.11 host-key dialog: the probe answer crosses the wire as these
            // three named domain types (RepoCommand carries them), so the TS
            // mirror imports them from bindings.ts instead of hand-mirroring.
            .register_mut::<git_core::domain::hostkey::HostKeyProbeDto>()
            .register_mut::<git_core::domain::hostkey::OfferedKeyDto>()
            .register_mut::<git_core::domain::hostkey::HostKeyStateDto>()
            // Update Project (DESIGN.md 2.9.7). The three domain types are on the
            // same footing as the host-key ones above: `UpdatePreviewDto` and
            // `UpdateCleanupDto` are the payloads the dialog reads, they are named
            // types rather than inline fields, and the preview's candidate rows are
            // what the user unticks — a missing one makes the `except` list a
            // string array with no documented element type.
            .register_mut::<git_core::domain::update::UpdatePreviewDto>()
            .register_mut::<git_core::domain::update::UpdateCandidateDto>()
            .register_mut::<git_core::domain::update::UpdateCleanupDto>()
            .register_mut::<git_core::domain::update::UpdateCleanupEntryDto>()
            .register_mut::<git_core::domain::update::UpdateCleanupSkipDto>()
            .register_mut::<UpdateOptionsDto>()
            .register_mut::<UpdateCleanModeDto>()
            .register_mut::<UpdateResultDto>()
            .register_mut::<UpdatePreviewResultDto>()
            // 4.11 self-update lane: the read model and the progress event are the
            // shell's own types (update.rs), in the same position as
            // `DiffScenarioDto` above. Both cross the wire by name — the panel
            // renders the status and the banner listens to `update-progress` — so
            // all four need TS mirrors. `UpdateFailDto` is a field of the progress
            // union, not a command payload, and needs a mirror for the same reason.
            .register_mut::<crate::update::UpdateStatusDto>()
            .register_mut::<crate::update::DeliveryDto>()
            .register_mut::<crate::update::UpdateFailDto>()
            .register_mut::<crate::update::UpdateProgressDto>()
            // 2.10.4 「未跟踪文件将被覆盖」 改名 exit: `CheckoutRenameSwitchDto` rides on
            // `RepoCommand::CheckoutRenameAndSwitch` and `CheckoutRenameBlockersDto` on
            // `CheckoutRenameBlockers`, so all three named types need TS mirrors or the
            // dialog has nothing to read the confirmation off.
            .register_mut::<CheckoutRenameBlockersDto>()
            .register_mut::<CheckoutRenamedDto>()
            .register_mut::<CheckoutRenameSwitchDto>();
        types
    }

    #[test]
    fn export_typescript_bindings() {
        let builder = tauri_specta::Builder::<tauri::Wry>::new().types(&types());
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("ui")
            .join("src")
            .join("api")
            .join("bindings.ts");
        builder
            .export(specta_typescript::Typescript::default(), &path)
            .expect("export typescript bindings");
        let text = std::fs::read_to_string(&path).expect("bindings file");
        assert!(text.contains("Snapshot"));
        assert!(text.contains("CommitAndPushResultDto"));
    }
}
