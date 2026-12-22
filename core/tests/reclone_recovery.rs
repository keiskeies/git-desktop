//! Task R: the re-clone exit of DESIGN.md 2.10.4's object-corruption contract.
//!
//! The fixtures are the *measured* shapes from `.tmp/reclone-probe/r1` (a loose
//! object corrupted by overwriting bytes, then `git fsck --full` under git
//! 2.56.0.windows.2): rc 3 and the four stderr lines quoted below verbatim. AGENT-RULES
//! §measured-first — a classification test built on invented stderr proves nothing
//! about the stderr git actually prints, so this file only feeds git's real lines.
//!
//! Three contracts, one per section, each the half that the UI lane cannot check:
//! 1. the measured damage output still classifies as `ObjectCorrupt` and its
//!    *automatic* recovery stays `RunFsck` — fsck first, because re-clone is a
//!    follow-up exit, never a reflex;
//! 2. `Recovery::CloneFromOrigin` keeps its engine-owned identity: key, label
//!    namespace, and the non-destructive flag the confirmation gate reads;
//! 3. the DTO bridge maps it through with the same key and flag, so the UI's
//!    button contract comes from the engine in exactly one place.

use git_core::api::{RecoveryActionDto, RecoveryDto};
use git_core::domain::errorscan::{classify, Diagnosis, GitFailure, Recovery};

/// The measured `git fsck --full` stderr on a corrupted loose object (rc 3).
/// Line-for-line what the probe repository printed; only the trailing newlines
/// are added because `classify` lower-cases the whole buffer.
const MEASURED_FSCK_STDERR: &str = "error: inflate: data stream error (invalid stored block lengths)\n\
    error: unable to unpack header of .git/objects/0d/98c5f194df1a511e3b86153f2c5857673d9e3d\n\
    error: 0d98c5f194df1a511e3b86153f2c5857673d9e3d: object corrupt or missing: .git/objects/0d/98c5f194df1a511e3b86153f2c5857673d9e3d\n\
    missing blob 0d98c5f194df1a511e3b86153f2c5857673d9e3d\n";

#[test]
fn measured_fsck_output_classifies_object_corrupt_with_fsck_first_recovery() {
    // rc is 1, 3, 19 or 128 across the corruption corpus (errorscan's rule-9 doc),
    // so the classification rides the markers; the rc here is pinned anyway
    // because it is what the probe measured and a future git that changes it
    // should at least make this test's comment lie loudly.
    let failure = GitFailure::new(3, MEASURED_FSCK_STDERR.as_bytes());
    let diagnosis = classify(&failure);
    assert_eq!(diagnosis, Diagnosis::ObjectCorrupt);

    // The half the re-clone feature must never break: `recovery()` is
    // single-valued and ObjectCorrupt's answer stays RunFsck. If this ever
    // returns CloneFromOrigin, a corruption failure would open a clone dialog
    // *before* the user knows the repository is actually damaged — the design's
    // 「先 fsck、后重新克隆」 order would be gone and the button's premise (a scan
    // verdict that proves the copy is needed) would be a promise without evidence.
    assert_eq!(diagnosis.recovery(), Recovery::RunFsck);
    // …and the fsck half keeps its own engine key.
    assert_eq!(Recovery::RunFsck.action_key(), "recovery.run_fsck");
}

#[test]
fn clone_from_origin_keeps_its_engine_owned_button_contract() {
    // The wire form `action_key()` produces is the i18n key the merged catalog
    // serves (`recovery.clone_from_origin`) and the form `recoveryOps.ts` rebuilds
    // for its follow-up button — both sides pin this exact string.
    assert_eq!(
        Recovery::CloneFromOrigin.action_key(),
        "recovery.clone_from_origin"
    );

    // The destructiveness singleton. `is_destructive` gates the dialog's
    // confirm-before-run path, and the engine's contract is that exactly one arm
    // is destructive; re-clone opens a dialog and touches zero bytes of the
    // damaged directory, so a `true` here would both lie about the click and
    // silently widen the singleton. (errorscan's own lib test pins the singleton
    // across all arms; this pins the one arm this feature added.)
    assert!(!Recovery::CloneFromOrigin.is_destructive());
}

#[test]
fn dto_bridge_carries_the_reclone_arm_with_key_and_flag() {
    let dto = RecoveryDto::from(Recovery::CloneFromOrigin);
    assert_eq!(dto.action, RecoveryActionDto::CloneFromOrigin);
    // The DTO carries the label key and the flag verbatim — the UI reads *these*,
    // not a re-derivation, and a bridge that flipped the flag would put a
    // confirmation on a click that can lose nothing (or worse, hide one where the
    // engine says bytes die).
    assert_eq!(dto.action_key, "recovery.clone_from_origin");
    assert!(!dto.destructive);

    // Serde shape: the tag the TS union matches on (`{ type: 'clone_from_origin' }`
    // in `ui/src/api/types.ts`). Checked on the serialized JSON so a rename of the
    // arm — which `check-bindings` would mirror into TS anyway — is caught here
    // with the engine's own words in the failure message.
    let json = serde_json::to_value(&dto.action).expect("DTO is serializable");
    assert_eq!(json["type"], "clone_from_origin");
}
