//! Which blocking executor a command runs on (DESIGN.md 4.12.3 「重活进专用阻塞
//! 执行器」).
//!
//! The type is here rather than beside the pools it describes ([`crate::app::executors`],
//! which re-exports it) for one reason: the function that *decides* the lane has to live
//! where the commands are declared, because only that file can be written as a match the
//! compiler checks for exhaustiveness — [`crate::api::command_tags::command_lane`], the
//! third arm-per-variant table in this directory. If `Lane` lived in `app`, that table
//! would need `app` to exist, and `api` is the layer every other layer may depend on but
//! which may depend on none of them (4.12.2 「依赖方向只允许向内」). A definition in the
//! lowest layer plus a re-export where it is used is the only shape that keeps both rules.
//!
//! It is also why the enum has no knowledge of threads, queues or error codes. Those are
//! properties of the executor; a lane as seen from the command table is only a name for
//! 「this is repaint work」 versus 「this is work the user waits on」.

/// The dedicated executor a repository command is handed to.
///
/// Two because the design sizes two, and the two are genuinely different waits — see
/// DESIGN.md 4.12.3 and the derivations in [`crate::app::executors`]. A third would be a
/// placeholder: every command measured so far is either something a panel repaints from or
/// something that writes the repository or asks a remote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    /// Short, non-destructive, no network: the work a panel repaints from.
    ///
    /// Not 「commands that call the read port」. The distinction is deliberate and
    /// cost several mis-classifications before it was written down: the status repaint
    /// reaches [`crate::ports::GitWrite::staged_changes`] through
    /// `RepoSession::merged_changes`, and `staged_changes` is an index-vs-HEAD-tree diff
    /// that writes nothing (`adapters/git2.rs`, 「an external `git add` … moves the staged
    /// half of the status without this session writing anything」). Routing by port
    /// *identity* would therefore move every change-tree repaint onto the mutation pool —
    /// two threads, shared with every push and fetch — which is precisely the frozen-panel
    /// failure 4.12.3 was written to prevent. The discriminator is what the command *does
    /// to the world* and how long it takes, not which trait object it holds.
    Read,
    /// Destructive, network-bound, or minutes-long: staging, checkout, commit, fetch,
    /// push, LFS transfer, worktree and submodule changes, `fsck`, the git console.
    ///
    /// Includes the read-only commands that reach a remote — `updatePreview` prunes remote
    /// tracking refs, `probeHostKey` connects, `remotes` and `credentialTargets` shell out
    /// to `git remote` and `git config` — because the thing being bounded is *time spent*,
    /// and a command whose duration belongs to a network peer does not belong on the pool
    /// that exists to answer in milliseconds. A refused read is invisible a moment later;
    /// a read that took nine seconds is not, and no error code forgives it.
    Mutation,
}
