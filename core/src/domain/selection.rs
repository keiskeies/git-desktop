use super::change::ChangeKey;
use super::grouping::ChangeNode;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriState {
    None,
    Partial,
    All,
}

/// Immutable-set-style selection model keyed by (path, stage) rows.
/// Directory nodes derive their state from their descendant file rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    selected: BTreeSet<ChangeKey>,
}

impl Selection {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_keys(keys: impl IntoIterator<Item = ChangeKey>) -> Self {
        Self {
            selected: keys.into_iter().collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    pub fn len(&self) -> usize {
        self.selected.len()
    }

    pub fn is_selected(&self, key: &ChangeKey) -> bool {
        self.selected.contains(key)
    }

    pub fn selected(&self) -> &BTreeSet<ChangeKey> {
        &self.selected
    }

    pub fn clear(&mut self) {
        self.selected.clear();
    }

    pub fn insert(&mut self, key: ChangeKey) {
        self.selected.insert(key);
    }

    pub fn remove(&mut self, key: &ChangeKey) {
        self.selected.remove(key);
    }

    /// Parent row toggle: all selected -> clear subtree, otherwise select all
    /// (matches the tri-state contract in 5.3).
    pub fn toggle_keys(&mut self, keys: &[ChangeKey]) {
        if keys.is_empty() {
            return;
        }
        let all_selected = keys.iter().all(|key| self.selected.contains(key));
        if all_selected {
            for key in keys {
                self.selected.remove(key);
            }
        } else {
            for key in keys {
                self.selected.insert(key.clone());
            }
        }
    }

    pub fn toggle_node(&mut self, node: &ChangeNode) {
        self.toggle_keys(&node.keys());
    }

    pub fn state_of(&self, keys: &[ChangeKey]) -> TriState {
        if keys.is_empty() {
            return TriState::None;
        }
        let selected = keys
            .iter()
            .filter(|key| self.selected.contains(*key))
            .count();
        match selected {
            0 => TriState::None,
            n if n == keys.len() => TriState::All,
            _ => TriState::Partial,
        }
    }

    pub fn state_of_node(&self, node: &ChangeNode) -> TriState {
        self.state_of(&node.keys())
    }

    /// Drops rows that no longer exist after a snapshot refresh.
    pub fn retain_existing(&mut self, existing: &BTreeSet<ChangeKey>) {
        self.selected.retain(|key| existing.contains(key));
    }

    pub fn select_all(&mut self, keys: impl IntoIterator<Item = ChangeKey>) {
        self.selected.extend(keys);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::change::{Change, ChangeKind, Stage};
    use crate::domain::ids::RepoPath;

    fn key(path: &str, stage: Stage) -> ChangeKey {
        ChangeKey::new(RepoPath::new(path).unwrap(), stage)
    }

    #[test]
    fn tri_state_derivation() {
        let a = key("a.txt", Stage::Unstaged);
        let b = key("b.txt", Stage::Staged);
        let keys = vec![a.clone(), b.clone()];
        let mut selection = Selection::new();
        assert_eq!(selection.state_of(&keys), TriState::None);
        selection.insert(a);
        assert_eq!(selection.state_of(&keys), TriState::Partial);
        selection.insert(b);
        assert_eq!(selection.state_of(&keys), TriState::All);
    }

    #[test]
    fn toggle_from_partial_selects_all_and_from_all_clears() {
        let a = key("a.txt", Stage::Unstaged);
        let b = key("b.txt", Stage::Unstaged);
        let keys = vec![a.clone(), b.clone()];
        let mut selection = Selection::new();
        selection.insert(a.clone());
        selection.toggle_keys(&keys);
        assert_eq!(selection.state_of(&keys), TriState::All);
        selection.toggle_keys(&keys);
        assert_eq!(selection.state_of(&keys), TriState::None);
    }

    #[test]
    fn stage_is_part_of_row_identity() {
        let staged = key("a.txt", Stage::Staged);
        let unstaged = key("a.txt", Stage::Unstaged);
        let mut selection = Selection::new();
        selection.insert(staged.clone());
        assert!(selection.is_selected(&staged));
        assert!(!selection.is_selected(&unstaged));
    }

    #[test]
    fn retain_prunes_stale_rows() {
        let a = key("a.txt", Stage::Unstaged);
        let b = key("b.txt", Stage::Unstaged);
        let mut selection = Selection::from_keys([a.clone(), b.clone()]);
        let existing = BTreeSet::from([b.clone()]);
        selection.retain_existing(&existing);
        assert!(!selection.is_selected(&a));
        assert!(selection.is_selected(&b));
    }

    #[test]
    fn node_toggle_propagates_to_children() {
        let change = Change::new(
            RepoPath::new("dir/a.txt").unwrap(),
            ChangeKind::Modified,
            Stage::Unstaged,
        );
        let node = crate::domain::grouping::ChangeNode::leaf(change);
        let mut selection = Selection::new();
        selection.toggle_node(&node);
        assert_eq!(selection.len(), 1);
    }
}
