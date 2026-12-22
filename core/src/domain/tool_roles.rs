//! Diff-scenario → tool-role content mapping (DESIGN.md 2.14.4).
//!
//! One place answers "which content does each of `{local}` `{remote}` `{base}`
//! `{merged}` get" for every in-product diff request, as **data**: the pure
//! planner never touches the filesystem and the shell (`src-tauri`) only
//! materialises the bytes and spawns. Role names follow git's own merge-tool
//! vocabulary so the mapping table can be checked against `git mergetool`
//! documentation:
//!
//! | scenario            | LOCAL        | REMOTE   | BASE              | MERGED      |
//! |---------------------|--------------|----------|-------------------|-------------|
//! | worktree vs HEAD    | HEAD blob    | worktree | HEAD blob         | worktree    |
//! | commit vs parent    | parent blob  | commit   | parent blob       | (empty)     |
//! | two commits         | left blob    | right    | merge-base/empty  | (empty)     |
//! | stash entry         | base blob    | stash    | base blob         | (empty)     |
//! | conflict sides      | stage 2      | stage 3  | stage 1           | worktree    |
//!
//! Design decisions recorded here because they are product decisions, not
//! accidents:
//!
//! * **MERGED in plain diffs is the current file** (git mergetool convention:
//!   MERGED is the file you edit). A 2-pane tool never sees it and a 4-pane
//!   tool gets the live worktree copy, which is the only honest answer.
//! * **BASE equals LOCAL whenever the scenario already names the ancestor**
//!   (HEAD, the parent, the stash base): showing "the same file twice" is how
//!   git's own 3-pane diff tools behave for an explicit A-vs-B pair; an empty
//!   BASE pane would suggest the files are unrelated.
//! * **Missing content becomes an empty file, never a refusal** (2-pane "vs
//!   empty" is the universal representation of add/delete; refusing an added
//!   file's diff would break the most common workflow). The only way a role
//!   disappears from the command is the template not carrying its placeholder.
//! * Commit fields are validated as hex OIDs and stash fields as `stash@{N}`
//!   selectors here, so the shell hands the read lane only exact identifiers —
//!   never caller-chosen revision syntax.

use crate::domain::ids::{Oid, RepoPath};
use crate::domain::stash;
use crate::domain::tools::ToolRole;
use serde::{Deserialize, Serialize};

/// One diff request as the UI states it. Tagged so a single Tauri command
/// accepts every scenario. All commit fields are 40-char hex; all stash fields
/// are `stash@{N}` selectors; all paths are repository-relative.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DiffScenario {
    /// Working copy against HEAD — the Commit-panel row (2.14.4 primary entry).
    WorktreeVsHead { path: String },
    /// A commit against its first parent — the log diff (2.11.3).
    CommitVsParent { commit: String, path: String },
    /// Explicit A-vs-B pair — the compare view (2.14.2).
    TwoCommits {
        left: String,
        right: String,
        path: String,
    },
    /// What a stash entry changed against the commit it was saved from
    /// (2.14.1: diff a stash before applying it).
    StashVsBase { stash: String, path: String },
    /// The three index stages plus the marked-up working file — the conflict
    /// editor (2.10.2), routed to the merge tool by [`scenario_kind`].
    ConflictSides { path: String },
}

/// Where the content of one role comes from. Pure data; the shell resolves it
/// with the read lane. Variants are per-source, not per-role, so adding a new
/// scenario only composes existing sources.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContentSource {
    /// The file as it currently sits in the worktree. A missing file resolves
    /// to empty bytes — "vs empty" is how every diff tool renders a delete
    /// (decision table above).
    Worktree,
    /// The blob at this exact commit (hex validated by [`plan`]).
    Commit { hex: String },
    /// The stash entry itself (its changes committed state), selector
    /// validated by [`plan`].
    Stash { selector: String },
    /// The stash entry's first parent — the commit the work was saved from
    /// (same rule as [`stash::base_parent`]).
    StashBase { selector: String },
    /// An index conflict stage: [`STAGE_BASE`], [`STAGE_OURS`] or
    /// [`STAGE_THEIRS`]. Missing stages resolve to empty bytes (DU/AU pairs
    /// genuinely have no stage 1).
    ConflictStage { stage: u8 },
    /// The merge-base of two exact commits when one exists; empty otherwise
    /// (unrelated histories — the 3-pane tool then shows two empty-pane
    /// additions, which is truthful).
    MergeBase { left: String, right: String },
}

/// Index stages as git numbers them: 1 = common ancestor, 2 = ours, 3 = theirs
/// (the numbering `git checkout --ours/--theirs` and every conflict diff tool
/// documentation uses).
pub const STAGE_BASE: u8 = 1;
pub const STAGE_OURS: u8 = 2;
pub const STAGE_THEIRS: u8 = 3;

/// Why a scenario cannot be planned. Distinct codes because the UI hint
/// differs: a bad commit hash is a stale view, a bad path is corrupt input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    InvalidOid(String),
    InvalidSelector(String),
    InvalidPath(String),
}

/// One role's resolved source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleFile {
    pub role: ToolRole,
    pub source: ContentSource,
}

/// A complete plan: all four roles, always in [`ToolRole::PLAN_ORDER`], so the
/// caller's file list and command preview are stable across requests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffPlan {
    pub path: RepoPath,
    pub kind: ToolRoleScenarioKind,
    pub files: Vec<RoleFile>,
}

/// Which external-tool setting a scenario drives, decided once here: conflicts
/// are resolved with the merge tool, everything else is a diff view. Keeping
/// the choice in the plan means the shell cannot second-guess it differently
/// between preview and launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolRoleScenarioKind {
    Diff,
    Merge,
}

/// The scenario → kind rule (see [`DiffPlan::kind`]).
pub fn scenario_kind(scenario: &DiffScenario) -> ToolRoleScenarioKind {
    match scenario {
        // A conflict is a merge to resolve, not a diff to read: the merge tool
        // is the only one with an editable output pane, and MERGED carries the
        // marked-up working file.
        DiffScenario::ConflictSides { .. } => ToolRoleScenarioKind::Merge,
        _ => ToolRoleScenarioKind::Diff,
    }
}

/// Validates the scenario and maps every role to its content source.
pub fn plan(scenario: &DiffScenario) -> Result<DiffPlan, PlanError> {
    let (path, files) = match scenario {
        DiffScenario::WorktreeVsHead { path } => (
            path,
            vec![
                RoleFile {
                    role: ToolRole::Local,
                    source: head(),
                },
                RoleFile {
                    role: ToolRole::Remote,
                    source: ContentSource::Worktree,
                },
                RoleFile {
                    role: ToolRole::Base,
                    source: head(),
                },
                RoleFile {
                    role: ToolRole::Merged,
                    source: ContentSource::Worktree,
                },
            ],
        ),
        DiffScenario::CommitVsParent { commit, path } => (
            path,
            vec![
                RoleFile {
                    role: ToolRole::Local,
                    source: parent_of(commit)?,
                },
                RoleFile {
                    role: ToolRole::Remote,
                    source: commit_source(commit)?,
                },
                RoleFile {
                    role: ToolRole::Base,
                    source: parent_of(commit)?,
                },
                RoleFile {
                    role: ToolRole::Merged,
                    source: ContentSource::Worktree,
                },
            ],
        ),
        DiffScenario::TwoCommits { left, right, path } => (
            path,
            vec![
                RoleFile {
                    role: ToolRole::Local,
                    source: commit_source(left)?,
                },
                RoleFile {
                    role: ToolRole::Remote,
                    source: commit_source(right)?,
                },
                RoleFile {
                    role: ToolRole::Base,
                    source: merge_base_source(left, right)?,
                },
                RoleFile {
                    role: ToolRole::Merged,
                    source: ContentSource::Worktree,
                },
            ],
        ),
        DiffScenario::StashVsBase { stash, path } => (
            path,
            vec![
                RoleFile {
                    role: ToolRole::Local,
                    source: stash_base_source(stash)?,
                },
                RoleFile {
                    role: ToolRole::Remote,
                    source: stash_source(stash)?,
                },
                RoleFile {
                    role: ToolRole::Base,
                    source: stash_base_source(stash)?,
                },
                RoleFile {
                    role: ToolRole::Merged,
                    source: ContentSource::Worktree,
                },
            ],
        ),
        DiffScenario::ConflictSides { path } => (
            path,
            vec![
                RoleFile {
                    role: ToolRole::Local,
                    source: stage(STAGE_OURS),
                },
                RoleFile {
                    role: ToolRole::Remote,
                    source: stage(STAGE_THEIRS),
                },
                RoleFile {
                    role: ToolRole::Base,
                    source: stage(STAGE_BASE),
                },
                RoleFile {
                    role: ToolRole::Merged,
                    source: ContentSource::Worktree,
                },
            ],
        ),
    };
    let path = RepoPath::new(path.clone()).map_err(|_| PlanError::InvalidPath(path.clone()))?;
    Ok(DiffPlan {
        path,
        kind: scenario_kind(scenario),
        files,
    })
}

fn head() -> ContentSource {
    // HEAD is spelled as a well-known commit only through the shell's own
    // `head()` call; `HEAD` is not hex, so the shell special-cases exactly one
    // marker string rather than accepting arbitrary revisions. Keeping the
    // marker inside the enum (instead of a magic string in the wire) means the
    // shell match is exhaustive over `ContentSource`.
    ContentSource::Commit {
        hex: HEAD_MARKER.to_string(),
    }
}

/// The one non-hex value [`ContentSource::Commit`] may carry: the shell
/// resolves it through the session's HEAD lookup (an unborn HEAD then yields
/// empty bytes, which is the truthful "vs empty" for a first-commit diff).
pub const HEAD_MARKER: &str = "HEAD";

fn commit_source(hex: &str) -> Result<ContentSource, PlanError> {
    validate_hex(hex)?;
    Ok(ContentSource::Commit {
        hex: hex.to_string(),
    })
}

fn parent_of(commit: &str) -> Result<ContentSource, PlanError> {
    validate_hex(commit)?;
    Ok(ContentSource::Commit {
        hex: parent_marker(commit),
    })
}

/// Parent requests travel as `commit + marker suffix` so the shell can
/// distinguish "this exact commit" from "its first parent" without a second
/// enum variant per source kind. The shell splits on [`PARENT_SUFFIX`].
pub const PARENT_SUFFIX: &str = "^1";

fn parent_marker(commit: &str) -> String {
    format!("{commit}{PARENT_SUFFIX}")
}

fn stash_source(selector: &str) -> Result<ContentSource, PlanError> {
    validate_selector(selector)?;
    Ok(ContentSource::Stash {
        selector: selector.to_string(),
    })
}

fn stash_base_source(selector: &str) -> Result<ContentSource, PlanError> {
    validate_selector(selector)?;
    Ok(ContentSource::StashBase {
        selector: selector.to_string(),
    })
}

fn merge_base_source(left: &str, right: &str) -> Result<ContentSource, PlanError> {
    validate_hex(left)?;
    validate_hex(right)?;
    Ok(ContentSource::MergeBase {
        left: left.to_string(),
        right: right.to_string(),
    })
}

fn stage(stage: u8) -> ContentSource {
    ContentSource::ConflictStage { stage }
}

fn validate_hex(value: &str) -> Result<(), PlanError> {
    Oid::from_hex(value).map_err(|_| PlanError::InvalidOid(value.to_string()))?;
    Ok(())
}

fn validate_selector(value: &str) -> Result<(), PlanError> {
    stash::parse_selector(value).map_err(|_| PlanError::InvalidSelector(value.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn role(for_role: ToolRole, files: &[RoleFile]) -> &ContentSource {
        files
            .iter()
            .find(|file| file.role == for_role)
            .map(|file| &file.source)
            .expect("plan always covers all four roles")
    }

    #[test]
    fn worktree_vs_head_pairs_live_file_against_head() {
        let plan = plan(&DiffScenario::WorktreeVsHead {
            path: "src/app.rs".into(),
        })
        .unwrap();
        assert_eq!(plan.path.as_str(), "src/app.rs");
        assert_eq!(plan.kind, ToolRoleScenarioKind::Diff);
        assert_eq!(plan.files.len(), 4);
        assert_eq!(role(ToolRole::Local, &plan.files), &head());
        assert_eq!(
            role(ToolRole::Remote, &plan.files),
            &ContentSource::Worktree
        );
        // BASE mirrors LOCAL for an ancestor-known pair (decision table).
        assert_eq!(
            role(ToolRole::Base, &plan.files),
            role(ToolRole::Local, &plan.files)
        );
        assert_eq!(
            role(ToolRole::Merged, &plan.files),
            &ContentSource::Worktree
        );
    }

    #[test]
    fn commit_vs_parent_uses_first_parent_marker() {
        let plan = plan(&DiffScenario::CommitVsParent {
            commit: A.into(),
            path: "a.txt".into(),
        })
        .unwrap();
        assert_eq!(
            role(ToolRole::Local, &plan.files),
            &ContentSource::Commit {
                hex: format!("{A}{PARENT_SUFFIX}")
            }
        );
        assert_eq!(
            role(ToolRole::Remote, &plan.files),
            &ContentSource::Commit { hex: A.into() }
        );
    }

    #[test]
    fn two_commits_use_merge_base_and_exact_blobs() {
        let plan = plan(&DiffScenario::TwoCommits {
            left: A.into(),
            right: B.into(),
            path: "a.txt".into(),
        })
        .unwrap();
        assert_eq!(
            role(ToolRole::Base, &plan.files),
            &ContentSource::MergeBase {
                left: A.into(),
                right: B.into()
            }
        );
    }

    #[test]
    fn stash_vs_base_splits_entry_and_first_parent() {
        let plan = plan(&DiffScenario::StashVsBase {
            stash: "stash@{2}".into(),
            path: "a.txt".into(),
        })
        .unwrap();
        assert_eq!(
            role(ToolRole::Remote, &plan.files),
            &ContentSource::Stash {
                selector: "stash@{2}".into()
            }
        );
        assert_eq!(
            role(ToolRole::Local, &plan.files),
            &ContentSource::StashBase {
                selector: "stash@{2}".into()
            }
        );
    }

    #[test]
    fn conflict_sides_map_ours_theirs_base_and_route_to_merge_tool() {
        let plan = plan(&DiffScenario::ConflictSides {
            path: "a.txt".into(),
        })
        .unwrap();
        assert_eq!(plan.kind, ToolRoleScenarioKind::Merge);
        assert_eq!(role(ToolRole::Local, &plan.files), &stage(STAGE_OURS));
        assert_eq!(role(ToolRole::Remote, &plan.files), &stage(STAGE_THEIRS));
        assert_eq!(role(ToolRole::Base, &plan.files), &stage(STAGE_BASE));
        assert_eq!(
            role(ToolRole::Merged, &plan.files),
            &ContentSource::Worktree
        );
    }

    #[test]
    fn invalid_identifiers_are_refused_before_the_shell_runs() {
        assert_eq!(
            plan(&DiffScenario::CommitVsParent {
                commit: "HEAD~3".into(),
                path: "a".into()
            }),
            Err(PlanError::InvalidOid("HEAD~3".into()))
        );
        assert_eq!(
            plan(&DiffScenario::StashVsBase {
                stash: "refs/stash@{x}".into(),
                path: "a".into()
            }),
            Err(PlanError::InvalidSelector("refs/stash@{x}".into()))
        );
        assert_eq!(
            plan(&DiffScenario::WorktreeVsHead {
                path: "../escape".into()
            }),
            Err(PlanError::InvalidPath("../escape".into()))
        );
    }

    #[test]
    fn scenario_wire_shape_is_tagged_camel_case() {
        let json = serde_json::to_value(&DiffScenario::TwoCommits {
            left: A.into(),
            right: B.into(),
            path: "a.txt".into(),
        })
        .unwrap();
        assert_eq!(json["kind"], "twoCommits");
        assert_eq!(json["left"], A);
        let round: DiffScenario = serde_json::from_value(json).unwrap();
        assert_eq!(
            round,
            DiffScenario::TwoCommits {
                left: A.into(),
                right: B.into(),
                path: "a.txt".into()
            }
        );
    }
}
