//! `repo_discover` — the open-flow question "what is this path" over IPC
//! (DESIGN.md 2.13.4 「打开文件夹」).
//!
//! Thin by design: all decisions live in
//! [`git_core::domain::repo_locator`] so the CLI entry point can call the same
//! logic before any engine exists. The command only moves the path onto the
//! blocking pool — the upward walk plus a depth-bounded directory scan is
//! pure filesystem IO and must not run on an async worker thread that other
//! commands share (the `blocking` join contract in `main.rs`).
//!
//! The error contract is deliberate: every negative outcome the *user* can act
//! on (missing path, dropped file, no repository below) comes back as
//! `Ok(DiscoveryDto::Failure { reason })`, a typed value the UI maps to its own
//! error-card copy (DESIGN.md 5.10 「错误态」统一组件). An `Err(ApiError)` is
//! reserved for faults that mean the *question* could not be asked at all, and
//! the locator has no such fault — its only IO failures are precisely the
//! NotFound/PermissionDenied answers. Keeping failures in the value channel
//! also keeps this command out of the engine message-key registry
//! (`ui/scripts/check-i18n.mjs` scans `src-tauri/src` for `ApiError::new`
//! literals; introducing a key here would require locale work the typed
//! reasons already cover).

use git_core::api::ApiError;
use git_core::domain::repo_locator::{discover, DiscoveryDto};

use crate::blocking;

/// Locate what `path` means for the open flow: a repository (at or above the
/// path), a folder of candidate repositories, or a typed failure. See
/// [`git_core::domain::repo_locator`] for the full answer contract and the
/// scan bounds; this command runs it with the documented defaults.
#[tauri::command]
pub(crate) async fn repo_discover(
    path: String,
    request_id: crate::request::RequestId,
) -> Result<DiscoveryDto, ApiError> {
    crate::request::timed("repo_discover", None, &request_id, move || {
        blocking(move || Ok(discover(std::path::Path::new(&path)).into()))
    })
    .await
}
