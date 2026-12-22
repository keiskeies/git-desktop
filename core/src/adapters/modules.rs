//! Filesystem-based Maven/Gradle module root detection for the Module grouping
//! (DESIGN.md 2.2 "Group By ▸ Module", M1 Step 6).
//!
//! The detector is deliberately engine-agnostic and best-effort: `open` degrades
//! a failure to "no module roots" (the tree then falls back to directory
//! nesting), so unreadable subdirectories are skipped instead of failing the
//! whole scan.

use crate::domain::ids::RepoPath;
use crate::ports::{GitError, ModuleRootDetector};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Directories that never contain source modules. `build`/`out` are Gradle and
/// IDE output folders (and IntelliJ/Android Studio module copies land there),
/// `target` is Maven/Cargo output and `node_modules` is vendored JS.
const SKIPPED_DIRS: &[&str] = &["target", "node_modules", "build", "out"];

/// Files whose presence marks a directory as a module root: a Maven POM, a
/// Gradle build script, or a Gradle settings script (the aggregate project).
const MODULE_MARKERS: &[&str] = &[
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
];

/// Depth guard for pathological trees (deeply nested generated folders) and
/// junction loops on Windows that `file_type` does not always report as
/// symlinks. Real Maven/Gradle reactors nest a handful of levels; 32 leaves a
/// >5x margin over the deepest layout seen in practice.
pub const MAX_DEPTH: usize = 32;

/// Detects module roots by walking the worktree iteratively.
#[derive(Clone, Copy, Debug, Default)]
pub struct FsModuleDetector;

impl FsModuleDetector {
    pub const fn new() -> Self {
        Self
    }
}

impl ModuleRootDetector for FsModuleDetector {
    fn detect(&self, root: &Path) -> Result<Vec<RepoPath>, GitError> {
        let mut roots: BTreeSet<RepoPath> = BTreeSet::new();
        let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];

        while let Some((dir, depth)) = stack.pop() {
            let entries = match std::fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(error) => {
                    if dir == root {
                        return Err(GitError::io(format!("{}: {error}", dir.display())));
                    }
                    // Permission denied / vanished directory: skip this subtree.
                    continue;
                }
            };

            let mut is_module = false;
            for entry in entries.flatten() {
                let file_type = match entry.file_type() {
                    Ok(file_type) => file_type,
                    Err(_) => continue,
                };
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if file_type.is_symlink() {
                    // Never follow links: a link into the parent tree would loop
                    // and a link outside the repo would leak foreign modules.
                    continue;
                }
                if file_type.is_dir() {
                    if name.starts_with('.') {
                        continue;
                    }
                    if SKIPPED_DIRS
                        .iter()
                        .any(|skipped| name.eq_ignore_ascii_case(skipped))
                    {
                        continue;
                    }
                    if depth < MAX_DEPTH {
                        stack.push((entry.path(), depth + 1));
                    }
                } else if file_type.is_file() && MODULE_MARKERS.contains(&name.as_ref()) {
                    is_module = true;
                }
            }

            // The repository root is the "unassigned" sentinel of the grouping
            // algorithm, never a module root itself.
            if is_module && depth > 0 {
                if let Some(path) = relative_repo_path(root, &dir) {
                    roots.insert(path);
                }
            }
        }

        Ok(roots.into_iter().collect())
    }
}

/// Converts `dir` (always below `root`) into a slash-separated `RepoPath`.
fn relative_repo_path(root: &Path, dir: &Path) -> Option<RepoPath> {
    let relative = dir.strip_prefix(root).ok()?;
    let mut joined = String::new();
    for component in relative.components() {
        if !joined.is_empty() {
            joined.push('/');
        }
        joined.push_str(&component.as_os_str().to_string_lossy());
    }
    if joined.is_empty() {
        return None;
    }
    // `RepoPath::new` also normalizes separators and rejects escapes; a module
    // directory whose name yields an invalid path is skipped, not fatal.
    RepoPath::new(joined).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    struct Tree {
        dir: TempDir,
    }

    impl Tree {
        fn new() -> Self {
            Self {
                dir: tempfile::tempdir().expect("tempdir"),
            }
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }

        fn touch(&self, rel: &str) {
            let path = self.path().join(rel);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("create parent");
            }
            std::fs::write(path, "").expect("write marker");
        }

        fn detect(&self) -> Vec<String> {
            let roots = FsModuleDetector::new()
                .detect(self.path())
                .expect("detect module roots");
            roots
                .into_iter()
                .map(|root| root.as_str().to_string())
                .collect()
        }
    }

    #[test]
    fn finds_maven_multi_module_roots_and_skips_repo_root() {
        let tree = Tree::new();
        tree.touch("pom.xml");
        tree.touch("service-a/pom.xml");
        tree.touch("service-b/pom.xml");
        tree.touch("service-b/domain/pom.xml");
        tree.touch("service-a/src/main/java/App.java");
        assert_eq!(
            tree.detect(),
            vec!["service-a", "service-b", "service-b/domain"]
        );
    }

    #[test]
    fn finds_gradle_modules_through_settings_and_build_scripts() {
        let tree = Tree::new();
        tree.touch("settings.gradle");
        tree.touch("build.gradle.kts");
        tree.touch("app/build.gradle");
        tree.touch("lib/build.gradle.kts");
        tree.touch("lib/settings.gradle.kts");
        assert_eq!(tree.detect(), vec!["app", "lib"]);
    }

    #[test]
    fn nested_modules_are_all_reported_for_longest_prefix_matching() {
        let tree = Tree::new();
        tree.touch("parent/pom.xml");
        tree.touch("parent/child/pom.xml");
        tree.touch("parent/child/deep/pom.xml");
        let roots = tree.detect();
        assert_eq!(roots, vec!["parent", "parent/child", "parent/child/deep"]);

        // The caller assigns files to the longest matching root (2.2).
        let roots: Vec<RepoPath> = tree
            .detect()
            .into_iter()
            .map(|root| RepoPath::new(root).expect("repo path"))
            .collect();
        let file = RepoPath::new("parent/child/deep/src/A.java").expect("path");
        let owner = roots
            .iter()
            .filter(|root| file.starts_with_path(root))
            .max_by_key(|root| root.as_str().len());
        assert_eq!(owner.map(RepoPath::as_str), Some("parent/child/deep"));
    }

    #[test]
    fn ignores_build_output_vendor_and_hidden_directories() {
        let tree = Tree::new();
        tree.touch("target/pom.xml");
        tree.touch("node_modules/pkg/build.gradle");
        tree.touch(".idea/pom.xml");
        tree.touch(".gradle/8.7/build.gradle");
        tree.touch("build/pom.xml");
        tree.touch("out/pom.xml");
        tree.touch("BUILD/pom.xml");
        tree.touch("real/pom.xml");
        assert_eq!(tree.detect(), vec!["real"]);
    }

    #[test]
    fn empty_repository_has_no_roots() {
        let tree = Tree::new();
        tree.touch("README.md");
        tree.touch("src/index.ts");
        assert!(tree.detect().is_empty());
    }

    #[test]
    fn repository_root_marker_alone_is_the_unassigned_sentinel() {
        let tree = Tree::new();
        tree.touch("pom.xml");
        tree.touch("src/main/java/App.java");
        assert!(tree.detect().is_empty());
    }
}
