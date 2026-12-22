//! The pre-commit line-ending gate (DESIGN.md 2.10.4 「CRLF 警告」, 2.10.5).
//!
//! Split in two on purpose. Everything here is pure — it turns already-read bytes
//! and already-resolved attributes into the answer the dialog renders — so the
//! judgement that decides whether a user's commit is blocked is unit-testable the
//! same way [`crate::domain::eol`] is. The I/O that gathers those inputs lives in
//! [`crate::app::session::RepoSession::assess_eol`], which is deliberately thin:
//! read config, read attributes, read bytes, hand them over.
//!
//! # Why the app predicts at all
//!
//! git can already refuse a lossy conversion, and does, when `core.safecrlf=true`.
//! Three measured gaps make an in-app pass worth its cost:
//!
//! * `git add a b c` aborts the **whole** command on the first lossy file and its
//!   stderr names only that one (probe `eolmat`, multi-file case). A user staging
//!   200 files learns about one of them, then repeats the loop until they find the
//!   rest.
//! * The default `core.safecrlf` is `false` (probe `eol28` rows with `sc=-`), so an
//!   ordinary repository says nothing at all before the commit.
//! * git's message arrives after the staging attempt, in the console lane
//!   (DESIGN.md 4.10), not as an actionable choice. The 「Commit As Is / Fix and
//!   Commit」 pair in DESIGN.md 2.10.4 exists because the decision belongs *before*
//!   the write.

use crate::domain::change::ChangeKind;
use crate::domain::eol::{
    AutoCrlf, Eol, EolAttributes, EolConfig, EolDirection, EolFlaggedFile, InvalidBooleanValue,
    Platform, Safecrlf, WorktreeEol,
};
use crate::domain::ids::RepoPath;
use crate::ports::{EolConfigRaw, WorktreeUnreadable, KEY_AUTOCRLF, KEY_SAFE_CRLF};

/// Why the gate produced the answer it produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EolPolicy {
    /// The user switched the guard off (`behavior.crlfGuard` = `false`): no dialog, and
    /// the caller does not need to read a single byte of file content.
    Suppressed,
    /// git itself refuses to run with one of the three keys as written, so there is
    /// no prediction to make — the repository is broken, and saying "your commit is
    /// safe" would be invented reassurance.
    Unusable(EolUnusable),
    /// The gate is live with these four inputs resolved.
    Live(EolConfig),
}

/// One unusable key. Only the first is reported, mirroring git: it aborts on the
/// first one it reads, so a repository with two broken keys really does have to fix
/// them one at a time, and listing them all would promise a fix-it-all action the
/// dialog cannot honour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EolUnusable {
    /// The config key, e.g. [`KEY_AUTOCRLF`].
    pub key: &'static str,
    /// The value as git stored it, for the "show details" row.
    pub raw: String,
}

/// Resolve settings plus git config into the domain's four inputs.
///
/// `guard` is `settings.behavior.crlfGuard`: `Some(false)` turns the gate off,
/// `Some(true)` forces it on, `None` means "follow the repository's own
/// configuration". The three-way shape is deliberate — see the field's doc in
/// [`crate::settings::BehaviorSettings`] — and this function is where the
/// difference is meaningful: with `None` an unusable `core.safecrlf` stops the gate
/// (the user's own config is unreadable, so it is theirs to fix), while with
/// `Some(false)` the same broken key is irrelevant because nothing is being decided.
///
/// Order matters and is git's order, not an arbitrary one: git reads `core.autocrlf`
/// while deciding whether to convert at all, so an invalid value there is what the
/// command line would report first.
pub fn resolve_policy(raw: &EolConfigRaw, guard: Option<bool>, platform: Platform) -> EolPolicy {
    if guard == Some(false) {
        return EolPolicy::Suppressed;
    }
    let auto_crlf = match AutoCrlf::parse(raw.autocrlf.as_deref()) {
        Ok(value) => value,
        Err(InvalidBooleanValue) => {
            return EolPolicy::Unusable(unusable(KEY_AUTOCRLF, &raw.autocrlf))
        }
    };
    let safecrlf = match Safecrlf::parse(raw.safecrlf.as_deref()) {
        Ok(value) => value,
        Err(InvalidBooleanValue) => {
            return EolPolicy::Unusable(unusable(KEY_SAFE_CRLF, &raw.safecrlf))
        }
    };
    // `core.eol` has no invalid spelling: git's parser
    // (`crlf_action(git_path, ..., actions, 0)`) maps anything unrecognised —
    // including `bogus`, measured to leave `git add` and `git checkout` at rc=0 in
    // probe `eol38` — onto the same branch as "unset", so the platform decides. The
    // domain models that as `Eol::Platform` for the same reason, and an unusable
    // variant here would report a problem git does not have.
    let core_eol = match raw.eol.as_deref() {
        None => Eol::Platform,
        Some(value) if ascii_eq_ignore_case(value, "lf") => Eol::Lf,
        Some(value) if ascii_eq_ignore_case(value, "crlf") => Eol::Crlf,
        Some(_) => Eol::Platform,
    };
    EolPolicy::Live(EolConfig {
        auto_crlf,
        core_eol,
        // A forced-on guard must not *pretend* the repository is stricter than it
        // is: `safecrlf` stays whatever git says, because it decides whether the
        // commit would actually be refused. The forced value only removes the
        // "silent because git is silent" case, which is the whole point of turning
        // the guard on from the settings page.
        safecrlf,
        platform,
    })
}

fn unusable(key: &'static str, raw: &Option<String>) -> EolUnusable {
    EolUnusable {
        key,
        raw: raw.clone().unwrap_or_default(),
    }
}

/// One staged path with everything the pure layer needs already read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EolInput {
    pub path: RepoPath,
    /// Resolved attributes, or `None` when the attribute read could not answer for
    /// this path. `Some(EolAttributes::NONE)` is a *different* case: git answered
    /// "no attribute applies", which is a real answer.
    pub attributes: Option<EolAttributes>,
    /// Working-tree bytes, or `None` when the path has no readable content on disk.
    /// An empty file is `Some(vec![])`, not `None` — "empty" and "gone" lead to
    /// different answers, and collapsing them would report a real empty file as
    /// unreadable.
    pub bytes: Option<Vec<u8>>,
    /// Set when the reader *deliberately* did not read this path, carrying its
    /// reason. Needed because [`Self::bytes`] cannot distinguish the ways a read
    /// declines — absent, oversize, and unreadable all look identical as `None` —
    /// and a dialog that tells the user "this file is not on disk" about a file they
    /// can see in their editor is worse than telling them nothing.
    pub skipped: Option<WorktreeUnreadable>,
    /// The staged change's kind, kept so a deletion is set apart from an edit: a
    /// `git rm`'d path has nothing to convert, and the plan function's whole subject
    /// is the bytes about to be written into the blob.
    pub kind: ChangeKind,
}

/// The gate's answer for one staged batch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EolReport {
    /// Files the conversion is lossy for, in the order the caller supplied — the
    /// dialog lists them in this order, so it matches the changes panel.
    pub flagged: Vec<EolFlagged>,
    /// Paths the gate could not reach a conclusion about. Never merged into
    /// [`Self::flagged`] and never dropped: D32 — an unanswered question must not be
    /// rendered as either an answer or an all-clear.
    pub unreadable: Vec<EolUnreadable>,
    /// The repository's own `core.safecrlf=true` would abort the staging step, so
    /// 「Commit As Is」 needs the explicit override described on
    /// [`crate::api::EolAssessmentDto::blocks_commit`].
    pub blocks_commit: bool,
}

impl EolReport {
    /// Whether the dialog can stay closed. An unanswered path still counts as
    /// nothing to report — the note is informational; only a flagged file can make a
    /// commit lossy, and the panel shows the note next to the summary either way.
    pub fn is_quiet(&self) -> bool {
        self.flagged.is_empty()
    }
}

/// One lossy path, with the bytes that would fix it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EolFlagged {
    pub path: RepoPath,
    pub direction: EolDirection,
    /// What 「Fix and Commit」 writes into the working tree. Assessing these bytes
    /// again never warns — the fix converges, measured across a 288-configuration ×
    /// 15-content-shape matrix in [`crate::domain::eol`]'s tests.
    pub fixed_bytes: Vec<u8>,
    /// The line endings the file actually has on disk, for the dialog's EOL badge.
    pub profile: WorktreeEol,
}

/// A path the gate could not assess.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EolUnreadable {
    pub path: RepoPath,
    pub reason: EolUnreadableReason,
}

/// Why a path produced no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EolUnreadableReason {
    /// `git check-attr` did not answer all three attributes for this path — a batch
    /// that aborted, or a path git would not resolve. Its conversion depends on
    /// attributes, so guessing `NONE` would silently pick the `core.autocrlf` branch.
    AttributesUnknown,
    /// The staged path has no content on disk to convert: a staged deletion, or a
    /// path whose working-tree file vanished after staging.
    Missing,
    /// The reader refused the file for being larger than
    /// [`WORKTREE_READ_LIMIT`](crate::ports::WORKTREE_READ_LIMIT). Its content may
    /// well be lossy; the gate simply did not look.
    TooLarge,
    /// The file is there but could not be opened or read (permissions, a sharing
    /// violation on Windows, an I/O error).
    Io,
}

impl EolUnreadableReason {
    pub fn message_key(self) -> &'static str {
        match self {
            Self::AttributesUnknown => "eol.unreadable.attributes",
            Self::Missing => "eol.unreadable.missing",
            Self::TooLarge => "eol.unreadable.too_large",
            Self::Io => "eol.unreadable.io",
        }
    }

    /// The reason a reader's refusal turns into.
    pub fn from_unreadable(value: WorktreeUnreadable) -> Self {
        match value {
            WorktreeUnreadable::TooLarge => Self::TooLarge,
            WorktreeUnreadable::Io => Self::Io,
        }
    }

    /// Why one input produced no verdict, or `None` when it produced one.
    ///
    /// Single-sourced because two callers need it — [`assess_inputs`] builds the
    /// dialog's note and the fix command builds the answer to 「修复并提交」 — and two
    /// independent spellings of the same precedence would let the dialog say "too
    /// large" about a path the action then reports as "not on disk".
    ///
    /// The attribute gap outranks the content gap deliberately: when `check-attr`
    /// refused to answer, the bytes decide nothing, and naming the file rather than
    /// the attribute read sends the user to the wrong remedy.
    pub fn for_input(
        attributes: Option<EolAttributes>,
        bytes: Option<&[u8]>,
        skipped: Option<WorktreeUnreadable>,
    ) -> Option<Self> {
        match (attributes, bytes) {
            (Some(_), Some(_)) => None,
            (None, _) => Some(Self::AttributesUnknown),
            (Some(_), None) => Some(skipped.map(Self::from_unreadable).unwrap_or(Self::Missing)),
        }
    }
}

/// Run the gate over already-read inputs.
///
/// A staged **deletion** is clean by definition and skipped without a note: no bytes
/// are written, so nothing can be lost. Listing it would put a routine `git rm` in
/// the same row as a genuine failure to answer, which is the difference between a
/// note that means something and one the user learns to ignore.
///
/// A path whose content cannot be read *while it is still staged as a change* is
/// reported: git will commit the index's version of it, so no working-tree
/// prediction is possible, and saying nothing would claim a check that never
/// happened.
///
/// The order of `inputs` is the order of the answer, so the dialog matches the
/// changes panel instead of inventing a sort of its own.
pub fn assess_inputs(config: EolConfig, inputs: &[EolInput]) -> EolReport {
    let mut report = EolReport::default();
    let mut assessable: Vec<(usize, EolAttributes, &[u8])> = Vec::with_capacity(inputs.len());
    for (index, input) in inputs.iter().enumerate() {
        if input.kind == ChangeKind::Deleted {
            continue;
        }
        match (input.attributes, input.bytes.as_deref()) {
            (Some(attributes), Some(bytes)) => assessable.push((index, attributes, bytes)),
            (attributes, bytes) => {
                if let Some(reason) =
                    EolUnreadableReason::for_input(attributes, bytes, input.skipped)
                {
                    report.unreadable.push(EolUnreadable {
                        path: input.path.clone(),
                        reason,
                    });
                }
            }
        }
    }
    let verdict = config.assess_batch(assessable);
    report.blocks_commit = verdict.blocks_commit;
    for EolFlaggedFile {
        index,
        direction,
        fixed_bytes,
    } in verdict.flagged
    {
        let input = &inputs[index];
        let bytes = input.bytes.as_deref().unwrap_or_default();
        report.flagged.push(EolFlagged {
            path: input.path.clone(),
            direction,
            fixed_bytes,
            profile: crate::domain::eol::inspect_worktree(bytes),
        });
    }
    report
}

/// Whether the batch is worth reading file content for at all.
///
/// Cheap pre-flight for the panel: reading every staged byte to prove a repository
/// is unchanged is the one cost this gate can avoid entirely, and it is avoidable
/// whenever nothing in the repository *and* nothing in the user's config can ask for
/// a conversion.
///
/// `attributes_may_apply` is the caller's answer to "could `.gitattributes` reach
/// these paths" — see [`crate::app::session::RepoSession::assess_eol`] for how it is
/// established, and note that it must stay true whenever the caller is unsure: the
/// attribute file can live in `$GIT_DIR/info/attributes` or in
/// `core.attributesFile`, both outside the worktree.
///
/// `core.eol` is deliberately **absent** from this test, and that follows from the
/// model rather than from caution: [`EolConfig::plan`] rule 2 reaches a conversion
/// only through an attribute or a non-`false` `core.autocrlf`, and the
/// `core.eol` branch sits inside rule 4 — which is only consulted once something has
/// already asked for text treatment. Measured corollary: the fixture's every row
/// with `ac=-|-` and no attribute is identity whatever `core.eol` says, which is why
/// [`crate::domain::eol::EolConfig::core_eol_is_effective`] exists as the domain's
/// own version of this question.
pub fn may_convert(config: &EolConfig, attributes_may_apply: bool) -> bool {
    attributes_may_apply || matches!(config.auto_crlf, AutoCrlf::True | AutoCrlf::Input)
}

fn ascii_eq_ignore_case(a: &str, b: &str) -> bool {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    ab.len() == bb.len() && ab.iter().zip(bb).all(|(x, y)| x.to_ascii_lowercase() == *y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::change::ChangeKind;
    use crate::domain::eol::{EolAttributes, TextAttr};
    use crate::ports::EolConfigRaw;

    fn raw(autocrlf: Option<&str>, eol: Option<&str>, safecrlf: Option<&str>) -> EolConfigRaw {
        EolConfigRaw {
            autocrlf: autocrlf.map(str::to_string),
            eol: eol.map(str::to_string),
            safecrlf: safecrlf.map(str::to_string),
        }
    }

    fn live(autocrlf: Option<&str>, eol: Option<&str>, safecrlf: Option<&str>) -> EolConfig {
        match resolve_policy(&raw(autocrlf, eol, safecrlf), None, Platform::Windows) {
            EolPolicy::Live(config) => config,
            other => panic!("expected a live policy, got {other:?}"),
        }
    }

    fn path(name: &str) -> RepoPath {
        RepoPath::new(name).expect("test path")
    }

    fn input(name: &str, attributes: Option<EolAttributes>, bytes: &[u8]) -> EolInput {
        EolInput {
            path: path(name),
            attributes,
            bytes: Some(bytes.to_vec()),
            kind: ChangeKind::Modified,
            skipped: None,
        }
    }

    /// An input the reader declined to read, carrying the reason it gave.
    fn skipped(name: &str, reason: WorktreeUnreadable) -> EolInput {
        EolInput {
            path: path(name),
            attributes: Some(EolAttributes::NONE),
            bytes: None,
            kind: ChangeKind::Modified,
            skipped: Some(reason),
        }
    }

    fn text_attr() -> EolAttributes {
        EolAttributes {
            text: TextAttr::Forced,
            ..EolAttributes::NONE
        }
    }

    /// `* text eol=lf` — the spelling that makes check-in *and* check-out agree on
    /// LF, which is the only way a CRLF file actually loses bytes.
    fn forced_lf() -> EolAttributes {
        EolAttributes {
            text: TextAttr::Forced,
            eol: crate::domain::eol::EolAttr::Lf,
            ..EolAttributes::NONE
        }
    }

    /// `* text eol=crlf` — forced growth regardless of host.
    fn forced_crlf() -> EolAttributes {
        EolAttributes {
            text: TextAttr::Forced,
            eol: crate::domain::eol::EolAttr::Crlf,
            ..EolAttributes::NONE
        }
    }

    // ---- policy resolution -------------------------------------------------

    #[test]
    fn a_setting_off_short_circuits_before_any_config_is_read() {
        // The broken value proves the ordering: the gate is off, so it never looks.
        let policy = resolve_policy(
            &raw(Some("bogus"), None, Some("bogus")),
            Some(false),
            Platform::Windows,
        );
        assert_eq!(policy, EolPolicy::Suppressed);
    }

    #[test]
    fn an_unusable_autocrlf_is_reported_rather_than_defaulted() {
        // Probe `eol38`: `core.autocrlf=bogus` makes `git status` itself exit 128
        // with `fatal: bad boolean config value 'bogus' for 'core.autocrlf'`. A
        // prediction here would describe a conversion the command line never runs.
        let policy = resolve_policy(&raw(Some("bogus"), None, None), None, Platform::Windows);
        assert_eq!(
            policy,
            EolPolicy::Unusable(EolUnusable {
                key: KEY_AUTOCRLF,
                raw: "bogus".to_string()
            })
        );
    }

    #[test]
    fn an_unusable_safecrlf_names_its_own_key() {
        let policy = resolve_policy(
            &raw(Some("true"), None, Some("maybe")),
            None,
            Platform::Windows,
        );
        assert_eq!(
            policy,
            EolPolicy::Unusable(EolUnusable {
                key: KEY_SAFE_CRLF,
                raw: "maybe".to_string()
            })
        );
    }

    #[test]
    fn autocrlf_is_read_before_safecrlf_like_git_does() {
        let policy = resolve_policy(
            &raw(Some("bogus"), None, Some("maybe")),
            None,
            Platform::Windows,
        );
        assert_eq!(
            policy,
            EolPolicy::Unusable(EolUnusable {
                key: KEY_AUTOCRLF,
                raw: "bogus".to_string()
            }),
            "the key git would choke on first is the one reported"
        );
    }

    #[test]
    fn an_empty_value_is_a_silent_false_not_an_error() {
        // Probe `eol38` `ac_empty_*`: rc=0 everywhere, and the boolean grammar maps
        // "" to false. The trap this documents is that a script writing an empty
        // value gets a quiet `false`, so the gate must agree rather than complain.
        let config = live(Some(""), None, Some(""));
        assert_eq!(config.auto_crlf, AutoCrlf::False);
        assert_eq!(config.safecrlf, Safecrlf::False);
    }

    #[test]
    fn core_eol_accepts_only_lf_and_crlf_and_folds_the_rest() {
        // Probe `eol38` `ce_bogus_*` / `ce_lf2_*`: rc=0, conversion unaffected —
        // git's `crlf_action()` falls through to the platform default for anything
        // it does not recognise. Only two spellings mean anything.
        assert_eq!(live(None, Some("lf"), None).core_eol, Eol::Lf);
        assert_eq!(live(None, Some("CRLF"), None).core_eol, Eol::Crlf);
        for value in ["bogus", "lf2", "", "native", "Native"] {
            assert_eq!(
                live(None, Some(value), None).core_eol,
                Eol::Platform,
                "{value:?}"
            );
        }
        assert_eq!(live(None, None, None).core_eol, Eol::Platform);
    }

    #[test]
    fn forcing_the_guard_on_keeps_git_s_own_refusal_semantics() {
        // `Some(true)` removes "silent because git is silent"; it must not invent a
        // refusal that git would not perform, or the dialog would offer an override
        // for a command that succeeds anyway.
        let forced = match resolve_policy(
            &raw(Some("true"), None, None),
            Some(true),
            Platform::Windows,
        ) {
            EolPolicy::Live(config) => config,
            other => panic!("{other:?}"),
        };
        assert_eq!(forced.safecrlf, Safecrlf::False);
        assert_eq!(forced.auto_crlf, AutoCrlf::True);
        let repo_true = live(Some("true"), None, Some("true"));
        assert_eq!(repo_true.safecrlf, Safecrlf::True);
    }

    #[test]
    fn the_platform_is_carried_through_untouched() {
        let config = match resolve_policy(&EolConfigRaw::default(), None, Platform::Unix) {
            EolPolicy::Live(config) => config,
            other => panic!("{other:?}"),
        };
        assert_eq!(config.platform, Platform::Unix);
        assert_eq!(config.platform.default_eol(), Eol::Lf);
    }

    // ---- batch assessment --------------------------------------------------

    #[test]
    fn an_untouched_batch_is_quiet() {
        let config = live(None, None, None);
        let report = assess_inputs(
            config,
            &[
                input("a.txt", Some(EolAttributes::NONE), b"plain\n"),
                input("b.txt", Some(EolAttributes::NONE), b"crlf\r\n"),
            ],
        );
        assert!(report.is_quiet());
        assert!(report.unreadable.is_empty());
        assert!(!report.blocks_commit);
    }

    #[test]
    fn both_directions_are_flagged_with_their_fix() {
        // `eol=lf` makes a CRLF file lose its CRs on check-in with nothing putting
        // them back (CRLF→LF); `eol=crlf` makes an LF file gain CRs on check-out
        // (LF→CRLF). Both are forced spellings, so the answer is host-independent.
        let config = live(None, None, None);
        let report = assess_inputs(
            config,
            &[
                input("a.txt", Some(forced_lf()), b"a\r\nb\r\n"),
                input("b.txt", Some(forced_crlf()), b"a\nb\n"),
            ],
        );
        let directions: Vec<(String, EolDirection)> = report
            .flagged
            .iter()
            .map(|f| (f.path.to_string(), f.direction))
            .collect();
        assert_eq!(
            directions,
            vec![
                ("a.txt".to_string(), EolDirection::CrlfToLf),
                ("b.txt".to_string(), EolDirection::LFToCrlf),
            ],
            "request order is preserved so the dialog matches the changes panel"
        );
        assert_eq!(report.flagged[0].fixed_bytes, b"a\nb\n");
        assert_eq!(report.flagged[1].fixed_bytes, b"a\r\nb\r\n");
        assert_eq!(report.flagged[0].profile, WorktreeEol::Crlf);
        assert_eq!(report.flagged[1].profile, WorktreeEol::Lf);
    }

    #[test]
    fn an_autocrlf_true_batch_flags_the_growth_on_a_windows_host() {
        // The common real case: Windows developer, `autocrlf=true`, LF file staged.
        let report = assess_inputs(
            live(Some("true"), None, None),
            &[input("a.txt", Some(EolAttributes::NONE), b"a\nb\n")],
        );
        assert_eq!(report.flagged.len(), 1);
        assert_eq!(report.flagged[0].direction, EolDirection::LFToCrlf);
    }

    #[test]
    fn a_missing_attribute_answer_is_never_read_as_no_attribute() {
        let config = live(Some("true"), None, None);
        let report = assess_inputs(config, &[input("a.txt", None, b"a\nb\n")]);
        assert!(
            report.flagged.is_empty(),
            "no conclusion, so no claim either way"
        );
        assert_eq!(
            report.unreadable,
            vec![EolUnreadable {
                path: path("a.txt"),
                reason: EolUnreadableReason::AttributesUnknown
            }]
        );
    }

    #[test]
    fn a_staged_deletion_is_clean_rather_than_unreachable() {
        let config = live(Some("true"), None, None);
        let mut deletion = input("gone.txt", Some(text_attr()), b"");
        deletion.kind = ChangeKind::Deleted;
        deletion.bytes = None;
        let report = assess_inputs(config, &[deletion]);
        assert!(report.flagged.is_empty());
        assert!(
            report.unreadable.is_empty(),
            "a `git rm` is not a failure to answer"
        );
        assert!(report.is_quiet());
    }

    #[test]
    fn a_vanished_working_tree_file_is_reported_not_assumed_safe() {
        // Staged modification whose file was deleted out from under the index: git
        // commits the index copy, so there is no working-tree prediction to make.
        let config = live(Some("true"), None, None);
        let mut vanished = input("a.txt", Some(text_attr()), b"");
        vanished.bytes = None;
        let report = assess_inputs(config, &[vanished]);
        assert_eq!(
            report.unreadable,
            vec![EolUnreadable {
                path: path("a.txt"),
                reason: EolUnreadableReason::Missing
            }]
        );
    }

    #[test]
    fn an_oversize_file_keeps_its_own_reason() {
        // The reader's limit is a policy of ours, not a fact about the repository.
        // Telling the user the file vanished when it is merely large sends them to
        // the wrong window, so the reason survives the crossing into the report.
        let config = live(Some("true"), None, None);
        let report = assess_inputs(config, &[skipped("big.bin", WorktreeUnreadable::TooLarge)]);
        assert_eq!(
            report.unreadable,
            vec![EolUnreadable {
                path: path("big.bin"),
                reason: EolUnreadableReason::TooLarge
            }]
        );
        assert!(report.is_quiet(), "a note row must not open a dialog");
    }

    #[test]
    fn an_io_failure_is_not_reported_as_a_deleted_file() {
        let config = live(Some("true"), None, None);
        let report = assess_inputs(config, &[skipped("locked.txt", WorktreeUnreadable::Io)]);
        assert_eq!(
            report.unreadable,
            vec![EolUnreadable {
                path: path("locked.txt"),
                reason: EolUnreadableReason::Io
            }]
        );
    }

    #[test]
    fn a_missing_reason_loses_to_the_explicit_skip() {
        // `bytes == None` alone cannot tell the three declines apart; whichever the
        // reader named wins, and only a reader that named nothing falls back.
        let config = live(Some("true"), None, None);
        let report = assess_inputs(config, &[skipped("a.txt", WorktreeUnreadable::TooLarge)]);
        assert_ne!(report.unreadable[0].reason, EolUnreadableReason::Missing);
    }

    #[test]
    fn an_empty_file_is_assessed_rather_than_reported_missing() {
        let config = live(Some("true"), None, None);
        let report = assess_inputs(
            config,
            &[input("empty.txt", Some(EolAttributes::NONE), b"")],
        );
        assert!(
            report.unreadable.is_empty(),
            "Some(vec![]) is a read, not a failure"
        );
        assert!(
            report.flagged.is_empty(),
            "nothing to convert in zero bytes"
        );
    }

    #[test]
    fn git_s_own_refusal_is_reported_separately_from_the_warning() {
        let lossy = [input("a.txt", Some(forced_lf()), b"a\r\nb\r\n")];
        let warn = assess_inputs(live(None, None, Some("warn")), &lossy);
        assert_eq!(warn.flagged.len(), 1);
        assert!(
            !warn.blocks_commit,
            "`warn` converts and tells — nothing to override"
        );

        let strict = assess_inputs(live(None, None, Some("true")), &lossy);
        assert_eq!(strict.flagged.len(), 1);
        assert!(
            strict.blocks_commit,
            "`safecrlf=true` aborts the staging step"
        );

        let silent = assess_inputs(live(None, None, None), &lossy);
        assert_eq!(
            silent.flagged.len(),
            1,
            "the app warns where git says nothing"
        );
        assert!(!silent.blocks_commit);
    }

    #[test]
    fn a_note_row_does_not_open_a_dialog() {
        let config = live(Some("true"), None, None);
        let report = assess_inputs(config, &[input("a.txt", None, b"a\nb\n")]);
        assert!(
            report.is_quiet(),
            "an unanswered path is a note, not a blocked commit"
        );
        assert_eq!(report.unreadable.len(), 1);
    }

    #[test]
    fn reasons_have_distinct_message_keys() {
        assert_ne!(
            EolUnreadableReason::AttributesUnknown.message_key(),
            EolUnreadableReason::Missing.message_key()
        );
    }

    // ---- pre-flight --------------------------------------------------------

    #[test]
    fn a_repository_that_cannot_convert_skips_the_content_read() {
        let plain = live(None, None, None);
        assert!(
            !may_convert(&plain, false),
            "no autocrlf and no reachable attributes"
        );
        assert!(
            may_convert(&plain, true),
            "a .gitattributes can say anything"
        );
        assert!(may_convert(&live(Some("true"), None, None), false));
        assert!(may_convert(&live(Some("input"), None, None), false));
        assert!(!may_convert(&live(Some("false"), None, None), false));
        // `core.safecrlf` alone never converts anything, so it must not defeat the
        // pre-flight — reading every staged byte to prove a repo is unchanged is
        // exactly the cost this function exists to avoid.
        assert!(!may_convert(&live(None, None, Some("true")), false));
    }

    #[test]
    fn core_eol_alone_does_not_defeat_the_pre_flight() {
        // `plan()` rule 2 needs an attribute or a non-false `autocrlf` before any
        // conversion happens; `core.eol` only chooses the target once one has. So a
        // repository with `core.eol=crlf` and no attributes still needs no byte reads.
        assert!(!may_convert(&live(None, Some("crlf"), None), false));
        assert!(!may_convert(&live(None, Some("lf"), None), false));
        // Once something *does* ask for text treatment, the same config converts.
        let report = assess_inputs(
            live(None, Some("crlf"), None),
            &[input("a.txt", Some(text_attr()), b"a\nb\n")],
        );
        assert_eq!(
            report.flagged.len(),
            1,
            "core.eol=crlf plus text grows on a Windows host"
        );
    }

    #[test]
    fn unset_and_false_autocrlf_share_the_pre_flight_answer() {
        // Probe `eol28`: rows with `ac=-` are byte-identical to `ac=false`, so the
        // pre-flight must not treat them apart either.
        assert!(!may_convert(&live(None, None, None), false));
        assert!(!may_convert(&live(Some("false"), None, None), false));
    }
}
