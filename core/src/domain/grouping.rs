use super::change::{Change, ChangeKind};
use super::ids::RepoPath;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const UNVERSIONED_LABEL: &str = "(Unversioned Files)";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupMode {
    Directory,
    Module,
}

/// One node of the Commit panel change tree. Directory nodes may compress a
/// single-child chain (`xpack-interface/src/main/java`) exactly like IDEA.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeNode {
    /// Display name; for compressed dirs this is the joined segment chain.
    pub name: String,
    /// Repository-relative path of the directory (or file for leaves).
    pub path: String,
    pub is_dir: bool,
    pub change: Option<Change>,
    pub children: Vec<ChangeNode>,
    pub file_count: usize,
}

impl ChangeNode {
    pub fn leaf(change: Change) -> Self {
        Self {
            name: change.path.file_name().to_string(),
            path: change.path.as_str().to_string(),
            is_dir: false,
            change: Some(change),
            children: Vec::new(),
            file_count: 1,
        }
    }

    pub fn directory(name: String, path: String) -> Self {
        Self {
            name,
            path,
            is_dir: true,
            change: None,
            children: Vec::new(),
            file_count: 0,
        }
    }

    /// All selectable row keys below this node (leaf = itself).
    pub fn collect_keys(&self, out: &mut Vec<super::change::ChangeKey>) {
        if let Some(change) = &self.change {
            out.push(change.key());
        }
        for child in &self.children {
            child.collect_keys(out);
        }
    }

    pub fn keys(&self) -> Vec<super::change::ChangeKey> {
        let mut out = Vec::new();
        self.collect_keys(&mut out);
        out
    }
}

/// Selectable rows (files) of a set of roots in display order.
pub fn collect_keys(nodes: &[ChangeNode]) -> Vec<super::change::ChangeKey> {
    let mut out = Vec::new();
    for node in nodes {
        node.collect_keys(&mut out);
    }
    out
}

#[derive(Debug)]
struct TempNode {
    name: String,
    children: BTreeMap<String, TempNode>,
    files: Vec<Change>,
}

impl TempNode {
    fn root() -> Self {
        Self {
            name: String::new(),
            children: BTreeMap::new(),
            files: Vec::new(),
        }
    }

    fn insert(&mut self, components: &[&str], change: Change) {
        let Some((_last, dirs)) = components.split_last() else {
            self.files.push(change);
            return;
        };
        let mut node = self;
        for head in dirs {
            node = node
                .children
                .entry((*head).to_string())
                .or_insert_with(|| TempNode {
                    name: (*head).to_string(),
                    children: BTreeMap::new(),
                    files: Vec::new(),
                });
        }
        node.files.push(change);
    }
}

fn finish(node: TempNode, parent_path: &str) -> ChangeNode {
    let dir_path = if parent_path.is_empty() {
        node.name.clone()
    } else if node.name.is_empty() {
        parent_path.to_string()
    } else {
        format!("{parent_path}/{}", node.name)
    };

    let mut children: Vec<ChangeNode> = node
        .children
        .into_values()
        .map(|child| finish(child, &dir_path))
        .collect();
    let mut files: Vec<ChangeNode> = node.files.into_iter().map(ChangeNode::leaf).collect();
    let has_files = !files.is_empty();

    sort_dir_children(&mut children);
    files.sort_by(|a, b| a.path.cmp(&b.path));

    // Compress single-directory chains without files (IDEA shows the joined path
    // on one row), e.g. `src/main/java`.
    if !has_files && children.len() == 1 && children[0].is_dir {
        let mut only = children.pop().expect("checked len");
        let name = if node.name.is_empty() {
            only.name
        } else {
            format!("{}/{}", node.name, only.name)
        };
        only.name = name;
        return only;
    }

    children.extend(files);
    let mut node = ChangeNode {
        name: node.name,
        path: dir_path,
        is_dir: true,
        change: None,
        children,
        file_count: 0,
    };
    node.file_count = node
        .children
        .iter()
        .map(|c| c.file_count)
        .sum::<usize>()
        .max(usize::from(node.children.is_empty()));
    node
}

fn sort_dir_children(children: &mut [ChangeNode]) {
    children.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
}

fn is_untracked(change: &Change) -> bool {
    matches!(change.kind, ChangeKind::Untracked)
}

fn module_of<'a>(path: &RepoPath, roots: &'a [RepoPath]) -> Option<&'a RepoPath> {
    roots
        .iter()
        .filter(|root| path.starts_with_path(root))
        .max_by_key(|root| root.as_str().len())
}

/// Builds the Commit panel tree. Untracked files always live under the
/// `Unversioned Files` root, independent of the grouping mode (2.2 / 5.3).
pub fn build_change_tree(
    changes: &[Change],
    mode: GroupMode,
    module_roots: &[RepoPath],
) -> Vec<ChangeNode> {
    let mut roots: Vec<ChangeNode> = Vec::new();

    match mode {
        GroupMode::Directory => {
            let mut tracked = TempNode::root();
            for change in changes.iter().filter(|c| !is_untracked(c)) {
                let components: Vec<&str> = change.path.components().collect();
                tracked.insert(&components, change.clone());
            }
            let mut top: Vec<ChangeNode> = tracked
                .children
                .into_values()
                .map(|child| finish(child, ""))
                .collect();
            // Files directly at repository root stay at the top level.
            let mut root_files: Vec<ChangeNode> =
                tracked.files.into_iter().map(ChangeNode::leaf).collect();
            sort_dir_children(&mut top);
            root_files.sort_by(|a, b| a.path.cmp(&b.path));
            top.extend(root_files);
            roots.extend(top);
        }
        GroupMode::Module => {
            let mut groups: BTreeMap<String, TempNode> = BTreeMap::new();
            for change in changes.iter().filter(|c| !is_untracked(c)) {
                let (root, relative): (String, Vec<&str>) =
                    match module_of(&change.path, module_roots) {
                        Some(root) => {
                            let rel = change
                                .path
                                .as_str()
                                .strip_prefix(root.as_str())
                                .unwrap_or("")
                                .trim_start_matches('/');
                            (
                                root.as_str().to_string(),
                                rel.split('/').filter(|s| !s.is_empty()).collect(),
                            )
                        }
                        None => ("(root)".to_string(), change.path.components().collect()),
                    };
                groups
                    .entry(root)
                    .or_insert_with(TempNode::root)
                    .insert(&relative, change.clone());
            }
            for (root_name, temp) in groups {
                // Preserve the module root's own path for display; the `(root)`
                // bucket keeps its synthesized label.
                let mut node = finish(temp, "");
                if !root_name.starts_with('(') || node.name.is_empty() {
                    node.name = root_name.clone();
                }
                node.path = if root_name.starts_with('(') {
                    String::new()
                } else {
                    root_name
                };
                roots.push(node);
            }
            sort_dir_children(&mut roots);
        }
    }

    let untracked: Vec<&Change> = changes.iter().filter(|c| is_untracked(c)).collect();
    if !untracked.is_empty() {
        let mut children: Vec<ChangeNode> = untracked
            .into_iter()
            .cloned()
            .map(ChangeNode::leaf)
            .collect();
        children.sort_by(|a, b| a.path.cmp(&b.path));
        let file_count = children.len();
        roots.push(ChangeNode {
            name: UNVERSIONED_LABEL.to_string(),
            path: String::new(),
            is_dir: true,
            change: None,
            children,
            file_count,
        });
    }

    roots
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::change::Stage;

    fn change(path: &str, kind: ChangeKind) -> Change {
        Change::new(RepoPath::new(path).unwrap(), kind, Stage::Unstaged)
    }

    #[test]
    fn directory_tree_nests_and_counts() {
        let changes = vec![
            change(
                "xpack-interface/src/main/java/Foo.java",
                ChangeKind::Modified,
            ),
            change(
                "xpack-interface/src/main/java/Bar.java",
                ChangeKind::Modified,
            ),
            change("xpack-interface/config/app.yml", ChangeKind::Modified),
            change("pom.xml", ChangeKind::Modified),
        ];
        let tree = build_change_tree(&changes, GroupMode::Directory, &[]);
        assert_eq!(tree.len(), 2);
        let dir = tree.iter().find(|n| n.is_dir).unwrap();
        assert_eq!(dir.name, "xpack-interface");
        assert_eq!(dir.file_count, 3);
        assert!(dir
            .children
            .iter()
            .any(|child| child.name == "src/main/java"));
        assert!(dir.children.iter().any(|child| child.name == "config"));
        let leaf = tree.iter().find(|n| !n.is_dir).unwrap();
        assert_eq!(leaf.name, "pom.xml");
    }

    #[test]
    fn single_child_chains_are_compressed() {
        let changes = vec![change("a/b/c/d.txt", ChangeKind::Modified)];
        let tree = build_change_tree(&changes, GroupMode::Directory, &[]);
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].name, "a/b/c");
        assert_eq!(tree[0].children[0].name, "d.txt");
        assert_eq!(tree[0].file_count, 1);
    }

    #[test]
    fn untracked_goes_under_unversioned_root() {
        let changes = vec![
            change("a.txt", ChangeKind::Untracked),
            change("dir/b.txt", ChangeKind::Untracked),
            change("c.txt", ChangeKind::Modified),
        ];
        let tree = build_change_tree(&changes, GroupMode::Directory, &[]);
        let unversioned = tree.iter().find(|n| n.name == UNVERSIONED_LABEL).unwrap();
        assert_eq!(unversioned.file_count, 2);
        assert_eq!(unversioned.children.len(), 2);
        assert!(unversioned.children.iter().all(|child| !child.is_dir));
    }

    #[test]
    fn module_grouping_uses_longest_prefix_and_root_fallback() {
        let changes = vec![
            change("system-setting/backend/pom.xml", ChangeKind::Modified),
            change("system-setting/backend/src/Main.java", ChangeKind::Modified),
            change("workstation/backend/pom.xml", ChangeKind::Modified),
            change("README.md", ChangeKind::Modified),
        ];
        let roots = vec![
            RepoPath::new("system-setting").unwrap(),
            RepoPath::new("workstation").unwrap(),
        ];
        let tree = build_change_tree(&changes, GroupMode::Module, &roots);
        assert_eq!(tree.len(), 3);
        let sys = tree.iter().find(|n| n.name == "system-setting").unwrap();
        assert_eq!(sys.file_count, 2);
        assert!(tree.iter().any(|n| n.name == "(root)"));
    }

    #[test]
    fn keys_cover_every_file() {
        let changes = vec![
            change("a/x.txt", ChangeKind::Modified),
            change("b/y.txt", ChangeKind::Added),
            change("z.txt", ChangeKind::Untracked),
        ];
        let tree = build_change_tree(&changes, GroupMode::Directory, &[]);
        assert_eq!(collect_keys(&tree).len(), 3);
    }
}
