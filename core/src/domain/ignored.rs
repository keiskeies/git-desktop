//! Ignored-path read model (DESIGN.md 2.11.1 "Ignored Files", view options 2.13).
//!
//! Ignored paths are deliberately *not* part of the change model: `ChangeKind`
//! has no `ignored` member because such a path can never be staged, committed,
//! rolled back or deleted by the client -- git refuses to track it. Letting an
//! ignored row into `Vec<Change>` would therefore make every "apply to all
//! selected" action silently operate on files the engine rejects. This module is
//! a separate, display-only projection whose only job is to answer the question
//! "why is this file invisible to commits?".
//!
//! The rule provenance (`IgnoreRule`) is what makes the answer useful: a bare
//! list of greyed-out paths tells the user nothing about which file to edit.

use crate::domain::ids::RepoPath;

/// Hard ceiling on the ignored-path listing (DESIGN.md 2.11.1 "Ignored Files").
///
/// Basis: the listing exists to explain a handful of unexpected omissions, not to
/// browse a build output. One row is `--ag-change-row-h` (28 px, the commit tree
/// row height) and the commit panel is about 600 px tall, so roughly 21 rows are
/// visible without scrolling; 500 is about 24 screens of scrolling, already past
/// the point where a person skims a list, yet generous for a repository whose
/// `target/` and `node_modules/` are enumerated entry by entry. Above the cap the
/// session truncates and reports `truncated` instead of hanging the IPC round
/// trip: `git status --ignored --untracked-files=all` in a Node workspace with
/// nested `node_modules` produces 10^5 entries, each of which would otherwise be
/// serialized, shipped over IPC and diffed by React. The same bound caps the
/// `check-ignore` provenance query, so every row that survives truncation carries
/// a rule -- a second, smaller limit would leave the tail of the list greyed out
/// with no reason, which is the exact failure this feature removes.
pub const MAX_IGNORED_FILES: usize = 500;

/// Origin of the ignore rule that hid a path.
///
/// `file` is repo-relative when the rule lives inside the repository
/// (`.gitignore`, `.git/info/exclude`) and absolute when it comes from the
/// user-level `core.excludesFile`; both are shown verbatim because the follow-up
/// action ("open that file") leaves the working copy either way.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct IgnoreRule {
    pub file: Option<String>,
    pub line: Option<u32>,
    pub pattern: Option<String>,
}

impl IgnoreRule {
    pub fn new(file: impl Into<String>, line: u32, pattern: impl Into<String>) -> Self {
        Self {
            file: Some(file.into()),
            line: Some(line),
            pattern: Some(pattern.into()),
        }
    }

    /// True when the engine could not attribute the path to any rule. Callers
    /// must degrade to a plain greyed-out row rather than invent an origin.
    pub fn is_unknown(&self) -> bool {
        self.file.is_none() && self.pattern.is_none()
    }
}

/// One ignored path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IgnoredFile {
    pub path: RepoPath,
    /// `git status --ignored` collapses a fully ignored directory into the
    /// single entry `build/` (`--untracked-files=normal`). That is deliberate:
    /// expanding `node_modules` into tens of thousands of rows would flood the
    /// tree, and the directory row is the actionable unit -- the rule matches
    /// the directory, not one file inside it.
    pub directory: bool,
    pub rule: IgnoreRule,
}

impl IgnoredFile {
    pub fn new(path: RepoPath, directory: bool) -> Self {
        Self {
            path,
            directory,
            rule: IgnoreRule::default(),
        }
    }

    pub fn with_rule(mut self, rule: IgnoreRule) -> Self {
        self.rule = rule;
        self
    }
}

/// Bounded ignored-path listing: the unit an adapter returns (DESIGN.md 2.11.1).
///
/// Carrying `truncated` in the domain type instead of letting each caller compare
/// lengths means the cap has exactly one owner. An adapter that truncates and one
/// that does not are then distinguishable on the wire; a `Vec` alone would let a
/// future adapter silently return a short list that reads as "that is everything".
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct IgnoredListing {
    pub entries: Vec<IgnoredFile>,
    /// `true` when rows were dropped to honour `MAX_IGNORED_FILES`.
    pub truncated: bool,
}

impl IgnoredListing {
    /// Sorts, then cuts to `MAX_IGNORED_FILES`.
    ///
    /// Sorting *before* the cut is the point: which rows survive a cap has to be a
    /// function of the paths themselves, not of the order git happened to walk the
    /// tree, so the listing is a stable prefix across refreshes and identical
    /// whichever lane answered. Truncating first would make the visible set change
    /// whenever an unrelated file is created.
    pub fn cap(entries: Vec<IgnoredFile>) -> Self {
        let truncated = entries.len() > MAX_IGNORED_FILES;
        let mut entries = entries;
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        entries.truncate(MAX_IGNORED_FILES);
        Self { entries, truncated }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> RepoPath {
        RepoPath::new(text).expect("valid path")
    }

    #[test]
    fn new_row_has_an_unknown_rule() {
        let file = IgnoredFile::new(path("build/output.jar"), true);
        assert!(file.directory);
        assert!(file.rule.is_unknown());
    }

    #[test]
    fn rule_provenance_replaces_the_unknown_rule() {
        let file = IgnoredFile::new(path("app.log"), false).with_rule(IgnoreRule::new(
            ".gitignore",
            2,
            "*.log",
        ));
        assert!(!file.rule.is_unknown());
        assert_eq!(file.rule.file.as_deref(), Some(".gitignore"));
        assert_eq!(file.rule.line, Some(2));
        assert_eq!(file.rule.pattern.as_deref(), Some("*.log"));
    }

    #[test]
    fn line_number_alone_is_not_a_known_rule() {
        // `check-ignore` always reports source + pattern together; a partial
        // record must still read as "unknown" so the UI shows no half-truth.
        let rule = IgnoreRule {
            file: None,
            line: Some(4),
            pattern: None,
        };
        assert!(rule.is_unknown());
    }
    #[test]
    fn cap_sorts_before_it_cuts_so_the_prefix_is_stable() {
        let rows: Vec<IgnoredFile> = (0..=MAX_IGNORED_FILES)
            .rev()
            .map(|index| IgnoredFile::new(path(&format!("node_modules/pkg{index:04}.js")), false))
            .collect();
        let listing = IgnoredListing::cap(rows);
        assert_eq!(listing.entries.len(), MAX_IGNORED_FILES);
        assert!(listing.truncated);
        assert_eq!(listing.entries[0].path.as_str(), "node_modules/pkg0000.js");
        let last = MAX_IGNORED_FILES - 1;
        assert_eq!(
            listing.entries[listing.entries.len() - 1].path.as_str(),
            &format!("node_modules/pkg{last:04}.js")
        );
    }

    #[test]
    fn listing_under_the_cap_is_not_reported_as_truncated() {
        let listing = IgnoredListing::cap(vec![
            IgnoredFile::new(path("b.log"), false),
            IgnoredFile::new(path("a.log"), false),
        ]);
        assert!(!listing.truncated);
        assert_eq!(
            listing.entries[0].path.as_str(),
            "a.log",
            "sorted either way"
        );
    }
}
