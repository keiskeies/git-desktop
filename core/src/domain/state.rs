/// Lifecycle of one repository session (DESIGN.md 4.12.3 / 5.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepoSessionState {
    Opening,
    SnapshotLoading,
    Active,
    Suspended,
    Closing,
    Closed,
}

impl RepoSessionState {
    pub fn is_alive(self) -> bool {
        !matches!(self, Self::Closed)
    }

    pub fn can_transition_to(self, next: RepoSessionState) -> bool {
        use RepoSessionState::*;
        matches!(
            (self, next),
            (Opening, SnapshotLoading)
                | (Opening, Closing)
                | (SnapshotLoading, Active)
                | (SnapshotLoading, Closing)
                | (Active, Suspended)
                | (Active, Closing)
                | (Suspended, Active)
                | (Suspended, Closing)
                | (Closing, Closed)
        )
    }
}

/// Multi-step git operation state; illegal transitions surface a stable error so
/// the UI can explain *why* an action is blocked (2.10.2 / 2.10.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitOpState {
    Idle,
    Merging,
    Rebasing,
    CherryPicking,
    Reverting,
    /// A multi-step operation is paused on conflicts.
    ConflictBlocked,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("illegal git operation transition: {from:?} -> {to:?}")]
pub struct TransitionError {
    pub from: RepoSessionState,
    pub to: RepoSessionState,
}

impl RepoSessionState {
    pub fn transition(self, next: RepoSessionState) -> Result<Self, TransitionError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(TransitionError {
                from: self,
                to: next,
            })
        }
    }
}

impl GitOpState {
    pub fn is_idle(self) -> bool {
        matches!(self, Self::Idle)
    }

    pub fn is_multi_step(self) -> bool {
        !self.is_idle()
    }

    /// Commit is disabled while an operation is paused on conflicts (2.10.2).
    pub fn allows_commit(self) -> bool {
        matches!(self, Self::Idle)
    }

    /// Checkout/pull are blocked while an operation is in progress.
    pub fn allows_checkout(self) -> bool {
        self.is_idle()
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Self::Idle => "gitop.idle",
            Self::Merging => "gitop.merging",
            Self::Rebasing => "gitop.rebasing",
            Self::CherryPicking => "gitop.cherry_picking",
            Self::Reverting => "gitop.reverting",
            Self::ConflictBlocked => "gitop.conflict_blocked",
        }
    }
}

/// Presence of the marker files that describe an in-progress operation
/// (2.10.2). Detected from the snapshot layer; kept pure for testability.
///
/// `rebase_pause` is the one field here that is not a presence bit, and it is the
/// reason the others stopped being sufficient: `rebase_merge` answers "is a rebase in
/// progress", and every surface built on it therefore offers Continue/**Skip**/Abort
/// for all rebase states alike. At an `edit` stop that is wrong twice over — Skip
/// destroys the work the user just staged while exiting 0 with a success message
/// (measured; see `RebasePause`) — and "3 of 7" is the sentence that makes a pause
/// explicable at all. Keeping it on the flags rather than on a separate port method is
/// what makes it impossible for a snapshot to carry a rebase state and forget the
/// pause state: `Default` is `Running`, so an engine that cannot read markers reports
/// the absence rather than inventing a pause.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GitOpFlags {
    pub merge_head: bool,
    pub rebase_merge: bool,
    pub rebase_apply: bool,
    pub cherry_pick_head: bool,
    pub revert_head: bool,
    pub unmerged_paths: bool,
    pub rebase_pause: super::rebase::RebasePause,
}

impl GitOpFlags {
    /// Conflict is reported only when an operation is paused on conflicts or the
    /// index has unmerged stages without a running operation (e.g. an aborted
    /// merge leaves stale stages only after a manual reset, which is still a
    /// blocked state).
    pub fn detect(&self) -> GitOpState {
        if self.rebase_merge || self.rebase_apply {
            return if self.unmerged_paths {
                GitOpState::ConflictBlocked
            } else {
                GitOpState::Rebasing
            };
        }
        if self.merge_head {
            return if self.unmerged_paths {
                GitOpState::ConflictBlocked
            } else {
                GitOpState::Merging
            };
        }
        if self.cherry_pick_head {
            return if self.unmerged_paths {
                GitOpState::ConflictBlocked
            } else {
                GitOpState::CherryPicking
            };
        }
        if self.revert_head {
            return if self.unmerged_paths {
                GitOpState::ConflictBlocked
            } else {
                GitOpState::Reverting
            };
        }
        if self.unmerged_paths {
            return GitOpState::ConflictBlocked;
        }
        GitOpState::Idle
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RepoSessionState::*;

    #[test]
    fn session_lifecycle_allows_documented_paths() {
        let mut state = Opening;
        state = state.transition(SnapshotLoading).unwrap();
        state = state.transition(Active).unwrap();
        state = state.transition(Suspended).unwrap();
        state = state.transition(Active).unwrap();
        state = state.transition(Closing).unwrap();
        assert_eq!(state.transition(Closed).unwrap(), Closed);
    }

    #[test]
    fn illegal_transitions_rejected() {
        assert!(Opening.transition(Active).is_err());
        assert!(Closed.transition(Active).is_err());
        assert!(Active.transition(SnapshotLoading).is_err());
    }

    #[test]
    fn git_op_gates() {
        assert!(GitOpState::Idle.allows_commit());
        assert!(!GitOpState::ConflictBlocked.allows_commit());
        assert!(!GitOpState::Rebasing.allows_checkout());
        assert!(GitOpState::CherryPicking.is_multi_step());
    }

    #[test]
    fn marker_files_drive_operation_state() {
        assert_eq!(GitOpFlags::default().detect(), GitOpState::Idle);
        assert_eq!(
            GitOpFlags {
                merge_head: true,
                ..Default::default()
            }
            .detect(),
            GitOpState::Merging
        );
        assert_eq!(
            GitOpFlags {
                merge_head: true,
                unmerged_paths: true,
                ..Default::default()
            }
            .detect(),
            GitOpState::ConflictBlocked
        );
        assert_eq!(
            GitOpFlags {
                rebase_apply: true,
                ..Default::default()
            }
            .detect(),
            GitOpState::Rebasing
        );
        assert_eq!(
            GitOpFlags {
                cherry_pick_head: true,
                ..Default::default()
            }
            .detect(),
            GitOpState::CherryPicking
        );
        assert_eq!(
            GitOpFlags {
                revert_head: true,
                ..Default::default()
            }
            .detect(),
            GitOpState::Reverting
        );
        assert_eq!(
            GitOpFlags {
                unmerged_paths: true,
                ..Default::default()
            }
            .detect(),
            GitOpState::ConflictBlocked
        );
    }
}
