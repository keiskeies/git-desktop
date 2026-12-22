//! Cross-language parity contract for per-repository settings resolution
//! (DESIGN.md 2.13.1 作用域).
//!
//! Two independent implementations answer "which settings does this repository
//! use": `Settings::effective` here, and the `effectiveAppearance` /
//! `effectiveGit` / `effectiveDiff` trio in `ui/src/lib/settingsScope.ts`. The
//! mirror is hand-written by contract rather than generated — `check-bindings`
//! proves the *wire types* match and says nothing about merge behaviour — and the
//! engine deliberately does not call `effective` for appearance/diff/strategy
//! (only `repository_protected_branches` and `repository_trust_decisions` cross
//! into the engine), so nothing in the type system or the binding gate notices
//! when one side gains a slot, drops one, or clamps at a different boundary.
//!
//! This file is that notice. Both readers consume
//! `tests/fixtures/settings_effective_parity.json` — one document, one answer
//! table — so a merge change on either side is a red test until the other side
//! and the answers move with it. That drift class is not theoretical: the UI
//! mirror twice shipped a slot the Rust merge applies (`pushAutoUpdate` in both
//! the merge and the presence check, documented in settingsScope.ts), and each
//! time the per-repository toggle was a no-op in the interface only.
//!
//! The fixture is read from disk rather than embedded because it is the *shared*
//! artifact: a copy per language is two files that can disagree, which is the
//! exact failure this test exists to prevent. The path is anchored on
//! `CARGO_MANIFEST_DIR` for the same reason `domain/errorscan.rs` derives its
//! source root that way — an integration test's working directory is not part of
//! the contract, so `../tests/...` would break the moment a runner changes it.

use git_core::settings::{DiffSettings, RepositoryOverrides, Settings};
use serde_json::{Map, Number, Value};
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

/// The appearance slots `Settings::effective` can move, in wire spelling. Each
/// entry is one `if let Some` in that function; the projection *is* the
/// contract, so a slot added to the merge without being added here fails
/// `projection_covers_every_movable_slot` instead of silently going unchecked.
const APPEARANCE_SLOTS: [&str; 2] = ["theme", "uiScale"];
/// The git slots the record has: per-repository *policy*, as opposed to the
/// process-wide configuration (git path, credential mode, hooks) that 2.13.1
/// keeps out of the record.
///
/// The two Update Project defaults are the slots a reader is most likely to drop,
/// because they were added after the projection was written and neither has a
/// visible effect outside one dialog. They are also the pair where a dropped slot
/// is silently *wrong* rather than merely inert: both default to off for the
/// destructive-tier rule (D48), so a mirror that lost `updateCleanDeleted` would
/// keep answering the global value while the panel showed the repository's own
/// "off" — the record would look overridden and behave un-overridden.
const GIT_SLOTS: [&str; 5] = [
    "updateStrategy",
    "pushAutoUpdate",
    "updateStashChanges",
    "updateCleanDeleted",
    "protectedBranches",
];
/// Every field of the diff block: the block is overridden as a unit but merged
/// key by key, so each field is independently movable.
///
/// The list is *not* the guard — `projection_covers_every_movable_slot` compares
/// it against `DiffSettings`' own serialized fields, which is how the breadcrumb
/// slot was found missing here two rounds after the engine, the TS mirror and the
/// settings row all gained it. Keep this list as the answer table and let that
/// assertion do the noticing.
const DIFF_SLOTS: [&str; 12] = [
    "viewMode",
    "whitespace",
    "highlight",
    "contextLines",
    "showWhitespaces",
    "showLineNumbers",
    "showIndentGuides",
    "softWrap",
    "alignChanges",
    "showBreadcrumbs",
    "collapseUnchanged",
    "syntaxHighlighting",
];

/// One row of the shared answer table.
struct Case {
    id: String,
    repository: Option<String>,
    expect: Value,
}

fn fixture() -> Value {
    // One whole path literal rather than a three-link join chain: the fixture
    // gate in scripts/ci mines fixture paths out of these sources by their
    // quoted spelling, and a chain hands it a bare fixtures segment that resolves
    // to no file and reads as a missing fixture (measured round 120). Do not
    // tidy this back into a chain, and do not quote a fixtures-ish word in a
    // comment here — a comment reference is mined exactly like a real one.
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/settings_effective_parity.json");
    let raw = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read parity fixture at {}: {error}", path.display()));
    serde_json::from_str(&raw).expect("parity fixture is valid JSON")
}

/// Overlay `patch`'s keys onto the same-named section of `defaults`, key by key.
/// Deliberately shallow: the fixture states only the fields a case cares about
/// and each reader fills the rest from *its own* defaults, which is what makes
/// one document portable across the two representations — and what catches a
/// reader whose default drifted, since the expectation is written against the
/// values that disagree with the defaults.
fn overlay(target: &mut Map<String, Value>, patch: &Map<String, Value>) {
    for (key, value) in patch {
        target.insert(key.clone(), value.clone());
    }
}

/// The full settings document the fixture describes: every reader's own defaults
/// with the fixture's global sections written over them, plus the override
/// records verbatim.
fn document(fixture: &Value) -> Value {
    let mut base = serde_json::to_value(Settings::default())
        .expect("settings serialize to their own wire format")
        .as_object()
        .expect("settings document is an object")
        .clone();
    if let Some(global) = fixture["global"].as_object() {
        for (section, patch) in global {
            let Some(patch) = patch.as_object() else {
                continue;
            };
            let Some(target) = base
                .get_mut(section)
                .and_then(|value| value.as_object_mut())
            else {
                panic!("fixture patches `{section}`, which the settings document has no object section for");
            };
            overlay(target, patch);
        }
    }
    base.insert("repositories".to_string(), fixture["repositories"].clone());
    Value::Object(base)
}

/// Resolve one case the way the application does: through `Settings::load` (so
/// the schema gate, serde defaults and `normalize` all run exactly as
/// `settings_load` in src-tauri does) and then `effective`, projected onto the
/// slots the fixture answers.
fn resolve(document: &Value, repository: Option<&str>) -> Value {
    let settings = Settings::load(&document.to_string())
        .unwrap_or_else(|error| panic!("parity document must load: {error}"));
    let effective = settings.effective(repository);
    let sections = [
        (
            serde_json::to_value(effective.appearance).expect("appearance serializes"),
            APPEARANCE_SLOTS.as_slice(),
        ),
        (
            serde_json::to_value(effective.git).expect("git serializes"),
            GIT_SLOTS.as_slice(),
        ),
        (
            serde_json::to_value(effective.diff).expect("diff serializes"),
            DIFF_SLOTS.as_slice(),
        ),
    ];
    let mut actual = Map::new();
    for (source, slots) in sections {
        let source = source.as_object().expect("sections are objects");
        for key in slots {
            let value = source.get(*key).unwrap_or_else(|| {
                panic!("resolved settings carry `{key}` — the projection's wire spelling is stale")
            });
            actual.insert((*key).to_string(), value.clone());
        }
    }
    Value::Object(actual)
}

fn cases(fixture: &Value) -> Vec<Case> {
    fixture["cases"]
        .as_array()
        .expect("parity fixture has a cases array")
        .iter()
        .map(|case| {
            let id = case["id"]
                .as_str()
                .expect("every case has an id")
                .to_string();
            let repository = match &case["repository"] {
                Value::Null => None,
                Value::String(path) => Some(path.clone()),
                other => panic!("case {id}: repository is a document key or null, found {other}"),
            };
            Case {
                id,
                repository,
                expect: case["expect"].clone(),
            }
        })
        .collect()
}

/// `uiScale` is an `f32` on this side and a JSON `number` (f64) on the UI side,
/// so the same stored value can differ by f32 representation error — `0.8f32`
/// widens to `0.800000011920929`, not `0.8`. Comparing bit-exactly would make a
/// correct clamp look like drift. The tolerance is the smallest decimal band that
/// covers a f32 round-trip anywhere in the zoom range (`ZOOM_MAX` 2.0 has an f32
/// ulp of 1.2e-7, so 1e-6 leaves margin) while staying four orders of magnitude
/// below the finest scale the interface can produce: `ZOOM_STEP_PERCENT` in
/// App.tsx moves the scale in whole percent, i.e. steps of 0.01.
fn number_equal(expected: &Number, actual: &Number) -> bool {
    let (Some(a), Some(b)) = (expected.as_f64(), actual.as_f64()) else {
        return expected == actual;
    };
    (a - b).abs() <= 1e-6
}

/// Structural equality with the f32 band applied to numbers. Lists stay
/// order-sensitive: both sides keep the user's `protectedBranches` order as
/// stored, so a side that starts sorting would be a real behaviour change.
fn answers_match(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::Number(a), Value::Number(b)) => number_equal(a, b),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| answers_match(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, x)| b.get(key).is_some_and(|y| answers_match(x, y)))
        }
        _ => expected == actual,
    }
}

#[test]
fn every_case_resolves_to_the_shared_answers() {
    let fixture = fixture();
    let document = document(&fixture);
    let expected_keys: BTreeSet<&str> = APPEARANCE_SLOTS
        .into_iter()
        .chain(GIT_SLOTS)
        .chain(DIFF_SLOTS)
        .collect();

    for case in cases(&fixture) {
        let expect = case.expect.as_object().unwrap_or_else(|| {
            panic!(
                "case {}: `expect` must be an object of resolved slots",
                case.id
            )
        });
        let keys: BTreeSet<&str> = expect.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            expected_keys,
            "case {}: `expect` must state every movable slot — a partial answer hides a slot that silently stops being merged",
            case.id
        );
        let actual = resolve(&document, case.repository.as_deref());
        assert!(
            answers_match(&case.expect, &actual),
            "case {}: engine resolved {actual}, the shared answer table says {}",
            case.id,
            case.expect
        );
    }
}

#[test]
fn projection_covers_every_movable_slot() {
    // The projection only protects anything if it is complete. `effective` moves
    // a slot in exactly one place each, so completeness is asserted from the
    // wire types rather than eyeballed: a new field on either side makes one of
    // these assertions fail, and the fix is to extend the lists *and* add a
    // fixture case — not to ship an unchecked field.
    assert_eq!(APPEARANCE_SLOTS.len(), 2, "appearance has theme + ui_scale");
    assert_eq!(GIT_SLOTS.len(), 5, "the record's git slots");

    let diff = serde_json::to_value(DiffSettings::default()).expect("diff serializes");
    let declared: BTreeSet<&str> = DIFF_SLOTS.into_iter().collect();
    let actual: BTreeSet<&str> = diff
        .as_object()
        .expect("diff block is an object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        declared, actual,
        "the diff projection must match DiffSettings' own wire fields"
    );

    // And the override record must offer no slot the projection cannot check.
    let overrides =
        serde_json::to_value(RepositoryOverrides::default()).expect("overrides serialize");
    let offered: BTreeSet<&str> = overrides
        .as_object()
        .expect("override record is an object")
        .keys()
        .map(String::as_str)
        .collect();
    let covered: BTreeSet<&str> = APPEARANCE_SLOTS
        .into_iter()
        .chain(GIT_SLOTS)
        // The diff block is a slot as a unit; its fields are checked above.
        .chain(std::iter::once("diff"))
        // `trusted` is a security decision with its own engine lane (2.13.2) and
        // is excluded from `RepositoryOverrides::is_empty` for the same reason it
        // is excluded from this projection.
        .chain(std::iter::once("trusted"))
        .collect();
    assert_eq!(
        offered, covered,
        "a new override slot needs a projection entry and a fixture case"
    );
}

#[test]
fn every_repository_in_the_table_is_exercised() {
    // A record nobody resolves against is dead weight that looks like coverage:
    // the clamp, empty-list and presence cases each need their own case row.
    let fixture = fixture();
    let records: BTreeSet<&str> = fixture["repositories"]
        .as_object()
        .expect("repositories is a map")
        .keys()
        .map(String::as_str)
        .collect();
    let rows = cases(&fixture);
    let used: BTreeSet<&str> = rows
        .iter()
        .filter_map(|case| case.repository.as_deref())
        .collect();
    for path in &records {
        assert!(
            used.contains(path),
            "override record {path} is resolved by no case"
        );
    }
    // The other reader's answer for "no active repository" is a distinct code
    // path (identity fast path, not a lookup miss), so the table needs it.
    assert!(
        rows.iter().any(|case| case.repository.is_none()),
        "the table must cover the no-active-repository path"
    );
}
