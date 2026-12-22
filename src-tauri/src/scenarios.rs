//! Wire mirror of the scenario planner's request enum (DESIGN.md 2.14.4).
//!
//! `domain::tool_roles::DiffScenario` is the pure planner's input and already
//! carries its serde shape (an internally tagged `kind` with camelCase
//! variants). This DTO exists because the `core::api` DTO layer is frozen
//! (it is the hand-written mirror the TS contract gate scans, and the lead
//! owns it): the external-tool commands therefore declare their wire type
//! next to the commands that use it, exactly like `clipboard.rs` keeps its
//! command surface local. The mapping is total and field-for-field — the
//! planner performs every validation (`plan` returns `PlanError` for bad
//! hex/selectors/paths), so nothing is checked or rewritten here, and a
//! future field added to the domain enum has to be added here too or the
//! match below stops compiling, which is the intended breakage.
//!
//! TS mirror: the type is registered in `main.rs::bindings` and exported into
//! `ui/src/api/bindings.ts` by the export test.

use git_core::domain::tool_roles::DiffScenario;
use serde::{Deserialize, Serialize};

/// One diff/merge request from the UI (2.14.4), mirroring
/// [`DiffScenario`] variant-for-variant. The serde attributes must stay in
/// lockstep with the domain enum: same tag name, same casing, or the TS
/// union stops matching what the planner-side code expects.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DiffScenarioDto {
    /// Working copy against HEAD — the Commit-panel row.
    WorktreeVsHead { path: String },
    /// A commit against its first parent — the log diff (2.11.3).
    CommitVsParent { commit: String, path: String },
    /// Explicit A-vs-B pair — the compare view (2.11.6).
    TwoCommits {
        left: String,
        right: String,
        path: String,
    },
    /// What a stash entry changed against the commit it was saved from (2.14.1).
    StashVsBase { stash: String, path: String },
    /// The three index stages plus the marked-up working file — the conflict
    /// editor (2.10.2), routed to the merge tool by the planner.
    ConflictSides { path: String },
}

impl DiffScenarioDto {
    /// The conflict request the merge commands take by bare path (2.10.2):
    /// there is exactly one shape, so the command signature stays `(repoId,
    /// path)` instead of leaking the union to the conflict dialog.
    pub fn conflict_sides(path: &str) -> Self {
        Self::ConflictSides {
            path: path.to_string(),
        }
    }

    /// The repository-relative path every variant carries. The trust gate
    /// (`RepoRouter::tool_path`) needs exactly one path to validate before any
    /// read lane exists; each variant's own `path` field is that path.
    pub fn scenario_path(&self) -> &str {
        match self {
            Self::WorktreeVsHead { path }
            | Self::CommitVsParent { path, .. }
            | Self::TwoCommits { path, .. }
            | Self::StashVsBase { path, .. }
            | Self::ConflictSides { path } => path,
        }
    }

    /// Total mapping to the planner input; validation is [`DiffScenario`]'s
    /// job (`tool_roles::plan`), not the wire's.
    pub fn to_scenario(&self) -> DiffScenario {
        match self {
            Self::WorktreeVsHead { path } => DiffScenario::WorktreeVsHead { path: path.clone() },
            Self::CommitVsParent { commit, path } => DiffScenario::CommitVsParent {
                commit: commit.clone(),
                path: path.clone(),
            },
            Self::TwoCommits { left, right, path } => DiffScenario::TwoCommits {
                left: left.clone(),
                right: right.clone(),
                path: path.clone(),
            },
            Self::StashVsBase { stash, path } => DiffScenario::StashVsBase {
                stash: stash.clone(),
                path: path.clone(),
            },
            Self::ConflictSides { path } => DiffScenario::ConflictSides { path: path.clone() },
        }
    }
}

/// The DTO is a byte-for-byte contract statement: `to_scenario` mapping every
/// variant and `conflict_sides` being the dialog's one shape. A silent field
/// drop on either side shows up here rather than as a wrong diff pane.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_maps_field_for_field() {
        let cases = [
            (
                DiffScenarioDto::WorktreeVsHead {
                    path: "a/b.txt".into(),
                },
                DiffScenario::WorktreeVsHead {
                    path: "a/b.txt".into(),
                },
            ),
            (
                DiffScenarioDto::CommitVsParent {
                    commit: "c".repeat(40),
                    path: "p".into(),
                },
                DiffScenario::CommitVsParent {
                    commit: "c".repeat(40),
                    path: "p".into(),
                },
            ),
            (
                DiffScenarioDto::TwoCommits {
                    left: "1".repeat(40),
                    right: "2".repeat(40),
                    path: "p".into(),
                },
                DiffScenario::TwoCommits {
                    left: "1".repeat(40),
                    right: "2".repeat(40),
                    path: "p".into(),
                },
            ),
            (
                DiffScenarioDto::StashVsBase {
                    stash: "stash@{3}".into(),
                    path: "p".into(),
                },
                DiffScenario::StashVsBase {
                    stash: "stash@{3}".into(),
                    path: "p".into(),
                },
            ),
            (
                DiffScenarioDto::ConflictSides { path: "x".into() },
                DiffScenario::ConflictSides { path: "x".into() },
            ),
        ];
        for (dto, expected) in cases {
            assert_eq!(dto.to_scenario(), expected);
        }
    }

    /// The tag casing is the TS union's discriminant spelling; a rename here
    /// silently breaks the generated `DiffScenarioDto` in bindings.ts.
    #[test]
    fn wire_tag_matches_the_domain_casing() {
        let json = serde_json::to_value(DiffScenarioDto::WorktreeVsHead { path: "a".into() })
            .expect("serialisable");
        assert_eq!(json["kind"], serde_json::json!("worktreeVsHead"));
        assert_eq!(json["path"], serde_json::json!("a"));
        let parsed: DiffScenarioDto =
            serde_json::from_value(json).expect("round-trips through the wire shape");
        assert_eq!(parsed, DiffScenarioDto::WorktreeVsHead { path: "a".into() });
    }

    /// `conflict_sides` is the only construction the merge commands accept.
    #[test]
    fn conflict_sides_is_the_named_shape() {
        assert_eq!(
            DiffScenarioDto::conflict_sides("src/main.rs"),
            DiffScenarioDto::ConflictSides {
                path: "src/main.rs".into()
            }
        );
    }
}
