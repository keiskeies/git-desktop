use super::ids::RepoPath;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IgnoreTarget {
    /// `.gitignore` at the repository root.
    Gitignore,
    /// `.git/info/exclude` (local, never committed).
    Exclude,
}

/// Which ignore file the body read/write lane (DESIGN.md gap ④) addresses.
///
/// This is an *address*, not a classification: it names one real file on disk.
/// The global ignore file (`core.excludesFile`, outside the repository) is
/// deliberately not addressable here — editing it would write into the user's
/// profile, which is a different blast radius than anything a repository
/// operation should have, and the UI says so instead of offering a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IgnoreAddress {
    /// `.gitignore` inside `directory`; `None` is the repository root. The
    /// directory is part of the file's identity because git resolves a
    /// directory file's patterns relative to that directory, so editing
    /// `sub/.gitignore` and creating the root `.gitignore` are different
    /// operations with different effects.
    Gitignore { directory: Option<RepoPath> },
    /// `.git/info/exclude` in the COMMON git dir. Measured against git
    /// 2.56.0.windows.2 on a linked worktree: `rev-parse --git-path
    /// info/exclude` answers the main repository's file even from the linked
    /// worktree, so exclude has no directory dimension to carry.
    Exclude,
}

impl IgnoreAddress {
    /// Repository-facing path shown in the editor title and error context.
    /// For exclude this is the conventional `.git/...` spelling even though
    /// the real file lives under the common dir — the common dir is only ever
    /// a second spelling of "this repository's git directory", and the raw
    /// absolute path would leak profile locations into UI copy.
    pub fn display_path(&self) -> String {
        match self {
            Self::Gitignore { directory: None } => ".gitignore".to_string(),
            Self::Gitignore {
                directory: Some(dir),
            } => format!("{}/.gitignore", dir.as_str()),
            Self::Exclude => ".git/info/exclude".to_string(),
        }
    }

    /// Append-lane target this address belongs to, for sharing the file-name
    /// and label-key tables.
    pub fn append_target(&self) -> IgnoreTarget {
        match self {
            Self::Gitignore { .. } => IgnoreTarget::Gitignore,
            Self::Exclude => IgnoreTarget::Exclude,
        }
    }
}

impl IgnoreTarget {
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Gitignore => ".gitignore",
            Self::Exclude => "exclude",
        }
    }

    pub fn repo_relative_path(self) -> &'static str {
        match self {
            Self::Gitignore => ".gitignore",
            Self::Exclude => ".git/info/exclude",
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Self::Gitignore => "ignore.gitignore",
            Self::Exclude => "ignore.exclude",
        }
    }
}

/// Rejects addresses that cannot name exactly one in-repo ignore file. Reuses
/// `RepoPathError` for every malformed-directory case because the failing
/// component is exactly a repo path; `NotAddressForm` covers strings that parse
/// as paths but are not canonical ignore-file addresses — absolute spellings
/// included, which is how the global excludes file reports as unaddressable
/// rather than silently being edited.
#[derive(Debug, PartialEq, Eq)]
pub enum IgnoreAddressError {
    Empty,
    NotAddressForm,
    InvalidPath(super::ids::RepoPathError),
}

/// Parse the wire form of an ignore-file address.
///
/// Grammar (case-sensitive, like the file names git itself matches):
/// `.git/info/exclude` → exclude; `.gitignore` → root gitignore;
/// `<dir>/.gitignore` → directory gitignore. Backslash separators normalize to
/// `/` first because the UI derives some addresses from platform paths, and
/// repeated separators collapse so the parsed address is *the* canonical
/// spelling the editor echoes back on save. Whitespace around the address is
/// trimmed; what remains must be empty (answered `Empty`) or one of the forms.
/// Absolute spellings are rejected outright — after separator normalization
/// they would masquerade as repo-relative directories, and an address that
/// "happened to resolve" outside the worktree is exactly the silent surprise
/// the global-excludes exclusion exists to prevent. A bare `.gitignore` in a
/// *directory* cannot be smuggled in through `<dir>` either (`..` fails
/// `RepoPath::new`, `.` is rejected below), which is what keeps
/// `sub/../.gitignore` from resolving to the root file.
pub fn parse_ignore_address(raw: &str) -> Result<IgnoreAddress, IgnoreAddressError> {
    // One pass over the input: backslash separators become `/` and repeated
    // separators collapse — `a\\b` and `a//b` name the same directory on every
    // OS this client runs on, and a non-canonical `RepoPath` surviving into
    // the parsed address would make the file's identity depend on how many
    // slashes the caller happened to type.
    let mut normalized = String::with_capacity(raw.len());
    let mut previous_was_separator = false;
    for ch in raw.chars() {
        let separator = matches!(ch, '/' | '\\');
        if separator {
            if !previous_was_separator {
                normalized.push('/');
            }
        } else {
            normalized.push(ch);
        }
        previous_was_separator = separator;
    }
    // Surrounding whitespace is the same non-spelling as an empty address, so
    // it is trimmed before the empty check: `"   "` answers `Empty`, not a
    // cryptic shape error for input that never named anything.
    let spelled = normalized.trim();
    let trimmed = spelled.trim_matches('/');
    if trimmed.is_empty() {
        return Err(IgnoreAddressError::Empty);
    }
    // The absolute check runs on the pre-slash-trim spelling on purpose:
    // dropping a leading `/` first would turn `/home/user/.gitignore` into a
    // *valid* repo-relative directory, the exact hole this ordering closes
    // (a bare `/` named nothing and was answered `Empty` above). A
    // drive-letter root (`C:/...`) also contains a colon component, so the
    // same check covers POSIX-absolute and Windows-absolute spellings.
    if spelled.starts_with('/') || spelled.split('/').any(|c| c.contains(':')) {
        return Err(IgnoreAddressError::NotAddressForm);
    }
    if trimmed == ".git/info/exclude" {
        return Ok(IgnoreAddress::Exclude);
    }
    match trimmed.rsplit_once('/') {
        None => {
            if trimmed == ".gitignore" {
                Ok(IgnoreAddress::Gitignore { directory: None })
            } else {
                Err(IgnoreAddressError::NotAddressForm)
            }
        }
        Some((dir, ".gitignore")) => {
            // `RepoPath::new` rejects `..` but tolerates `.`; an address like
            // `./.gitignore` would denote the root file through a side door, so
            // the canonical spellings only are accepted here.
            if dir.split('/').any(|c| c == ".") {
                return Err(IgnoreAddressError::NotAddressForm);
            }
            Ok(IgnoreAddress::Gitignore {
                directory: Some(RepoPath::new(dir).map_err(IgnoreAddressError::InvalidPath)?),
            })
        }
        Some(_) => Err(IgnoreAddressError::NotAddressForm),
    }
}

/// The bytes of one ignore file as read from disk. `exists == false` with
/// empty bytes is a legitimate state (the address is editable but the file has
/// not been created yet); saving an editor buffer into that state creates only
/// the addressed file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IgnoreFileContent {
    pub exists: bool,
    /// Raw file bytes — never re-serialised, so comments, negations, ordering
    /// and the trailing-newline state survive a read/save round trip.
    pub bytes: Vec<u8>,
}

impl IgnoreFileContent {
    pub fn missing() -> Self {
        Self {
            exists: false,
            bytes: Vec::new(),
        }
    }

    pub fn present(bytes: Vec<u8>) -> Self {
        Self {
            exists: true,
            bytes,
        }
    }
}

/// Whether a save may proceed. `expected_token` is the blob token handed to the
/// editor when the body was read (`None` ⇔ the file did not exist then); the
/// caller re-mints a token from the current on-disk bytes (`None` ⇔ absent now)
/// and asks this before writing.
///
/// Pure comparison on purpose: the token minting is adapter work, the decision
/// is domain work, and keeping them apart is what lets the refuse-on-drift rule
/// be tested without a repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IgnoreSaveDecision {
    /// Disk still matches what the editor holds; write.
    Write,
    /// Disk moved (content changed or existence flipped); refuse and let the
    /// user re-read instead of silently clobbering.
    Stale,
}

pub fn save_gate(expected_token: Option<&str>, current_token: Option<&str>) -> IgnoreSaveDecision {
    if expected_token == current_token {
        IgnoreSaveDecision::Write
    } else {
        IgnoreSaveDecision::Stale
    }
}

/// One ignore pattern. Escaping follows `gitignore(5)` so that a path such as
/// `a[1].txt` or `file ` keeps its literal meaning instead of becoming a glob.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RulePattern(String);

impl RulePattern {
    pub fn escape(raw: &str) -> Self {
        let normalized = raw.replace('\\', "/");
        let trimmed = normalized.trim_matches('/');
        let mut out = String::with_capacity(trimmed.len() + 4);
        let chars: Vec<char> = trimmed.chars().collect();
        for (index, ch) in chars.iter().enumerate() {
            let is_last = index + 1 == chars.len();
            match ch {
                '*' | '?' | '[' | ']' => {
                    out.push('\\');
                    out.push(*ch);
                }
                '#' | '!' if index == 0 => {
                    out.push('\\');
                    out.push(*ch);
                }
                '\\' => out.push_str("\\\\"),
                ' ' if is_last => out.push_str("\\ "),
                other => out.push(*other),
            }
        }
        Self(out)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn from_raw(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Stable key used by adapters to avoid duplicating an already written line.
    pub fn dedup_key(&self) -> &str {
        &self.0
    }
}

pub fn patterns_for_paths(paths: &[RepoPath]) -> Vec<RulePattern> {
    let mut patterns: Vec<RulePattern> = paths
        .iter()
        .map(|path| RulePattern::escape(path.as_str()))
        .collect();
    patterns.sort_by(|a, b| a.0.cmp(&b.0));
    patterns.dedup_by(|a, b| a.0 == b.0);
    patterns
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_glob_metacharacters() {
        assert_eq!(RulePattern::escape("a[1]*.txt").as_str(), "a\\[1\\]\\*.txt");
        assert_eq!(RulePattern::escape("what?.md").as_str(), "what\\?.md");
    }

    #[test]
    fn escapes_leading_comment_and_negation() {
        assert_eq!(RulePattern::escape("#notes.txt").as_str(), "\\#notes.txt");
        assert_eq!(
            RulePattern::escape("!important.txt").as_str(),
            "\\!important.txt"
        );
    }

    #[test]
    fn escapes_trailing_space() {
        assert_eq!(RulePattern::escape("name ").as_str(), "name\\ ");
        assert_eq!(
            RulePattern::escape("my dir/file.txt").as_str(),
            "my dir/file.txt"
        );
    }

    #[test]
    fn normalizes_separators_and_sorts_dedups() {
        let paths = vec![
            RepoPath::new("b\\x.txt").unwrap(),
            RepoPath::new("a.txt").unwrap(),
            RepoPath::new("a.txt").unwrap(),
        ];
        let patterns = patterns_for_paths(&paths);
        assert_eq!(patterns.len(), 2);
        assert_eq!(patterns[0].as_str(), "a.txt");
        assert_eq!(patterns[1].as_str(), "b/x.txt");
    }

    #[test]
    fn target_paths() {
        assert_eq!(IgnoreTarget::Gitignore.repo_relative_path(), ".gitignore");
        assert_eq!(
            IgnoreTarget::Exclude.repo_relative_path(),
            ".git/info/exclude"
        );
    }

    #[test]
    fn parses_canonical_addresses() {
        assert_eq!(
            parse_ignore_address(".gitignore").unwrap(),
            IgnoreAddress::Gitignore { directory: None }
        );
        assert_eq!(
            parse_ignore_address("src/generated/.gitignore").unwrap(),
            IgnoreAddress::Gitignore {
                directory: Some(RepoPath::new("src/generated").unwrap())
            }
        );
        assert_eq!(
            parse_ignore_address(".git/info/exclude").unwrap(),
            IgnoreAddress::Exclude
        );
        // UI-derived addresses may carry platform separators.
        assert_eq!(
            parse_ignore_address("assets\\\\build\\\\.gitignore").unwrap(),
            IgnoreAddress::Gitignore {
                directory: Some(RepoPath::new("assets/build").unwrap())
            }
        );
    }

    #[test]
    fn rejects_non_canonical_addresses() {
        assert_eq!(parse_ignore_address(""), Err(IgnoreAddressError::Empty));
        assert_eq!(parse_ignore_address("   "), Err(IgnoreAddressError::Empty));
        assert_eq!(parse_ignore_address("/"), Err(IgnoreAddressError::Empty));
        // Not an ignore file name.
        assert_eq!(
            parse_ignore_address("README.md"),
            Err(IgnoreAddressError::NotAddressForm)
        );
        assert_eq!(
            parse_ignore_address("src/.gitkeep"),
            Err(IgnoreAddressError::NotAddressForm)
        );
        assert_eq!(
            parse_ignore_address(".git/exclude"),
            Err(IgnoreAddressError::NotAddressForm)
        );
        // Absolute spellings never resolve, they are rejected — the global
        // excludes file lives behind exactly this kind of spelling.
        assert_eq!(
            parse_ignore_address("/home/user/.gitignore"),
            Err(IgnoreAddressError::NotAddressForm)
        );
        assert_eq!(
            parse_ignore_address("C:/Users/user/.gitignore"),
            Err(IgnoreAddressError::NotAddressForm)
        );
        // Directory traversal cannot point at the root file.
        assert_eq!(
            parse_ignore_address("./.gitignore"),
            Err(IgnoreAddressError::NotAddressForm)
        );
        assert_eq!(
            parse_ignore_address("sub/../.gitignore"),
            Err(IgnoreAddressError::InvalidPath(
                super::super::ids::RepoPathError::EscapesRoot("sub/..".to_string())
            ))
        );
    }

    #[test]
    fn address_display_paths_are_the_repo_facing_spellings() {
        assert_eq!(
            IgnoreAddress::Gitignore { directory: None }.display_path(),
            ".gitignore"
        );
        assert_eq!(
            IgnoreAddress::Gitignore {
                directory: Some(RepoPath::new("a/b").unwrap())
            }
            .display_path(),
            "a/b/.gitignore"
        );
        assert_eq!(IgnoreAddress::Exclude.display_path(), ".git/info/exclude");
        assert_eq!(
            IgnoreAddress::Gitignore { directory: None }.append_target(),
            IgnoreTarget::Gitignore
        );
        assert_eq!(
            IgnoreAddress::Exclude.append_target(),
            IgnoreTarget::Exclude
        );
    }

    #[test]
    fn save_gate_refuses_when_disk_moved() {
        // Same token (or both absent) → write.
        assert_eq!(
            save_gate(Some("abc"), Some("abc")),
            IgnoreSaveDecision::Write
        );
        assert_eq!(save_gate(None, None), IgnoreSaveDecision::Write);
        // Content changed, or file appeared/vanished since the read → stale.
        assert_eq!(
            save_gate(Some("abc"), Some("def")),
            IgnoreSaveDecision::Stale
        );
        assert_eq!(save_gate(None, Some("def")), IgnoreSaveDecision::Stale);
        assert_eq!(save_gate(Some("abc"), None), IgnoreSaveDecision::Stale);
    }
}
