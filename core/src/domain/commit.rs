use super::ids::RepoPath;
use super::scope::CommitScope;
use serde::{Deserialize, Serialize};

/// Reusable commit signature; the write lane maps it to git2 signatures.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Signature {
    pub name: String,
    pub email: String,
    pub time_seconds: i64,
    pub offset_minutes: i32,
}

impl Signature {
    pub fn new(
        name: impl Into<String>,
        email: impl Into<String>,
        time_seconds: i64,
        offset_minutes: i32,
    ) -> Self {
        Self {
            name: name.into(),
            email: email.into(),
            time_seconds,
            offset_minutes,
        }
    }
}

/// Mirrors the three options behind `Amend last commit ⌄` (5.3). Defaults match
/// `git commit --amend`: keep message and author, refresh committer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AmendOptions {
    pub keep_message: bool,
    pub keep_author: bool,
    pub keep_committer: bool,
}

impl Default for AmendOptions {
    fn default() -> Self {
        Self {
            keep_message: true,
            keep_author: true,
            keep_committer: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitRequest {
    pub message: String,
    pub amend: bool,
    pub amend_options: AmendOptions,
    pub paths: Vec<RepoPath>,
    /// Paths a selected rename vacates, already filtered against [`Self::paths`].
    ///
    /// Kept separate from `paths` because the two sets mean different things to the
    /// write lane: `paths` are staged from the working tree and then follow the index,
    /// while a removal only has to disappear from the new tree — staging it would
    /// `git add` a file the user deleted by renaming, and a working-tree read of it
    /// (the line-ending gate) would report a missing file.
    ///
    /// Empty for every lane that has not adopted rename-aware commits, which is the
    /// safe degradation: the commit keeps git's own single-path behaviour rather than
    /// removing something nobody asked for.
    pub removals: Vec<RepoPath>,
    /// Paths whose selected row was the *staged* row only (D1).
    ///
    /// The write lane must take the index entry as-is for these paths instead of
    /// staging the working tree again. A path can show two rows at once after a
    /// staged edit followed by an unstaged one (`MM a.txt`); committing the staged
    /// row must carry only the staged half, and the unstaged half must survive in
    /// the work tree. `paths` still lists the path so the tree is built from it;
    /// this set only says where the content comes from.
    ///
    /// Empty for every caller that has not adopted stage-aware selection, which
    /// keeps the legacy behaviour: the path is staged from the working tree first.
    pub staged_only: Vec<RepoPath>,
    pub sign_off: bool,
    /// Per-commit author override (2.11.2 "提交他人改动"); committer stays the
    /// configured identity so history records who actually committed.
    pub author_override: Option<Signature>,
    pub run_hooks: bool,
    /// Sign this commit with the configured key (2.13.1 「Git: 签名」). Already
    /// resolved to a definite yes/no by the application layer: the write lane must
    /// not re-read settings, or a settings change mid-commit would change the
    /// meaning of a request that was already shown to the user.
    pub sign: bool,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CommitRequestError {
    #[error("commit.nothing_selected")]
    NothingSelected,
    #[error("commit.empty_message")]
    EmptyMessage,
    #[error("commit.conflicts_blocked")]
    ConflictsBlocked,
    #[error("commit.amend_no_message")]
    AmendNoMessage,
    #[error("commit.amend_no_head")]
    AmendNoHead,
    #[error("commit.sign_off_needs_identity")]
    SignOffNeedsIdentity,
}

impl CommitRequestError {
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::NothingSelected => "commit.nothing_selected",
            Self::EmptyMessage => "commit.empty_message",
            Self::ConflictsBlocked => "commit.conflicts_blocked",
            Self::AmendNoMessage => "commit.amend_no_message",
            Self::AmendNoHead => "commit.amend_no_head",
            Self::SignOffNeedsIdentity => "commit.sign_off_needs_identity",
        }
    }
}

impl CommitRequest {
    /// Validates a panel selection into a commit request (M1 Step 2/3).
    /// `previous_message` is HEAD's message and only used for amend+keep-message.
    pub fn from_scope(
        scope: &CommitScope,
        message: &str,
        amend: bool,
        amend_options: AmendOptions,
        previous_message: Option<&str>,
    ) -> Result<Self, CommitRequestError> {
        Self::from_scope_with(
            scope,
            message,
            amend,
            amend_options,
            previous_message,
            CommitExtras::default(),
        )
    }

    /// Full form with the 2.11.2 commit options.
    pub fn from_scope_with(
        scope: &CommitScope,
        message: &str,
        amend: bool,
        amend_options: AmendOptions,
        previous_message: Option<&str>,
        extras: CommitExtras,
    ) -> Result<Self, CommitRequestError> {
        if scope.has_conflicts() {
            return Err(CommitRequestError::ConflictsBlocked);
        }
        if scope.is_empty() {
            return Err(CommitRequestError::NothingSelected);
        }
        let trimmed = message.trim();
        let mut effective_message = if trimmed.is_empty() {
            match (amend, amend_options.keep_message, previous_message) {
                (true, true, Some(previous)) => previous.to_string(),
                (true, _, _) => return Err(CommitRequestError::AmendNoMessage),
                (false, _, _) => return Err(CommitRequestError::EmptyMessage),
            }
        } else {
            message.to_string()
        };
        if extras.sign_off {
            effective_message = match &extras.sign_off_signature {
                Some(signature) => with_sign_off(&effective_message, signature),
                None => return Err(CommitRequestError::SignOffNeedsIdentity),
            };
        }
        let paths = scope.paths();
        // A rename source the user also selected is committed as a selected path,
        // not as a removal: the row they picked decides the content, and removing it
        // first would drop a path that is in `paths`.
        let chosen: std::collections::BTreeSet<&RepoPath> = paths.iter().collect();
        let removals = scope
            .removals()
            .into_iter()
            .filter(|path| !chosen.contains(path))
            .collect();
        Ok(Self {
            message: effective_message,
            amend,
            amend_options,
            paths,
            removals,
            staged_only: Vec::new(),
            sign_off: extras.sign_off,
            author_override: extras.author,
            run_hooks: extras.run_hooks,
            sign: extras.sign,
        })
    }

    pub fn validate_against_head(&self, has_head: bool) -> Result<(), CommitRequestError> {
        if self.amend && !has_head {
            return Err(CommitRequestError::AmendNoHead);
        }
        Ok(())
    }

    /// Whether the write lane must take the author from HEAD instead of the request.
    ///
    /// `git commit --amend` inherits HEAD's author, so `keep_author` mirrors git
    /// (measured: `.tmp/probe110/probe110.log` U1). But an author the user picked in
    /// ⚙ is a direct instruction, and git itself ranks it above inheritance — in the
    /// same log U2 set `GIT_AUTHOR_NAME` on an amend and git still wrote HEAD's
    /// author, because only the explicit `--author` overrides inheritance. Keeping
    /// `keep_author`'s default (`true`, because Amend's ⌄ shows the switch checked)
    /// from silently discarding that choice is the point of this method: a checked
    /// 「按上次作者提交」 plus an author line must commit as the author line.
    pub fn author_from_head(&self) -> bool {
        self.amend && self.amend_options.keep_author && self.author_override.is_none()
    }
}

/// Extra 2.11.2 commit options applied after the message is resolved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitExtras {
    pub sign_off: bool,
    /// Signature appended as `Signed-off-by:`; the committer identity.
    pub sign_off_signature: Option<Signature>,
    pub author: Option<Signature>,
    /// Git runs pre-commit/commit-msg/post-commit hooks unless disabled.
    pub run_hooks: bool,
    /// Ask the write lane to GPG-sign the new commit (2.13.1). `false` is the
    /// do-nothing default so callers that have not adopted signing keep working.
    pub sign: bool,
}

/// Appends the trailer exactly like `git commit -s`: no replacement of an
/// existing identical trailer (git still appends, but keeping it stable avoids
/// accidental duplicates when amending with an already-signed message).
pub fn with_sign_off(message: &str, signature: &Signature) -> String {
    let line = format!("Signed-off-by: {} <{}>", signature.name, signature.email);
    let mut body = message.trim_end().to_string();
    if body.lines().any(|existing| existing.trim() == line) {
        return body;
    }
    if !body.is_empty() {
        body.push('\n');
        body.push('\n');
    }
    body.push_str(&line);
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::change::{Change, ChangeKind, Stage};
    use crate::domain::scope::CommitScope;

    fn scope_of(paths: &[&str]) -> CommitScope {
        let changes: Vec<Change> = paths
            .iter()
            .map(|path| {
                Change::new(
                    RepoPath::new(*path).unwrap(),
                    ChangeKind::Modified,
                    Stage::Unstaged,
                )
            })
            .collect();
        let selection = changes.iter().map(|change| change.key()).collect();
        CommitScope::from_selection(&changes, &selection)
    }

    #[test]
    fn empty_message_rejected_for_regular_commit() {
        let scope = scope_of(&["a.txt"]);
        assert_eq!(
            CommitRequest::from_scope(&scope, "  ", false, AmendOptions::default(), None)
                .unwrap_err(),
            CommitRequestError::EmptyMessage
        );
    }

    #[test]
    fn nothing_selected_rejected() {
        let scope = CommitScope::default();
        assert_eq!(
            CommitRequest::from_scope(&scope, "msg", false, AmendOptions::default(), None)
                .unwrap_err(),
            CommitRequestError::NothingSelected
        );
    }

    #[test]
    fn amend_with_kept_message_uses_previous() {
        let scope = scope_of(&["a.txt"]);
        let request =
            CommitRequest::from_scope(&scope, "", true, AmendOptions::default(), Some("old"))
                .unwrap();
        assert_eq!(request.message, "old");
        assert_eq!(request.paths.len(), 1);
    }

    #[test]
    fn amend_without_kept_message_requires_message() {
        let scope = scope_of(&["a.txt"]);
        let options = AmendOptions {
            keep_message: false,
            ..AmendOptions::default()
        };
        assert_eq!(
            CommitRequest::from_scope(&scope, " ", true, options, Some("old")).unwrap_err(),
            CommitRequestError::AmendNoMessage
        );
    }

    #[test]
    fn amend_requires_head() {
        let scope = scope_of(&["a.txt"]);
        let request =
            CommitRequest::from_scope(&scope, "msg", true, AmendOptions::default(), Some("old"))
                .unwrap();
        assert_eq!(
            request.validate_against_head(false).unwrap_err(),
            CommitRequestError::AmendNoHead
        );
        assert!(request.validate_against_head(true).is_ok());
    }

    fn signature() -> Signature {
        Signature::new("Ada Lovelace", "ada@example.com", 0, 0)
    }

    #[test]
    fn sign_off_appends_trailer_with_blank_line() {
        let scope = scope_of(&["a.txt"]);
        let extras = CommitExtras {
            sign_off: true,
            sign_off_signature: Some(signature()),
            author: None,
            run_hooks: true,
            sign: false,
        };
        let request = CommitRequest::from_scope_with(
            &scope,
            "feat: x",
            false,
            AmendOptions::default(),
            None,
            extras,
        )
        .unwrap();
        assert_eq!(
            request.message,
            "feat: x

Signed-off-by: Ada Lovelace <ada@example.com>"
        );
        assert!(request.sign_off);
        assert!(request.run_hooks);
    }

    #[test]
    fn sign_off_is_idempotent_and_works_on_empty_body() {
        let line = "Signed-off-by: Ada Lovelace <ada@example.com>";
        assert_eq!(
            with_sign_off(
                &format!(
                    "msg

{line}"
                ),
                &signature()
            ),
            format!(
                "msg

{line}"
            )
        );
        assert_eq!(with_sign_off("", &signature()), line);
    }

    #[test]
    fn sign_off_without_identity_is_rejected() {
        let scope = scope_of(&["a.txt"]);
        let extras = CommitExtras {
            sign_off: true,
            sign_off_signature: None,
            author: None,
            run_hooks: true,
            sign: false,
        };
        assert_eq!(
            CommitRequest::from_scope_with(
                &scope,
                "msg",
                false,
                AmendOptions::default(),
                None,
                extras
            )
            .unwrap_err(),
            CommitRequestError::SignOffNeedsIdentity
        );
    }

    #[test]
    fn author_override_is_carried_through() {
        let scope = scope_of(&["a.txt"]);
        let extras = CommitExtras {
            sign_off: false,
            sign_off_signature: None,
            author: Some(signature()),
            run_hooks: false,
            sign: true,
        };
        let request = CommitRequest::from_scope_with(
            &scope,
            "msg",
            false,
            AmendOptions::default(),
            None,
            extras,
        )
        .unwrap();
        assert_eq!(
            request.author_override.as_ref().unwrap().name,
            "Ada Lovelace"
        );
        assert!(!request.run_hooks);
        assert!(request.sign);
    }

    #[test]
    fn signing_defaults_to_off_for_plain_extras() {
        let scope = scope_of(&["a.txt"]);
        let request = CommitRequest::from_scope_with(
            &scope,
            "msg",
            false,
            AmendOptions::default(),
            None,
            CommitExtras::default(),
        )
        .unwrap();
        // A request built by a caller that knows nothing about signing must not
        // silently take the signing branch (2.13.1).
        assert!(!request.sign);
    }

    fn amend_request(author: Option<Signature>, keep_author: bool) -> CommitRequest {
        let scope = scope_of(&["a.txt"]);
        CommitRequest::from_scope_with(
            &scope,
            "msg",
            true,
            AmendOptions {
                keep_author,
                ..AmendOptions::default()
            },
            Some("previous"),
            CommitExtras {
                author,
                ..CommitExtras::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn amend_without_an_explicit_author_replays_heads_author() {
        assert!(amend_request(None, true).author_from_head());
    }

    #[test]
    fn an_explicit_author_outranks_keep_author() {
        // The regression this guards: Amend's ⌄ defaults to checked, so every amend
        // with an author chosen in ⚙ used to replay HEAD's author and drop the choice.
        assert!(!amend_request(Some(signature()), true).author_from_head());
    }

    #[test]
    fn keep_author_off_uses_the_committer_identity() {
        assert!(!amend_request(None, false).author_from_head());
    }

    #[test]
    fn a_plain_commit_never_reads_an_author_from_head() {
        let scope = scope_of(&["a.txt"]);
        let request = CommitRequest::from_scope_with(
            &scope,
            "msg",
            false,
            AmendOptions::default(),
            None,
            CommitExtras::default(),
        )
        .unwrap();
        assert!(!request.author_from_head());
    }
}
