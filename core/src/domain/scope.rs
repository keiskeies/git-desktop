use super::change::{Change, ChangeKey, ChangeKind};
use super::ids::RepoPath;
use std::collections::BTreeSet;

/// Commit scope split derived from the panel selection (DESIGN.md 2.2 / M1
/// Step 2): tracked changes are committable as-is, untracked files are added
/// first, and conflicts block the commit entirely (IDEA semantics).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitScope {
    pub tracked: Vec<Change>,
    pub untracked: Vec<Change>,
    pub conflicts: Vec<Change>,
}

impl CommitScope {
    pub fn from_selection(changes: &[Change], selected: &BTreeSet<ChangeKey>) -> Self {
        let mut scope = Self::default();
        let mut seen: BTreeSet<RepoPath> = BTreeSet::new();
        for change in changes {
            if !selected.contains(&change.key()) {
                continue;
            }
            if !seen.insert(change.path.clone()) {
                continue;
            }
            match change.kind {
                ChangeKind::Conflict => scope.conflicts.push(change.clone()),
                ChangeKind::Untracked => scope.untracked.push(change.clone()),
                _ => scope.tracked.push(change.clone()),
            }
        }
        scope
    }

    /// True when there is actual commit work. Conflicts alone do not count.
    pub fn is_empty(&self) -> bool {
        self.tracked.is_empty() && self.untracked.is_empty()
    }

    pub fn has_conflicts(&self) -> bool {
        !self.conflicts.is_empty()
    }

    pub fn file_count(&self) -> usize {
        self.tracked.len() + self.untracked.len()
    }

    /// Paths handed to the write lane, in deterministic order.
    ///
    /// These are the paths whose *content* the commit carries, and the set the
    /// line-ending gate reads working-tree bytes for. A rename contributes only its
    /// destination here: the source has no working-tree file to read, and reporting
    /// it would make the gate answer "this file is not on disk" about a rename the
    /// user just performed.
    pub fn paths(&self) -> Vec<RepoPath> {
        let mut paths: Vec<RepoPath> = self
            .tracked
            .iter()
            .chain(self.untracked.iter())
            .map(|change| change.path.clone())
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }

    /// Paths a selected rename leaves behind, in deterministic order.
    ///
    /// A rename is presented as one row and committed as one change, so the source
    /// has to travel with it: a tree built from [`Self::paths`] alone writes the new
    /// name and keeps the old one, and the file the user renamed comes back on the
    /// next commit. The write lane removes these from the baseline tree; it does not
    /// stage them, because the index already dropped them when the rename was staged.
    ///
    /// Sources that are themselves selected (both sides appear as rows) are still
    /// listed here — [`CommitRequest`](super::commit::CommitRequest) keeps them out
    /// of the removal set so the row the user picked wins.
    pub fn removals(&self) -> Vec<RepoPath> {
        let mut paths: Vec<RepoPath> = self
            .tracked
            .iter()
            .chain(self.untracked.iter())
            .filter_map(|change| change.rename_pair())
            .map(|(old, _)| old.clone())
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::change::Stage;

    fn change(path: &str, kind: ChangeKind, stage: Stage) -> Change {
        Change::new(RepoPath::new(path).unwrap(), kind, stage)
    }

    #[test]
    fn splits_tracked_untracked_conflicts() {
        let changes = vec![
            change("a.txt", ChangeKind::Modified, Stage::Staged),
            change("b.txt", ChangeKind::Untracked, Stage::Unstaged),
            change("c.txt", ChangeKind::Conflict, Stage::Unstaged),
            change("d.txt", ChangeKind::Added, Stage::Unstaged),
        ];
        let selection: BTreeSet<ChangeKey> = changes.iter().map(|c| c.key()).collect();
        let scope = CommitScope::from_selection(&changes, &selection);
        assert_eq!(scope.tracked.len(), 2);
        assert_eq!(scope.untracked.len(), 1);
        assert_eq!(scope.conflicts.len(), 1);
        assert!(!scope.is_empty());
        assert_eq!(scope.paths().len(), 3);
    }

    #[test]
    fn duplicate_stage_rows_count_once() {
        let changes = vec![
            change("a.txt", ChangeKind::Modified, Stage::Staged),
            change("a.txt", ChangeKind::Modified, Stage::Unstaged),
        ];
        let selection: BTreeSet<ChangeKey> = changes.iter().map(|c| c.key()).collect();
        let scope = CommitScope::from_selection(&changes, &selection);
        assert_eq!(scope.file_count(), 1);
        assert_eq!(scope.paths(), vec![RepoPath::new("a.txt").unwrap()]);
    }

    #[test]
    fn conflicts_alone_do_not_create_commit_work() {
        let changes = vec![change("c.txt", ChangeKind::Conflict, Stage::Unstaged)];
        let selection: BTreeSet<ChangeKey> = changes.iter().map(|c| c.key()).collect();
        let scope = CommitScope::from_selection(&changes, &selection);
        assert!(scope.is_empty());
        assert!(scope.has_conflicts());
    }

    #[test]
    fn empty_selection_is_empty_scope() {
        let changes = vec![change("a.txt", ChangeKind::Modified, Stage::Unstaged)];
        let scope = CommitScope::from_selection(&changes, &BTreeSet::new());
        assert!(scope.is_empty());
    }
}
