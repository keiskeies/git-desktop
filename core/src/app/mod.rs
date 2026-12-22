//! Application services: RepoSession actor and RepoRouter facade
//! (DESIGN.md 4.12.2 / 4.12.3).

use crate::ports::{GitError, GitRead, GitSync, GitWrite, ModuleRootDetector};
use std::path::Path;
use std::sync::Arc;

pub mod branchtree;
pub mod coalesce;
pub mod diff;
pub mod eol;
pub mod executors;
pub mod frames;
pub mod jobs;
pub mod oplog;
pub mod published;
pub mod router;
pub mod session;
pub mod side;
pub mod snapshot_cache;
pub mod suspension;
pub mod watcher;

pub use published::PublishedSnapshots;

/// Factories keep the router testable: production wires gix/git2/cli, tests
/// inject fakes (DESIGN.md 4.12.8).
pub type ReadFactory = Arc<dyn Fn(&Path) -> Result<Box<dyn GitRead>, GitError> + Send + Sync>;
/// Optional second read lane for capabilities the primary engine does not serve
/// (gix -> system git fallback, DESIGN.md 4.12.1 / O5).
pub type ReadFallbackFactory =
    Arc<dyn Fn(&Path) -> Result<Box<dyn GitRead>, GitError> + Send + Sync>;
pub type WriteFactory = Arc<dyn Fn(&Path) -> Result<Box<dyn GitWrite>, GitError> + Send + Sync>;
pub type SyncFactory = Arc<dyn Fn(&Path) -> Result<Box<dyn GitSync>, GitError> + Send + Sync>;
pub type DetectorFactory = Arc<dyn Fn() -> Box<dyn ModuleRootDetector> + Send + Sync>;
pub type CloneFactory = Arc<dyn Fn() -> Box<dyn crate::ports::GitClone> + Send + Sync>;
/// Worktree registry lane (DESIGN.md 2.9.2). Separately optional because it is the one
/// lane with no in-process engine: gix exposes the admin directory but documents no
/// worktree-creation API, and git2 wraps libgit2, whose `git_worktree` layer was still
/// marked experimental at the version this project pins. Forwarding to system git is the
/// only honest implementation, so a build without a usable git binary has to show
/// `worktree.unavailable` rather than an empty list — an empty list would read as "this
/// repository has no worktrees", which is a different claim.
pub type WorktreeFactory =
    Arc<dyn Fn(&Path) -> Result<Box<dyn crate::ports::GitWorktree>, GitError> + Send + Sync>;
/// Submodule mutation lane (DESIGN.md 2.9.2 "Init/Update/Sync"). Separately optional
/// for the same reason as [`WorktreeFactory`]: `git submodule update` clones child
/// repositories, runs child hooks and may reach a network remote, so no in-process
/// engine in this project's dependency set implements it (gix has no submodule
/// update command and git2's `submodule_update` cannot carry the argv-level options
/// this lane needs — hook suppression, `protocol.file.allow`, pathspecs). Without a
/// git binary the panel must answer `submodule.unavailable`, not an accepted no-op:
/// a mutation that silently did nothing is the one reply a user cannot detect.
/// The read side needs no factory of its own because the listing is a read and
/// already travels on the read lanes.
pub type SubmoduleFactory =
    Arc<dyn Fn(&Path) -> Result<Box<dyn crate::ports::GitSubmodule>, GitError> + Send + Sync>;
/// Git LFS lane (DESIGN.md 2.10.4 / D88). Optional for a reason the other lanes do not
/// share: git-lfs is a *separate binary* that a working Git install does not imply
/// (measured — a machine with git 2.56 and no `git-lfs` answers `git lfs …` with
/// 「'lfs' is not a git command」 at rc 1), so this lane is the only one that is
/// routinely absent in the field.
///
/// Absence has to stay visible rather than collapse into an empty list because this
/// lane holds **every** LFS reading, not just the mutations: the availability probe, the
/// tracked set, the object cache and the per-path head reads all live on it. A worktree
/// or submodule lane can therefore degrade to "read works, actions do not", but here the
/// panel would have to display a table built from nothing — which is exactly the
/// 「以指针展示」-without-saying-so failure DESIGN's 状态表 forbids. So
/// [`crate::app::session::RepoSession::lfs_lane`] answers `lfs.unavailable`, and the
/// adapter's own probe answers `lfs.binary_missing` when the lane exists but git-lfs
/// does not.
///
/// Separately optional from [`SyncFactory`] even though one adapter type implements both
/// ports (`adapters::cli::CliSync`): reusing the sync lane would make a
/// git-less-session impossible to express, and one lane per port is what keeps
/// 「推送失败」 and 「LFS 对象上传失败」 reportable as two different facts.
pub type LfsFactory =
    Arc<dyn Fn(&Path) -> Result<Box<dyn crate::ports::GitLfs>, GitError> + Send + Sync>;

/// Removes the Windows verbatim prefix (`\\?\`) so RepoId, settings keys and
/// the UI show `D:\repo` instead of the extended-length form. I/O still uses
/// the canonical path held by the session.
pub fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy().to_string();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text
    }
}

/// Git console output is clipped per stream to keep one IPC message under the
/// 1MB transport budget (4.12.4); the UI shows a truncation notice.
pub const MAX_CONSOLE_OUTPUT_BYTES: usize = 512 * 1024;

/// The largest `limit` one Log request may ask for: the page size DESIGN.md 4.5
/// specifies (「提交时间线分页：每次 1000 条」), which the UI spends per query
/// (`ui/src/store/logStore.ts` `LOG_ROW_BUDGET`) and `bench log` times per fetch
/// (`PAGE_SIZE`), so all three measure and request the same page the spec names.
///
/// Deliberately **not** justified as a payload cap. The 1MB line (4.10) is enforced by the
/// frame codec ([`crate::api::frames`], parked by [`crate::app::frames::FrameVault`]), which
/// splits an over-cap answer instead of shrinking it — `repo_log` answers through
/// `framed` precisely because 1000 rows of a wide repository can exceed the cap. A row cap
/// cannot be that cap's mechanism, and claiming it was would hide the fact that the real
/// bound is the codec.
///
/// What the clamp does bound is one round trip's walk: volume across rounds is the
/// session's job ([`MAX_TRACKED_LOG_ROWS`]), and the walk stops at its own scan bound.
pub const MAX_LOG_PAGE: u32 = 1000;

/// What one session may spend on cross-page Log dedup memory, in ledger entries
/// (D94 ①; consumed by `RepoSession::retain_log_walks`).
///
/// Why entries and not ledgers: one [`crate::domain::logwalk::LogWalkLedger`]
/// costs about 32 bytes per entry — the figure
/// [`crate::domain::logwalk::MAX_LEDGER_ENTRIES`] itself is budgeted by — so a
/// row count is the only unit that says something about memory when the ledgers
/// are all different sizes. The session's per-walk cap is therefore derived,
/// `MAX_TRACKED_LOG_ROWS / MAX_LEDGER_ENTRIES`, and moves with the domain's own
/// number instead of growing a second, unrelated cap.
///
/// Why 1_000_000: that is ≈32 MiB, deliberately **half** the 64 MB in-memory
/// diff cache this same session is already granted (4.12 architecture diagram,
/// 5.x cache table). The asymmetry is the point — a diff-cache entry saves the
/// rendering of bytes the user is looking at, while a ledger entry only ever
/// saves scan work the frontier would otherwise repeat. The smaller budget goes
/// on the smaller benefit.
///
/// Why this need not also protect the 挂起仓库成本 ≤ 10 MB line (3, 4.7):
/// [`session::RepoSession::suspend`] clears `log_walks` outright (alongside the
/// 提交模型 caches it already dropped), and only one repository is Active at a
/// time, so the worst case is this one budget plus whatever the suspended tabs
/// keep — and they keep none of it — not ten copies of it.
///
/// Deliberately not derived from [`MAX_LOG_PAGE`] or the UI's row budget: both
/// clamp one round trip, this bounds a walk's lifetime memory across many
/// rounds. Same distinction
/// [`crate::domain::logwalk::MAX_LEDGER_ENTRIES`] draws against
/// [`MAX_LOG_PAGE`], one level up.
pub const MAX_TRACKED_LOG_ROWS: usize = 1_000_000;

/// History-dropdown depth (5.3 shows a compact menu; IDEA keeps ~10-25).
pub const RECENT_MESSAGES_LIMIT: u32 = 20;
