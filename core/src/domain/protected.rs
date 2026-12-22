/// Local protected-branch list (2.11.3). Protected branches block force push,
/// delete remote branch, drop commit and undo commit; the UI disables those
/// commands and the router re-checks before executing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProtectedBranches {
    patterns: Vec<String>,
}

impl ProtectedBranches {
    pub fn new(patterns: impl IntoIterator<Item = String>) -> Self {
        let mut patterns: Vec<String> = patterns
            .into_iter()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .collect();
        patterns.sort();
        patterns.dedup();
        Self { patterns }
    }

    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    pub fn patterns(&self) -> &[String] {
        &self.patterns
    }

    /// Exact branch name, `*` (all branches), or a trailing `*` prefix wildcard
    /// such as `release/*`. Matching is case-sensitive because ref names are.
    pub fn is_protected(&self, branch: &str) -> bool {
        self.patterns
            .iter()
            .any(|pattern| match_pattern(pattern, branch))
    }

    /// The rule that matches `branch`, in list order, or `None` when the branch is
    /// free. [`Self::is_protected`] answers the yes/no the gate needs; a refusal has
    /// to name the rule, because a list carrying `release/*` is incomprehensible to
    /// the user who is told `release/2.0` is protected and sees no such entry.
    pub fn matching_pattern(&self, branch: &str) -> Option<&str> {
        self.patterns
            .iter()
            .find(|pattern| match_pattern(pattern, branch))
            .map(|pattern| pattern.as_str())
    }
}

fn match_pattern(pattern: &str, branch: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    match pattern.strip_suffix('*') {
        Some(prefix) => branch.starts_with(prefix),
        None => pattern == branch,
    }
}

/// Which settings layer answered a protection question (2.13.1 作用域).
///
/// The layer is part of the answer, not a debug detail: a repository override that
/// replaces the global list *subtracts* as well as adds, so `main` can be free in one
/// repository while protected everywhere else. A user who is refused and then opens
/// the global list has read the wrong document, and only the refusal can say so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtectionLayer {
    /// The `git.protectedBranches` default every repository inherits.
    Global,
    /// This repository's own `repositories.*.protectedBranches`, which replaces the
    /// inherited list rather than extending it.
    Repository,
}

impl ProtectionLayer {
    /// Word used in the developer-facing `ApiError.context` detail. Kept as
    /// `&'static str` because the detail line is read in the log and in the shell's
    /// "show details" panel, and the two layer words are the same ones the settings
    /// page uses for its scope markers (全局 / 本仓库覆盖) — adding a layer later means
    /// adding the word here, which the exhaustive `match` forces.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Repository => "repository",
        }
    }
}

/// A refusal plus everything needed to explain it. The domain reports facts and stays
/// free of the wire types; the application layer turns them into an `ApiError` whose
/// key drives the translated sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProtectedRefusal {
    pub branch: String,
    /// The entry that matched, so a wildcard list can be read as the rule that fired.
    pub pattern: String,
    pub layer: ProtectionLayer,
}

impl ProtectedRefusal {
    /// The diagnostic sentence: which layer answered, which rule fired, on which branch.
    ///
    /// Lives here rather than at the call sites because two surfaces need the identical
    /// string: the plain refusal of a write (`Router::protected_error`) and Update
    /// Project, whose refusal carries its *own* message key — the generic sentence
    /// implies nothing happened, while an update may already have parked the local work
    /// by the time the reset half is refused. Two owners of one format string drift, and
    /// the drift shows up as a tooltip that names a different rule than the dialog.
    ///
    /// This is `context`, not copy: it is never localized and never parsed, which is why
    /// it stays machine-shaped ([`crate::api::ApiError`]'s split between translated key
    /// and raw detail).
    pub fn render(&self) -> String {
        format!(
            "{} protected-branches: {} matches {}",
            self.layer.as_str(),
            self.pattern,
            self.branch
        )
    }
}

/// One repository's protection answer: the list that applies plus the layer it came
/// from (2.13.1 作用域). Held as a value rather than a lock guard so a long-running
/// write lane can carry the decision the user made at click time across a job without
/// stalling a settings save, and so the two lanes that check *inside* a session
/// closure (undo/drop commit, where the branch name only exists after `head()`) can
/// resolve the layer before borrowing the session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProtectedScope {
    branches: ProtectedBranches,
    layer: ProtectionLayer,
}

impl ProtectedScope {
    pub fn new(branches: ProtectedBranches, layer: ProtectionLayer) -> Self {
        Self { branches, layer }
    }

    pub fn branches(&self) -> &ProtectedBranches {
        &self.branches
    }

    pub fn layer(&self) -> ProtectionLayer {
        self.layer
    }

    pub fn is_protected(&self, branch: &str) -> bool {
        self.branches.is_protected(branch)
    }

    /// Refusal carrying the matched rule and the answering layer, or `Ok` when the
    /// branch is free. The two come from one lookup on purpose: a caller that asks
    /// them separately can catch a settings save between the calls and name a pattern
    /// that is no longer in the list it just read.
    pub fn refusal(&self, branch: &str) -> Option<ProtectedRefusal> {
        let pattern = self.branches.matching_pattern(branch)?;
        Some(ProtectedRefusal {
            branch: branch.to_string(),
            pattern: pattern.to_string(),
            layer: self.layer,
        })
    }

    /// The yes/no for the UI: whether the command should be offered at all (2.11.3).
    /// Lanes that refuse need [`Self::refusal`] so the message can name the rule.
    pub fn ensure_writable(&self, branch: &str) -> Result<(), ProtectedRefusal> {
        match self.refusal(branch) {
            Some(refusal) => Err(refusal),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_and_wildcard_matching() {
        let protected = ProtectedBranches::new([
            "main".to_string(),
            "release/*".to_string(),
            "  ".to_string(),
        ]);
        assert!(protected.is_protected("main"));
        assert!(protected.is_protected("release/1.2"));
        assert!(!protected.is_protected("feature/login"));
        assert!(!protected.is_protected("mainline"));
    }

    #[test]
    fn star_protects_everything() {
        let protected = ProtectedBranches::new(["*".to_string()]);
        assert!(protected.is_protected("anything"));
    }

    #[test]
    fn matching_is_case_sensitive() {
        let protected = ProtectedBranches::new(["Main".to_string()]);
        assert!(protected.is_protected("Main"));
        assert!(!protected.is_protected("main"));
    }

    #[test]
    fn duplicates_and_blank_patterns_are_removed() {
        let protected = ProtectedBranches::new(["main".into(), "main".into(), String::new()]);
        assert_eq!(protected.patterns(), ["main"]);
    }

    #[test]
    fn matching_pattern_names_the_rule_that_fired() {
        let protected = ProtectedBranches::new(["release/*".into(), "main".into()]);
        assert_eq!(protected.matching_pattern("release/2.0"), Some("release/*"));
        assert_eq!(protected.matching_pattern("main"), Some("main"));
        assert_eq!(protected.matching_pattern("dev"), None);
    }

    #[test]
    fn scope_refusal_carries_the_layer_and_pattern() {
        let scope = ProtectedScope::new(
            ProtectedBranches::new(["release/*".into()]),
            ProtectionLayer::Repository,
        );
        let refusal = scope.refusal("release/2.0").unwrap();
        assert_eq!(refusal.branch, "release/2.0");
        assert_eq!(refusal.pattern, "release/*");
        assert_eq!(refusal.layer, ProtectionLayer::Repository);
        assert!(scope.refusal("main").is_none());
        // The UI's yes/no question and the refusal agree, or the menu would offer a
        // command the engine then refuses.
        assert!(!scope.is_protected("main"));
        assert!(scope.ensure_writable("main").is_ok());
    }

    #[test]
    fn layer_words_are_the_two_the_settings_page_marks() {
        assert_eq!(ProtectionLayer::Global.as_str(), "global");
        assert_eq!(ProtectionLayer::Repository.as_str(), "repository");
    }

    /// An empty scope is a decision, not an absent answer: it protects nothing while a
    /// global list would protect `main`. The router's fall-through relies on this
    /// distinction, so the domain has to keep an empty list empty.
    #[test]
    fn empty_scope_protects_nothing() {
        let scope = ProtectedScope::new(ProtectedBranches::new([]), ProtectionLayer::Repository);
        assert!(scope.refusal("main").is_none());
        assert!(!scope.is_protected("main"));
    }
}
