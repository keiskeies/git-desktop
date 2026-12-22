use super::change::{Change, ChangeKey, ChangeKind};
use super::ids::RepoPath;
use std::collections::BTreeSet;

/// Rollback Changes dialog request (2.2 / 5.3). Untracked files never enter the
/// dialog; conflicts are rejected like commits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RollbackRequest {
    /// Paths restored from HEAD.
    pub tracked: Vec<RepoPath>,
    /// Added files removed from the index; disk copies only when `delete_added`.
    pub added: Vec<RepoPath>,
    pub delete_added: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackKindSummary {
    Modified,
    Added,
    Deleted,
    Renamed,
    TypeChanged,
}

impl RollbackKindSummary {
    /// IDEA's summary word, e.g. `1 modified`.
    pub fn word(self) -> &'static str {
        match self {
            Self::Modified => "modified",
            Self::Added => "added",
            Self::Deleted => "deleted",
            Self::Renamed => "renamed",
            Self::TypeChanged => "type changed",
        }
    }

    pub fn from_kind(kind: ChangeKind) -> Option<Self> {
        match kind {
            ChangeKind::Modified => Some(Self::Modified),
            ChangeKind::Added => Some(Self::Added),
            ChangeKind::Deleted => Some(Self::Deleted),
            ChangeKind::Renamed => Some(Self::Renamed),
            ChangeKind::TypeChanged => Some(Self::TypeChanged),
            ChangeKind::Untracked | ChangeKind::Conflict => None,
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RollbackError {
    #[error("rollback.nothing_selected")]
    NothingSelected,
    #[error("rollback.conflicts_blocked")]
    ConflictsBlocked,
}

impl RollbackError {
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::NothingSelected => "rollback.nothing_selected",
            Self::ConflictsBlocked => "rollback.conflicts_blocked",
        }
    }
}

impl RollbackRequest {
    pub fn from_selection(
        changes: &[Change],
        selected: &BTreeSet<ChangeKey>,
        delete_added: bool,
    ) -> Result<Self, RollbackError> {
        let mut tracked: BTreeSet<RepoPath> = BTreeSet::new();
        let mut added: BTreeSet<RepoPath> = BTreeSet::new();
        let mut conflicts = false;
        for change in changes {
            if !selected.contains(&change.key()) {
                continue;
            }
            match change.kind {
                ChangeKind::Conflict => conflicts = true,
                ChangeKind::Untracked => {}
                ChangeKind::Added => {
                    added.insert(change.path.clone());
                }
                _ => {
                    tracked.insert(change.path.clone());
                }
            }
        }
        if conflicts {
            return Err(RollbackError::ConflictsBlocked);
        }
        if tracked.is_empty() && added.is_empty() {
            return Err(RollbackError::NothingSelected);
        }
        Ok(Self {
            tracked: tracked.into_iter().collect(),
            added: added.into_iter().collect(),
            delete_added,
        })
    }

    pub fn file_count(&self) -> usize {
        self.tracked.len() + self.added.len()
    }

    pub fn has_added(&self) -> bool {
        !self.added.is_empty()
    }

    /// Bottom summary rows in deterministic order: tracked kinds first, then
    /// added. Counts deduplicate rows by path.
    pub fn summary(&self, changes: &[Change]) -> Vec<(RollbackKindSummary, usize)> {
        let selected: BTreeSet<&RepoPath> = self.tracked.iter().chain(self.added.iter()).collect();
        let mut counts: Vec<(RollbackKindSummary, usize)> = Vec::new();
        for kind in [
            RollbackKindSummary::Modified,
            RollbackKindSummary::Deleted,
            RollbackKindSummary::Renamed,
            RollbackKindSummary::TypeChanged,
            RollbackKindSummary::Added,
        ] {
            let count = changes
                .iter()
                .filter(|change| selected.contains(&change.path))
                .filter(|change| RollbackKindSummary::from_kind(change.kind) == Some(kind))
                .map(|change| &change.path)
                .collect::<BTreeSet<_>>()
                .len();
            if count > 0 {
                counts.push((kind, count));
            }
        }
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::change::Stage;

    fn change(path: &str, kind: ChangeKind) -> Change {
        Change::new(RepoPath::new(path).unwrap(), kind, Stage::Unstaged)
    }

    #[test]
    fn splits_tracked_and_added_and_excludes_untracked() {
        let changes = vec![
            change("a.txt", ChangeKind::Modified),
            change("b.txt", ChangeKind::Added),
            change("c.txt", ChangeKind::Untracked),
            change("d.txt", ChangeKind::Deleted),
        ];
        let selected: BTreeSet<ChangeKey> = changes.iter().map(|c| c.key()).collect();
        let request = RollbackRequest::from_selection(&changes, &selected, true).unwrap();
        assert_eq!(
            request.tracked,
            vec![
                RepoPath::new("a.txt").unwrap(),
                RepoPath::new("d.txt").unwrap()
            ]
        );
        assert_eq!(request.added, vec![RepoPath::new("b.txt").unwrap()]);
        assert!(request.delete_added);
        assert_eq!(request.file_count(), 3);
    }

    #[test]
    fn conflicts_reject_rollback() {
        let changes = vec![change("c.txt", ChangeKind::Conflict)];
        let selected: BTreeSet<ChangeKey> = changes.iter().map(|c| c.key()).collect();
        assert_eq!(
            RollbackRequest::from_selection(&changes, &selected, false).unwrap_err(),
            RollbackError::ConflictsBlocked
        );
    }

    #[test]
    fn untracked_only_is_nothing_selected() {
        let changes = vec![change("c.txt", ChangeKind::Untracked)];
        let selected: BTreeSet<ChangeKey> = changes.iter().map(|c| c.key()).collect();
        assert_eq!(
            RollbackRequest::from_selection(&changes, &selected, false).unwrap_err(),
            RollbackError::NothingSelected
        );
    }

    #[test]
    fn summary_counts_distinct_files() {
        let changes = vec![
            change("a.txt", ChangeKind::Modified),
            Change::new(
                RepoPath::new("a.txt").unwrap(),
                ChangeKind::Modified,
                Stage::Staged,
            ),
        ];
        let request = RollbackRequest {
            tracked: vec![RepoPath::new("a.txt").unwrap()],
            added: Vec::new(),
            delete_added: false,
        };
        let summary = request.summary(&changes);
        assert_eq!(summary, vec![(RollbackKindSummary::Modified, 1)]);
    }
}
