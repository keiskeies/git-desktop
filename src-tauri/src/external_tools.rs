//! External diff/merge tool lane (DESIGN.md 2.14.4 P2, 4.10 "安全").
//!
//! The shell twin of `tool_preview`/`repo_open_external` for the role templates
//! the pure lane resolves (`domain::tools::resolve_roles`) and the scenario
//! planner describes (`domain::tool_roles`). The division of labour is the one
//! the whole workspace uses: the core answers *which content* and *which
//! command line*, this module only materialises bytes and spawns.
//!
//! Safety contract, enforced by construction rather than convention:
//!
//! * Every entry point starts at `RepoRouter::tool_path`, the same trust gate
//!   the editor lane runs (4.10 "绝不在不受信仓库执行仓库内脚本"). In an untrusted
//!   repository nothing here reads the repository and nothing spawns.
//! * The program always comes from `settings.tools.*` (user configuration);
//!   no byte that was read from the repository ever reaches `Command::new`,
//!   and repository content only ever lands in *arguments* the pure lane
//!   quoted. The staged file names carry no repository bytes either (see
//!   [`staged_name`]).
//! * Preview and launch share one pipeline (plan → stage → resolve → the same
//!   cmd-wrapper flattening), and only the launch spawn differs, so the line
//!   the user confirmed is the line that runs.
//!
//! The read lane is `CliGit` (system git), deliberately not the session's
//! primary gix engine: every read used here (`show`, `show :N:`, `rev-parse`,
//! `merge-base`) is an argument-array spawn in `adapters/cli.rs`, so no
//! revision string assembled in this file ever reaches a shell, and the
//! gix lane does not implement the conflict-stage read at all.

use crate::scenarios::DiffScenarioDto;
use crate::{blocking, blocking_read};
use crate::{current_tools, AppState};
use git_core::adapters::cli::{CliGit, GitProgram};
use git_core::api::advanced::{ToolCheckDto, ToolKindDto, ToolLaunchDto};
use git_core::api::ApiError;
use git_core::app::router::RepoRouter;
use git_core::domain::tool_roles::{
    ContentSource, DiffPlan, PlanError, RoleFile, ToolRoleScenarioKind,
};
use git_core::domain::tools as tool_lane;
use git_core::domain::tools::{ToolCommand, ToolKind, ToolRole};
use git_core::domain::{stash, tool_roles};
use git_core::ports::GitRead;
use git_core::settings::ToolSettings;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use tauri::State;

/// CREATE_NO_WINDOW, the same flag `main.rs` passes to every tool spawn:
/// neither a `.cmd` wrapper nor the tool itself may flash a console.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A template failure names the setting to fix — the kind-aware twin of
/// `main.rs::launch_error`, which hardcodes the editor because the editor lane
/// predates the diff/merge kinds.
fn launch_error(kind: ToolKind, error: tool_lane::ToolLaunchError) -> ApiError {
    ApiError::new("tools.launch", error.message_key()).with_context(kind.settings_key())
}

/// A plan refusal, in the same "name what is wrong" shape as the rest of the
/// desktop layer; the identifiers echo back as context because they came from
/// a view that may simply be stale.
fn plan_error(error: PlanError) -> ApiError {
    match error {
        PlanError::InvalidOid(value) => ApiError::invalid_oid(value),
        PlanError::InvalidPath(value) => ApiError::invalid_path(value),
        // No `ApiError::invalid_selector` constructor exists in the frozen
        // api layer; this matches the shape the stash commands already use.
        PlanError::InvalidSelector(value) => {
            ApiError::new("stash.invalid_selector", "stash.invalid_selector").with_context(value)
        }
    }
}

/// The template configured for one kind; blank means unset, exactly like
/// `resolve_command` treats the editor field.
fn template_for(tools: &ToolSettings, kind: ToolKind) -> Option<String> {
    let raw = match kind {
        ToolKind::Editor => tools.external_editor.as_deref(),
        ToolKind::Diff => tools.diff_tool.as_deref(),
        ToolKind::Merge => tools.merge_tool.as_deref(),
        ToolKind::Terminal => tools.terminal.as_deref(),
    };
    raw.map(str::to_string)
}

/// Preview: plan the scenario, stage the content, return the exact command
/// line the launch will run — nothing spawns (4.10 "模板命令执行前展示完整命令").
#[tauri::command]
pub(crate) async fn tool_diff_preview(
    state: State<'_, AppState>,
    repo_id: String,
    scenario: DiffScenarioDto,
    request_id: crate::request::RequestId,
) -> Result<ToolLaunchDto, ApiError> {
    let router = state.router.clone();
    let git = state.git.clone();
    let tools = current_tools(&state.tools);
    // Read lane: `prepare` opens a session on the repository (the trust gate) and
    // `stage` execs git to read each role's content. The only bytes written are the
    // discardable copies in the cache directory, so the repository is not mutated and
    // this is read work under the lane rule.
    let owner = repo_id.clone();
    crate::request::timed("tool_diff_preview", Some(&owner), &request_id, move || {
        blocking_read(move || {
            let git_lane = prepare(&router, &git, &repo_id, &scenario)?;
            let plan = tool_roles::plan(&scenario.to_scenario()).map_err(plan_error)?;
            let files = stage(&git_lane, &plan)?;
            let kind = kind_of(plan.kind);
            let display =
                tool_lane::preview_roles(template_for(&tools, kind).as_deref(), kind, |role| {
                    files.get(&role).cloned()
                })
                .map_err(|error| launch_error(kind, error))?;
            Ok(ToolLaunchDto { command: display })
        })
    })
    .await
}

/// Launch of [`tool_diff_preview`]; re-plans from the same request so a
/// setting changed between confirmations cannot smuggle a different command
/// past the confirmed line (it fails with `tools.not_configured` instead).
#[tauri::command]
pub(crate) async fn tool_diff_open(
    state: State<'_, AppState>,
    repo_id: String,
    scenario: DiffScenarioDto,
    request_id: crate::request::RequestId,
) -> Result<ToolLaunchDto, ApiError> {
    let router = state.router.clone();
    let git = state.git.clone();
    let tools = current_tools(&state.tools);
    // Read lane for the same reason as [`tool_diff_preview`]: the trust gate opens a
    // repository session and staging execs git. The spawn that follows is shell work,
    // but it cannot start before the content is staged, and one submission per press is
    // cheaper than splitting the handler across two pools.
    let owner = repo_id.clone();
    crate::request::timed("tool_diff_open", Some(&owner), &request_id, move || {
        blocking_read(move || {
            let display = run(&router, &git, &tools, &repo_id, &scenario)?;
            Ok(ToolLaunchDto { command: display })
        })
    })
    .await
}

/// Preview of the merge entry in the conflict dialog: the `conflictSides`
/// scenario named by the dialog's path, nothing else.
#[tauri::command]
pub(crate) async fn tool_merge_preview(
    state: State<'_, AppState>,
    repo_id: String,
    path: String,
    request_id: crate::request::RequestId,
) -> Result<ToolLaunchDto, ApiError> {
    let router = state.router.clone();
    let git = state.git.clone();
    let tools = current_tools(&state.tools);
    // Read lane, see [`tool_diff_preview`] — this is the same work with the
    // `conflictSides` scenario.
    let owner = repo_id.clone();
    crate::request::timed("tool_merge_preview", Some(&owner), &request_id, move || {
        blocking_read(move || {
            let scenario = DiffScenarioDto::conflict_sides(&path);
            let git_lane = prepare(&router, &git, &repo_id, &scenario)?;
            let plan = tool_roles::plan(&scenario.to_scenario()).map_err(plan_error)?;
            let files = stage(&git_lane, &plan)?;
            let kind = kind_of(plan.kind);
            let display =
                tool_lane::preview_roles(template_for(&tools, kind).as_deref(), kind, |role| {
                    files.get(&role).cloned()
                })
                .map_err(|error| launch_error(kind, error))?;
            Ok(ToolLaunchDto { command: display })
        })
    })
    .await
}

/// Launch of [`tool_merge_preview`]. The tool edits the staged MERGED copy;
/// resolution stays on the dialog's existing save-and-mark path, see the
/// module-level write-back note on [`stage`].
#[tauri::command]
pub(crate) async fn tool_merge_open(
    state: State<'_, AppState>,
    repo_id: String,
    path: String,
    request_id: crate::request::RequestId,
) -> Result<ToolLaunchDto, ApiError> {
    let router = state.router.clone();
    let git = state.git.clone();
    let tools = current_tools(&state.tools);
    // Read lane, see [`tool_diff_open`] — the merge tool's staged MERGED copy is read
    // out of the repository, and resolution still goes through the dialog's own
    // save-and-mark path, so nothing here writes the repository.
    let owner = repo_id.clone();
    crate::request::timed("tool_merge_open", Some(&owner), &request_id, move || {
        blocking_read(move || {
            let scenario = DiffScenarioDto::conflict_sides(&path);
            let display = run(&router, &git, &tools, &repo_id, &scenario)?;
            Ok(ToolLaunchDto { command: display })
        })
    })
    .await
}

/// The kind-parameterised twin of `main.rs::tools_check` (2.14.4 「测试」):
/// validates a diff/merge template the settings page is editing against sample
/// role files of the same shape a real request stages. Nothing spawns — a test
/// button that opened windows on imaginary files would train users to fear it.
#[tauri::command]
pub(crate) async fn tool_check_kind(
    template: String,
    kind: ToolKindDto,
    request_id: crate::request::RequestId,
) -> Result<ToolCheckDto, ApiError> {
    crate::request::timed("tool_check_kind", None, &request_id, move || {
        blocking(move || {
            let kind = match kind {
                ToolKindDto::Editor => ToolKind::Editor,
                ToolKindDto::Diff => ToolKind::Diff,
                ToolKindDto::Merge => ToolKind::Merge,
                // A terminal template is the editor rule set with the editor's
                // placeholders; no UI reaches this arm until M5, and if one does,
                // it gets the honest answer rather than a special case.
                ToolKindDto::Terminal => ToolKind::Terminal,
            };
            let files = sample_role_files();
            let template = tool_lane::configured_template(Some(&template))
                .ok_or(tool_lane::ToolLaunchError::Missing)
                .map_err(|error| launch_error(kind, error))?;
            let command =
                tool_lane::resolve_roles(template, kind, |role| files.get(&role).cloned())
                    .map_err(|error| launch_error(kind, error))?;
            Ok(ToolCheckDto {
                program_found: program_is_available(command.program()),
                // Same flattening the launch applies, so the tested line and the
                // launched line are the same string (4.10).
                command: plan_launch(&command, kind)?.2,
            })
        })
    })
    .await
}

/// Which settings kind a planned scenario drives — decided from the *plan*,
/// so preview and launch can never route the same scenario differently.
fn kind_of(kind: ToolRoleScenarioKind) -> ToolKind {
    match kind {
        ToolRoleScenarioKind::Diff => ToolKind::Diff,
        ToolRoleScenarioKind::Merge => ToolKind::Merge,
    }
}

/// The scenario kind as staging-bundle text (see [`bundle_name`]).
///
/// Design basis: `ToolRoleScenarioKind` is a `domain` enum the frozen api
/// layer does not touch, and the bundle name's whole job is human-identifiable
/// directory text (the retention story in [`BUNDLE_MAX_AGE`] means a user may
/// one day look in there) — lowercase words over the `Debug` spelling so the
/// cache reads like the settings that produced it, matching the lowercase
/// role labels in [`staged_name`].
fn kind_label(kind: ToolRoleScenarioKind) -> &'static str {
    match kind {
        ToolRoleScenarioKind::Diff => "diff",
        ToolRoleScenarioKind::Merge => "merge",
    }
}

/// One sample file per role for [`tool_check_kind`].
///
/// Mirrors [`tool_lane::sample_target`] (an absolute path under a directory
/// whose name contains a space on Windows — the case the quoting rules exist
/// for) and the real staging names (`local.rs`, `remote.rs`, …), so the
/// tested line exercises exactly the substitutions a launch performs. The
/// files are not created: a settings test never touches the disk.
fn sample_role_files() -> HashMap<ToolRole, OsString> {
    #[cfg(windows)]
    let base = Path::new(r"C:\Users\Public\My Documents");
    #[cfg(not(windows))]
    let base = Path::new("/home/public/My Documents");
    ToolRole::PLAN_ORDER
        .into_iter()
        .map(|role| {
            let name = format!("{}.rs", role.label());
            (role, base.join(name).into_os_string())
        })
        .collect()
}

/// The full pipeline the two open commands run: gate, plan, stage, resolve,
/// flatten, spawn. Returns the command line that was started.
fn run(
    router: &RepoRouter,
    git: &GitProgram,
    tools: &ToolSettings,
    repo_id: &str,
    scenario: &DiffScenarioDto,
) -> Result<String, ApiError> {
    let git_lane = prepare(router, git, repo_id, scenario)?;
    let plan = tool_roles::plan(&scenario.to_scenario()).map_err(plan_error)?;
    let files = stage(&git_lane, &plan)?;
    let kind = kind_of(plan.kind);
    let raw_template = template_for(tools, kind);
    let template = tool_lane::configured_template(raw_template.as_deref())
        .ok_or(tool_lane::ToolLaunchError::Missing)
        .map_err(|error| launch_error(kind, error))?;
    let command = tool_lane::resolve_roles(template, kind, |role| files.get(&role).cloned())
        .map_err(|error| launch_error(kind, error))?;
    spawn_tool(&command, kind)
}

/// Trust gate plus read lane. [`RepoRouter::tool_path`] is the single
/// authority: it refuses an untrusted repository (4.10) and validates the
/// relative path against traversal before the read lane is constructed. Every
/// entry point calls this first, before a byte is read or written.
fn prepare(
    router: &RepoRouter,
    git: &crate::GitProgram,
    repo_id: &str,
    scenario: &DiffScenarioDto,
) -> Result<CliGit, ApiError> {
    // Any path of the scenario is a repository-relative path; validating and
    // trust-gating one through the router is what proves the repository is
    // open and trusted before the read lane is constructed.
    let _ = router.tool_path(repo_id, scenario.scenario_path())?;
    let root = router.tool_root(repo_id)?;
    Ok(CliGit::with_handle(&root, git.clone()))
}

/// Materialise every role of a plan into the staging directory and hand back
/// the role → file map the pure lane substitutes.
///
/// MERGED is staged as an ordinary writable copy. **No write-back loop is
/// wired**: the conflict dialog's existing flow
/// (`ConflictEditorDialog` → `saveResolution` → `mark_resolved`) reads the
/// working file, and a detached merge tool finishing in the background must
/// not change what that save commits. The tool therefore edits the staged
/// copy and the user resolves through the dialog (or copies the result over
/// the file); importing a written-back MERGED into the index is deliberately
/// left to that existing path rather than invented here — see the lane report.
fn stage(git_lane: &CliGit, plan: &DiffPlan) -> Result<HashMap<ToolRole, OsString>, ApiError> {
    let bundle = staging_bundle(plan)?;
    sweep_stale_bundles(&bundle);
    let mut files = HashMap::new();
    for entry in &plan.files {
        let bytes = read_source(git_lane, plan, entry)?;
        let name = staged_name(entry.role, plan);
        let path = bundle.join(name);
        std::fs::write(&path, &bytes).map_err(|_| {
            ApiError::new("external_tools.io", "error.io").with_context(path.display().to_string())
        })?;
        files.insert(entry.role, path.into_os_string());
    }
    Ok(files)
}

/// Where staging happens and why it may be discarded.
///
/// `cache_dir()` is the application's designated discardable location
/// (`main.rs::cache_dir`), which is the entire cleanup basis for staging: the
/// staged bytes are *copies* of content that remains in the repository (HEAD,
/// the index stages, the worktree), so staged files never need a delete
/// guarantee — losing any of them loses nothing. Concretely: every staging
/// call sweeps sibling bundles older than [`BUNDLE_MAX_AGE`] (the tool may
/// still have its own files open), and a launch that cannot even create its
/// bundle fails with the ordinary io error.
fn staging_dir() -> PathBuf {
    crate::cache_dir().join("tool-staging")
}

/// One staging run gets its own directory: role labels alone collide the
/// moment two diffs are open at once, and separate directories are also what
/// the age-based sweep in [`sweep_stale_bundles`] keys on.
fn staging_bundle(plan: &DiffPlan) -> Result<PathBuf, ApiError> {
    let dir = staging_dir().join(bundle_name(plan));
    std::fs::create_dir_all(&dir).map_err(|_| {
        ApiError::new("external_tools.io", "error.io").with_context(dir.display().to_string())
    })?;
    Ok(dir)
}

/// Bundle identity: scenario kind, an 8-hex OID or stash index, and a micro-
/// second timestamp.
///
/// The timestamp unit is the basis: two requests can land in the same
/// millisecond, never in the same microsecond of `SystemTime` resolution on
/// the platforms this app ships, so the name is unique per launch without a
/// random component to collide or clean up after. The OID (or stash index)
/// keeps the directory identifiable when a user looks at the cache.
fn bundle_name(plan: &DiffPlan) -> String {
    let identity = match plan.files.first().map(|file| &file.source) {
        Some(ContentSource::Commit { hex }) => hex.chars().take(8).collect(),
        Some(ContentSource::Stash { selector }) | Some(ContentSource::StashBase { selector }) => {
            format!(
                "stash{}",
                selector
                    .chars()
                    .filter(char::is_ascii_digit)
                    .collect::<String>()
            )
        }
        _ => "head".to_string(),
    };
    let micros = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_micros())
        .unwrap_or_default();
    format!("{}-{identity}-{micros}", kind_label(plan.kind))
}

/// Retention for old staging directories: one day.
///
/// Basis: a diff or merge tool is an interactive session — plausibly open
/// across a lunch break and across an application restart, so anything shorter
/// would delete files from under a tool the user is still reading; longer
/// turns a discardable cache directory into permanent garbage. The OS gives no
/// "tool still holds this file" signal to a separate process, so age is the
/// only honest signal, and the directory's discardable contract makes a wrong
/// guess cost zero.
const BUNDLE_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Best-effort sweep of sibling bundles past [`BUNDLE_MAX_AGE`]. Every failure
/// is ignored on purpose: this is garbage collection inside the discardable
/// cache, and a directory that refuses to die today is retried by the next
/// staging call rather than failing the user's diff.
fn sweep_stale_bundles(current: &Path) {
    let Ok(entries) = std::fs::read_dir(staging_dir()) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        if path == current || !path.is_dir() {
            continue;
        }
        let fresh = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .map(|modified| {
                now.duration_since(modified)
                    .map(|age| age <= BUNDLE_MAX_AGE)
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        if !fresh {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// The staged file name for one role: the role label plus the source file's
/// extension (`merged.rs`), because merge tools pick syntax highlighting from
/// the extension (2.14.4) — and *nothing* of the source name.
///
/// The name stays constant per role on purpose: a repository-chosen file name
/// becomes part of a path the launched tool opens (and on Windows may be
/// flattened into a `cmd.exe` line), so keeping repository bytes out of the
/// staging path keeps the executed line free of repository-derived text even
/// though the staging directory itself lives outside the repository.
/// Unusual extensions are not whitelisted — they are content-neutral — but
/// separators and control characters are dropped, so a Linux file name
/// containing a backslash cannot open a nested path when read on Windows.
fn staged_name(role: ToolRole, plan: &DiffPlan) -> OsString {
    let extension = Path::new(plan.path.file_name())
        .extension()
        .and_then(|ext| ext.to_str())
        .filter(|ext| {
            !ext.is_empty()
                && !ext.contains('\\')
                && !ext.contains('/')
                && !ext.contains(':')
                && !ext.chars().any(char::is_control)
        });
    match extension {
        Some(ext) => OsString::from(format!("{}.{}", role.label(), ext)),
        None => OsString::from(role.label()),
    }
}

/// Resolve one role's content source to bytes.
///
/// Missing content resolves to empty bytes, never to a refusal — the planner's
/// decision table (`domain::tool_roles`) and the reason 2-pane "vs empty"
/// renders add/delete everywhere. The revisions handed to the read lane are
/// exact: hex Oids from the plan, a HEAD lookup, or a `stash@{N}` selector
/// first *resolved* through `rev-parse`; caller-chosen revision syntax cannot
/// reach here (the plan rejects it, and `stash@{N}` never travels inside a
/// `revision:path` string because its braces are shell-fragile on Windows).
/// Fold one `BlobBytes` answer into the bytes this preview lane renders.
/// `Absent` keeps its old "vs empty" degradation — same answer for the same
/// reason: no content on this side renders as "vs empty". `TooLarge` must not
/// fold into that empty pane: handing an external diff tool an empty file for
/// content that exists is the refusal-as-absence bug class the `BlobBytes`
/// return type exists to prevent (D60 ④), and a preview can fail honestly.
fn blob_preview(answer: git_core::ports::BlobBytes, path: &str) -> Result<Vec<u8>, ApiError> {
    match answer {
        git_core::ports::BlobBytes::Bytes(bytes) => Ok(bytes),
        git_core::ports::BlobBytes::Absent => Ok(Vec::new()),
        git_core::ports::BlobBytes::TooLarge { size } => Err(ApiError::new(
            git_core::ports::E_BLOB_TOO_LARGE,
            "blob.too_large",
        )
        .with_context(format!("{path}: {size} bytes"))),
    }
}

fn read_source(git_lane: &CliGit, plan: &DiffPlan, entry: &RoleFile) -> Result<Vec<u8>, ApiError> {
    let empty: Vec<u8> = Vec::new();
    match &entry.source {
        ContentSource::Worktree => {
            // The same reader the diff viewer and the inline editor read through
            // (`GitRead::worktree_file_body` -> `fsread::read_one_editable`), which
            // replaces three separate shortcuts the raw `std::fs::read` here took:
            // it resolves the path through the traversal guard instead of
            // `root.join(plan.path)`, it compares `stat` size against
            // `WORKTREE_READ_LIMIT` *before* allocating, and it does not follow a
            // symlink out of the repository. The staging copy is then written back
            // to disk, so a shortcut here was worse than the same shortcut in the
            // viewer: an oversized or linked path used to be materialised and
            // re-written into the tool's bundle.
            //
            // The two refusals stay refusals. `Absent` is the only state that
            // legitimately renders "vs empty" (a deleted file); a locked file, a
            // permission problem or an over-cap file is not "an empty file", and a
            // preview built on that lie is the refusal-as-absence class `BlobBytes`
            // exists to prevent (D60 ④).
            match git_lane.worktree_file_body(&plan.path)? {
                git_core::ports::WorktreeFileBody::Present(bytes) => Ok(bytes),
                git_core::ports::WorktreeFileBody::Absent => Ok(empty),
                git_core::ports::WorktreeFileBody::NotFile => Err(ApiError::new(
                    "tools.staged_not_file",
                    "tools.staged_not_file",
                )
                .with_context(plan.path.as_str().to_string())),
                git_core::ports::WorktreeFileBody::TooLarge { size } => Err(ApiError::new(
                    "tools.staged_oversized",
                    "tools.staged_oversized",
                )
                .with_context(format!(
                    "{}: {size} / {} bytes",
                    plan.path.as_str(),
                    git_core::ports::WORKTREE_READ_LIMIT
                ))),
            }
        }
        ContentSource::Commit { hex } => {
            let (oid, missing) = resolve_commit(git_lane, hex)?;
            if missing {
                return Ok(empty);
            };
            Ok(blob_preview(
                git_lane.read_blob_at(&plan.path, oid)?,
                plan.path.as_str(),
            )?)
        }
        ContentSource::Stash { selector } => {
            let oid = stash_oid(git_lane, selector)?;
            Ok(blob_preview(
                git_lane.read_blob_at(&plan.path, oid)?,
                plan.path.as_str(),
            )?)
        }
        ContentSource::StashBase { selector } => {
            // Same first-parent rule as `stash::base_parent`; the stash
            // *commit* resolves through rev-parse (the selector's braces
            // never reach a `show` argument).
            let oid = stash_oid(git_lane, selector)?;
            let parents = git_lane.commit_meta(oid)?;
            match parents.and_then(|meta| meta.parents.first().copied()) {
                Some(base) => Ok(blob_preview(
                    git_lane.read_blob_at(&plan.path, base)?,
                    plan.path.as_str(),
                )?),
                // An entry without a parent commit is a git-level anomaly the
                // planner could not see; the diff degrades to "vs empty".
                None => Err(ApiError::new("stash.not_found", "stash.not_found")
                    .with_context(selector.clone())),
            }
        }
        ContentSource::ConflictStage { stage } => {
            let stages = git_lane.conflict_stages(&plan.path)?;
            let side = match *stage {
                tool_roles::STAGE_BASE => stages.base,
                tool_roles::STAGE_OURS => stages.ours,
                tool_roles::STAGE_THEIRS => stages.theirs,
                // The planner only ever emits the three constants above; a
                // future plan bug degrades to empty instead of panicking.
                _ => None,
            };
            Ok(side.unwrap_or(empty))
        }
        ContentSource::MergeBase { left, right } => {
            let Some(left_oid) = git_lane.rev_parse(left)? else {
                return Ok(empty);
            };
            let Some(right_oid) = git_lane.rev_parse(right)? else {
                return Ok(empty);
            };
            match git_lane.merge_base(left_oid, right_oid)? {
                Some(base) => Ok(blob_preview(
                    git_lane.read_blob_at(&plan.path, base)?,
                    plan.path.as_str(),
                )?),
                // Unrelated histories: the BASE pane is truthfully empty.
                None => Ok(empty),
            }
        }
    }
}

/// `hex` or `hex^1` (the plan's [`tool_roles::PARENT_SUFFIX`] contract) or the
/// single [`tool_roles::HEAD_MARKER`] to a commit id; the second element says
/// "this side does not exist" (unborn HEAD, rootless commit) and resolves to
/// empty bytes per the planner decision table.
fn resolve_commit(
    git_lane: &CliGit,
    hex: &str,
) -> Result<(git_core::domain::ids::Oid, bool), ApiError> {
    if hex == tool_roles::HEAD_MARKER {
        return match git_lane.head()? {
            Some(head) => Ok((head.id, false)),
            None => Ok((
                git_core::domain::ids::Oid::from_hex(&format!("{:040}", 0)).expect("zeros are hex"),
                true,
            )),
        };
    }
    if let Some(commit) = hex.strip_suffix(tool_roles::PARENT_SUFFIX) {
        let oid = git_core::domain::ids::Oid::from_hex(commit)
            .map_err(|_| ApiError::invalid_oid(commit))?;
        // A root commit has no parent → the LOCAL pane is empty ("vs empty").
        let meta = git_lane.commit_meta(oid)?;
        match meta.and_then(|meta| meta.parents.first().copied()) {
            Some(parent) => Ok((parent, false)),
            None => Ok((oid, true)),
        }
    } else {
        let oid =
            git_core::domain::ids::Oid::from_hex(hex).map_err(|_| ApiError::invalid_oid(hex))?;
        Ok((oid, false))
    }
}

/// A `stash@{N}` selector resolved to its commit id. The selector was
/// validated by the planner; resolving it through `rev-parse --verify` keeps
/// the braces inside one argv token the CLI adapter quotes as data, and a
/// vanished entry is its own reportable error rather than an empty diff.
fn stash_oid(git_lane: &CliGit, selector: &str) -> Result<git_core::domain::ids::Oid, ApiError> {
    let index = stash::parse_selector(selector).map_err(|_| {
        ApiError::new("stash.invalid_selector", "stash.invalid_selector")
            .with_context(selector.to_string())
    })?;
    let _ = index;
    git_lane.rev_parse(selector)?.ok_or_else(|| {
        ApiError::new("stash.not_found", "stash.not_found").with_context(selector.to_string())
    })
}

/// Program, arguments and display line for a resolved role command — the kind-
/// aware twin of `main.rs::plan_launch` (whose cmd-wrapper error names the
/// editor setting unconditionally, which would misreport a merge template).
/// Flattening happens exactly once, so the confirmation dialog and the spawn
/// cannot disagree.
fn plan_launch(
    command: &ToolCommand,
    kind: ToolKind,
) -> Result<(OsString, Vec<String>, String), ApiError> {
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
        .map_err(|error| launch_error(kind, error))?;
    Ok((
        OsString::from(tool_lane::CMD_EXE),
        vec![
            "/d".to_string(),
            "/s".to_string(),
            "/c".to_string(),
            line.clone(),
        ],
        format!("{} /d /s /c {line}", tool_lane::CMD_EXE),
    ))
}

/// Detached spawn returning the command line that was started — the same
/// contract as `main.rs::spawn_tool`: the tool owns the user's attention and
/// the Git client never blocks on it closing.
fn spawn_tool(command: &ToolCommand, kind: ToolKind) -> Result<String, ApiError> {
    // The display line is not named `display`: inside `tracing::warn!`, a
    // bare `display` resolves to the macro's own `field::display` helper, not
    // to the local binding.
    let (program, args, command_line) = plan_launch(command, kind)?;
    let mut process = std::process::Command::new(program);
    process.args(&args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        process.creation_flags(CREATE_NO_WINDOW);
    }
    match process.spawn() {
        Ok(_) => Ok(command_line),
        // The command line is the actionable context: it is what the user just
        // confirmed, so a failed spawn reports exactly that (2.10.4).
        Err(error) => {
            tracing::warn!(?error, command = %command_line, "external tool spawn failed");
            Err(ApiError::new("tools.launch_failed", "tools.launch_failed")
                .with_context(command_line))
        }
    }
}

/// Extensions a bare template word can resolve to when it has none — copy of
/// the shell-side helper in `main.rs` (mirrored per the lane rules; `main.rs`
/// is not editable here) and equally the OS's own resolution rule: Windows
/// appends `PATHEXT`, POSIX needs none.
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

/// Whether a template program exists, checked the way a spawn would check it
/// (display-only for the settings 「测试」; an unreadable directory is simply
/// not a hit). Same rule as `main.rs::program_is_available`.
fn program_is_available(program: &OsStr) -> bool {
    let name = Path::new(program);
    if name.is_absolute() || name.components().count() > 1 {
        return name.is_file();
    }
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    let suffixes = executable_suffixes();
    let stem = name.as_os_str().to_string_lossy().into_owned();
    let has_extension = Path::new(&stem).extension().is_some();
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

#[cfg(test)]
mod tests {
    //! The `Worktree` arm of [`read_source`] is the one role source this module
    //! reads off the filesystem, and whatever it returns is written into the
    //! staging bundle by [`stage`] — so a wrong answer here is not a wrong pane,
    //! it is bytes the tool then saves back over the user's file. Each test
    //! defends one answer of the four the shared reader can give:
    //!
    //! * a **directory** at the planned path refuses with `tools.staged_not_file`
    //!   — the shape the bare `root.join(path)` read used to fail on and report as
    //!   no content;
    //! * a **symlink** refuses with the same code and never stages its target,
    //!   which is the one shape that read actively left the repository;
    //! * a file past [`git_core::ports::WORKTREE_READ_LIMIT`] refuses with
    //!   `tools.staged_oversized` carrying its measured size against that same
    //!   constant, so a large asset cannot become an empty pane that a merge tool
    //!   then offers to save;
    //! * a **deleted** file still answers empty bytes — the only missing-content
    //!   state "vs empty" describes truthfully, and the assertion that regresses
    //!   first if a future edit folds the refusals back into absence;
    //! * an ordinary file round-trips byte for byte (the staged copy is a copy,
    //!   not a re-encoding);
    //! * a plan path carrying a `..` component is refused by the read lane's
    //!   traversal guard instead of being resolved by a `join`.
    //!
    //! These drive the real reader rather than a stand-in:
    //! `CliGit::worktree_file_body` answers in-process (`adapters/cli.rs`
    //! delegates to `fsread::read_one_editable`), so the fixture is a directory
    //! tree, no git process is spawned, and no `git init` is needed. Because the
    //! real ceiling is reachable this way, the over-cap case is exercised at
    //! [`git_core::ports::WORKTREE_READ_LIMIT`] itself with a sparse file
    //! (`set_len` moves only the EOF marker): the refusal proves the bytes were
    //! never allocated, which is the whole point of the size gate, and the
    //! exactly-at-the-ceiling half of the boundary is left to the constant's own
    //! test rather than a gigabyte of fixture.
    //!
    //! Not driven from here: [`stage`]'s write-back itself. Its first step
    //! creates a bundle inside the application cache directory — a real side
    //! effect outside the fixture — and the only read-dependent step it performs
    //! is `read_source`, whose `Err` it propagates by `?`.

    use super::*;
    use git_core::domain::ids::RepoPath;
    use git_core::ports::WORKTREE_READ_LIMIT;

    /// One fixture tree under the workspace's `.tmp/extools-76`, removed when the
    /// test ends. Under the workspace rather than `std::env::temp_dir` because a
    /// fixture of a *repository* belongs next to the checkout it imitates (same
    /// volume, same cleanup story as every `.tmp` probe in this project), and the
    /// `..` of `CARGO_MANIFEST_DIR` is how the other workspace-relative tests in
    /// this crate find it.
    struct Probe {
        tag: String,
        root: PathBuf,
        /// Files written beside the tree rather than inside it; the escape case
        /// needs a target that genuinely sits outside the root, and it still has
        /// to vanish with the test.
        externals: Vec<PathBuf>,
    }

    impl Probe {
        fn new(tag: &str) -> Self {
            let root = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join(".tmp")
                .join("extools-76")
                .join(tag);
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).expect("fixture root");
            Self {
                tag: tag.to_string(),
                root,
                externals: Vec::new(),
            }
        }

        /// The read lane under test, pointed at the fixture.
        fn lane(&self) -> CliGit {
            CliGit::new(&self.root)
        }

        /// The filesystem path of one repository-relative path inside the tree.
        /// Split on `/` and pushed component-wise exactly like the reader's own
        /// guard, so a test spelling `sub/dir` and the lane under test agree.
        fn fs_path(&self, relative: &str) -> PathBuf {
            let mut path = self.root.clone();
            for component in relative.split('/') {
                path.push(component);
            }
            path
        }

        fn write(&self, relative: &str, bytes: &[u8]) {
            let path = self.fs_path(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("fixture parent");
            }
            std::fs::write(path, bytes).expect("fixture write");
        }

        /// One file beside the tree, removed with it.
        fn sibling(&mut self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self
                .root
                .parent()
                .expect("fixture has a parent")
                .join(format!("{}-{name}", self.tag));
            std::fs::write(&path, bytes).expect("sibling write");
            self.externals.push(path.clone());
            path
        }
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
            for path in &self.externals {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    /// A planner-authored `worktreeVsHead` plan for `rel`, with the entry the
    /// planner maps to [`ContentSource::Worktree`] — so the entry under test is
    /// the one a real preview stages (and the assertion that it exists is the
    /// planner's own mapping, not something this module assumes).
    fn worktree_case(rel: &str) -> (DiffPlan, RoleFile) {
        let scenario = tool_roles::DiffScenario::WorktreeVsHead {
            path: rel.to_string(),
        };
        let plan = tool_roles::plan(&scenario).expect("a repository-relative path plans");
        let entry = plan
            .files
            .iter()
            .find(|file| file.source == ContentSource::Worktree)
            .cloned()
            .expect("worktreeVsHead stages the worktree twice");
        (plan, entry)
    }

    /// Make a symlink; `false` when the platform or the process token refused.
    fn make_symlink(target: &Path, link: &Path) -> bool {
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(target, link).is_ok();
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(target, link).is_ok();
        #[cfg(not(any(windows, unix)))]
        let made = false;
        made
    }

    /// The refusal keys are the literals `read_source` constructs: this crate has
    /// no message table of its own, so a rename here breaks alongside the copy in
    /// `ui/src/i18n/engineMessages.ts` and nothing else would notice.
    const NOT_FILE: &str = "tools.staged_not_file";
    const OVERSIZED: &str = "tools.staged_oversized";

    #[test]
    fn a_regular_file_stages_its_own_bytes_unchanged() {
        let probe = Probe::new("present");
        probe.write("src/notes.txt", b"first\r\nsecond\r\n");
        let lane = probe.lane();
        let (plan, entry) = worktree_case("src/notes.txt");
        // CRLF in, CRLF out: a read that normalised would have the external tool
        // diff line endings the repository never stored.
        assert_eq!(
            read_source(&lane, &plan, &entry).expect("a regular file reads"),
            b"first\r\nsecond\r\n",
            "the staged copy is a byte copy, not a re-encoding"
        );
    }

    #[test]
    fn a_deleted_file_still_stages_as_empty_rather_than_refusing() {
        // The point of routing this arm through `WorktreeFileBody` instead of
        // folding every failed read into absence: `Absent` keeps degrading, the
        // refusals stop. Remove this expectation and a locked or permission-denied
        // file is an empty pane again — and the tool then saves that back.
        let probe = Probe::new("deleted");
        probe.write("gone.txt", b"was here");
        std::fs::remove_file(probe.fs_path("gone.txt")).expect("delete fixture");
        let lane = probe.lane();
        let (plan, entry) = worktree_case("gone.txt");
        assert_eq!(
            read_source(&lane, &plan, &entry).expect("a delete is a diff, not a failure"),
            Vec::<u8>::new(),
            "\"vs empty\" is how every diff tool renders a deletion (planner decision table)"
        );
        // An empty file lands on the same bytes here, and is likewise no error:
        // the two states differ for the editor's create-on-save gate, not for a
        // staging copy, which is exactly as much folding as this lane is allowed.
        probe.write("empty.txt", b"");
        let (empty_plan, empty_entry) = worktree_case("empty.txt");
        assert_eq!(
            read_source(&lane, &empty_plan, &empty_entry).expect("an empty file reads"),
            Vec::<u8>::new()
        );
    }

    #[test]
    fn a_directory_at_the_planned_path_refuses_with_its_relative_path() {
        let probe = Probe::new("directory");
        probe.write("docs/diagram/inside.txt", b"x");
        let lane = probe.lane();
        let (plan, entry) = worktree_case("docs/diagram");
        let error = read_source(&lane, &plan, &entry)
            .expect_err("a directory has no file content for a tool to open");
        assert_eq!(error.code, NOT_FILE);
        assert_eq!(
            error.message_key, NOT_FILE,
            "both halves carry the key, the way every other refusal in this module does"
        );
        assert_eq!(
            error.context.as_deref(),
            Some("docs/diagram"),
            "the context is the repository-relative path the user recognises, never the joined path"
        );
    }

    #[test]
    fn a_symlink_at_the_planned_path_refuses_rather_than_staging_its_target() {
        let probe = Probe::new("symlink");
        probe.write("real.txt", b"target bytes");
        let link = probe.fs_path("link.txt");
        if !make_symlink(&probe.fs_path("real.txt"), &link) {
            // Loud on purpose: creating a link needs a privilege Windows may
            // withhold, and this is the one arm the previous
            // `std::fs::read(root.join(path))` followed *out* of the repository,
            // so a run that stopped asserting it must not look like a pass.
            eprintln!(
                "SKIPPED a_symlink_at_the_planned_path_refuses_rather_than_staging_its_target: \
                 this machine refused to create a symlink; the directory arm above covers the \
                 other `NotFile` shape"
            );
            return;
        }
        let lane = probe.lane();
        let (plan, entry) = worktree_case("link.txt");
        let error = read_source(&lane, &plan, &entry)
            .expect_err("a link is not the file the plan asked to stage");
        assert_eq!(error.code, NOT_FILE);
        assert_eq!(error.context.as_deref(), Some("link.txt"));
        let _ = std::fs::remove_file(&link);
    }

    #[test]
    fn a_file_past_the_read_limit_refuses_with_measured_size_against_the_ceiling() {
        let probe = Probe::new("oversized");
        let big = probe.fs_path("big.bin");
        std::fs::write(&big, []).expect("empty fixture");
        std::fs::File::options()
            .write(true)
            .open(&big)
            .expect("open for truncate")
            .set_len(WORKTREE_READ_LIMIT + 1)
            .expect("sparse extend");
        let lane = probe.lane();
        let (plan, entry) = worktree_case("big.bin");
        let error = read_source(&lane, &plan, &entry)
            .expect_err("one byte past the ceiling is a refusal, not an empty pane");
        assert_eq!(error.code, OVERSIZED);
        assert_eq!(error.message_key, OVERSIZED);
        // Rebuilt from the constant the reader gated on: the actionable sentence
        // is "this file is N bytes", and a cap repeated as a literal here would
        // silently bless whatever number the test was written against.
        let expected = format!(
            "big.bin: {} / {} bytes",
            WORKTREE_READ_LIMIT + 1,
            WORKTREE_READ_LIMIT
        );
        assert_eq!(error.context.as_deref(), Some(expected.as_str()));
        // The ceiling is per path: an ordinary file in the same staging run still
        // reads, so the refusal cannot degrade into "this diff is unreadable".
        probe.write("small.txt", b"still read");
        let (small_plan, small_entry) = worktree_case("small.txt");
        assert_eq!(
            read_source(&lane, &small_plan, &small_entry).expect("ordinary file beside it"),
            b"still read"
        );
    }

    #[test]
    fn an_escaping_plan_path_is_refused_by_the_guard_instead_of_being_joined() {
        // `RepoPath::new` rejects `..`, so a plan from the planner never carries
        // this shape; it reaches the reader from a `RepoPath` built straight from
        // git output, which is exactly what the previous `root.join(plan.path)`
        // resolved into a file outside the opened repository.
        let mut probe = Probe::new("escape");
        let outside = probe.sibling("outside.txt", b"outside bytes");
        probe.write("sub/inside.txt", b"inside");
        let lane = probe.lane();
        let plan = DiffPlan {
            path: RepoPath::from_git_output("sub/../outside.txt"),
            kind: ToolRoleScenarioKind::Diff,
            files: vec![RoleFile {
                role: ToolRole::Remote,
                source: ContentSource::Worktree,
            }],
        };
        let entry = plan.files[0].clone();
        let error = read_source(&lane, &plan, &entry)
            .expect_err("a `..` component must not reach the filesystem");
        assert_eq!(
            error.code,
            git_core::ports::E_INVALID_PATH,
            "a rejected traversal is the guard's own error, never the empty content a refusal became"
        );
        assert_eq!(error.context.as_deref(), Some("sub/../outside.txt"));
        // The escape target exists and holds content, so the assertion above is
        // about the guard and not about an empty fixture.
        assert_eq!(std::fs::read(&outside).expect("sentinel"), b"outside bytes");
    }
}
