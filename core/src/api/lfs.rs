//! Wire types for the Git LFS lane (availability, gate, plan, run outcome).
//!
//! Every DTO here is a *mirror* of [`crate::domain::lfs_fetch`] — one `From`
//! impl per type, exhaustive match, so a new domain arm breaks this file at
//! compile time instead of deserialising into a stale shape on the TS side.
//! The DTOs carry no logic: decisions live in the domain, keys ship as
//! strings, and the UI renders the key it is given (DESIGN.md 4.12.2 — the
//! engine sends `message_key`s, the i18n catalogue owns the sentences).
//!
//! Forward-compatibility posture, deliberately asymmetric:
//! * *Adding* a domain arm later (a new failure class, a new plan verb) is a
//!   compile-forced addition here; the TS mirror lists tag unions, so an
//!   unknown tag fails loudly in a `switch`, never silently as `undefined`.
//! * Every *optional* field is `#[serde(default, skip_serializing_if)]` so an
//!   older UI that has never seen the field still parses a newer payload —
//!   the same posture [`GitCapabilitiesDto`] uses for its probe extras.
//! * The outcome DTO keeps `Partial` and `Cancelled` as *separate tags* from
//!   `Complete` (domain doc): there is no `{ ok: true }` on this boundary
//!   that a renderer could mistake for "all objects moved" — the measured
//!   fact that git-lfs exits 0 without moving anything
//!   (`.tmp/laneC/lfs-probe/logs/s119`: rc 0, only a `Fetching reference`
//!   line) is exactly the bug class this shape refuses.
//!
//! Numeric rule (repo-wide): no bare `u64`/`i64` crosses here — every one is
//! `#[specta(type = f64)]` with an inline proof that the lossy range beyond
//! 2^53 is unreachable for that field (pattern established at
//! [`crate::api::advanced`] `StashDto::time`, line 1081). No `#[specta::specta]`
//! attributes: these are plain data carriers; the command wrapper (main lane)
//! owns annotation.

use crate::domain::lfs_fetch as domain;
use crate::domain::lfs_probe as probe;
use serde::{Deserialize, Serialize};

/// Parsed `git-lfs/x.y.z` release triple ([`domain::LfsVersion`]). Each
/// component is `u32`; git version components never approach 2^53, so these
/// ride as plain numbers with no specta override needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LfsVersionDto {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl From<domain::LfsVersion> for LfsVersionDto {
    fn from(v: domain::LfsVersion) -> Self {
        Self {
            major: v.major,
            minor: v.minor,
            patch: v.patch,
        }
    }
}

/// Which half of the availability question the answer is
/// ([`domain::LfsAvailability`]). `Present` carries the parsed version so the
/// settings page can show it without re-parsing raw output — the engine never
/// forwards raw `git lfs version` bytes across IPC for the UI to interpret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum LfsAvailabilityStateDto {
    Present { version: LfsVersionDto },
    // `git: 'lfs' is not a git command.` (probe `logs/e00.err`, rc 1).
    BinaryMissing,
    // Installed but below the engine floor; the UI offers "upgrade git-lfs"
    // rather than the install prompt (`domain::MIN_LFS_VERSION` carries the
    // documented rationale). Documented with `//` rather than `///` per the
    // `RecoveryActionDto` house rule: partial `///` coverage makes the
    // bindings generator splice comments into the middle of a union line.
    VersionTooOld { version: LfsVersionDto },
    // The binary answered but the version line was not `git-lfs/x.y.z…`, so
    // the floor cannot be checked (vendor wrapper, distro shim). `raw` is the
    // trimmed first line, kept for the diagnostics panel only — never
    // interpolated into a sentence (DESIGN.md 4.12.2).
    Unrecognised { raw: String },
}

/// Availability plus its copy key in one object, so the settings page renders
/// a single fetch (`GitProbeDto::error_key` precedent in this module).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LfsAvailabilityDto {
    pub state: LfsAvailabilityStateDto,
    /// `lfs.available` / `lfs.binary_missing` / `lfs.version_too_old`,
    /// straight from [`domain::LfsAvailability::message_key`] — the DTO never
    /// hard-codes key strings, so a domain rename cannot drift half-way.
    pub message_key: String,
}

impl From<domain::LfsAvailability> for LfsAvailabilityDto {
    fn from(a: domain::LfsAvailability) -> Self {
        let state = match a.clone() {
            domain::LfsAvailability::Present(v) => {
                LfsAvailabilityStateDto::Present { version: v.into() }
            }
            domain::LfsAvailability::BinaryMissing => LfsAvailabilityStateDto::BinaryMissing,
            domain::LfsAvailability::VersionTooOld(v) => {
                LfsAvailabilityStateDto::VersionTooOld { version: v.into() }
            }
            domain::LfsAvailability::Unrecognised(raw) => {
                // Ceiling comes from [`crate::domain::errorscan::clip`], the one
                // cap that governs every captured git/git-lfs sentence in this
                // crate (its doc: two independent limits would let one report
                // outgrow what the failure UI is built to scroll). The measured
                // git-lfs 3.8.0 banner is 60 bytes — `git-lfs/3.8.0 …` — so the
                // cap is defensive, not a routine cut.
                LfsAvailabilityStateDto::Unrecognised {
                    raw: crate::domain::errorscan::clip(&raw),
                }
            }
        };
        Self {
            state,
            message_key: a.message_key().to_string(),
        }
    }
}

/// Why transfers are blocked, if they are ([`domain::BlockCause`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum LfsBlockCauseDto {
    BinaryMissing,
    VersionTooOld,
    // Version line unreadable, so the floor is unverifiable; grouped with the
    // other "the install itself is wrong" causes, and the copy tells the user
    // to check the install rather than to install.
    VersionUnreadable,
    NotInitialised,
    // The repository-side state could not be read. A distinct tag because the
    // fix is distinct (retry / check the install, not "run the setup") and
    // because collapsing it into `notInitialised` would tell a user their
    // repository is misconfigured when a probe failed.
    StateUnknown,
}

impl From<domain::BlockCause> for LfsBlockCauseDto {
    fn from(c: domain::BlockCause) -> Self {
        match c {
            domain::BlockCause::BinaryMissing => Self::BinaryMissing,
            domain::BlockCause::VersionTooOld => Self::VersionTooOld,
            domain::BlockCause::VersionUnreadable => Self::VersionUnreadable,
            domain::BlockCause::NotInitialised => Self::NotInitialised,
            domain::BlockCause::StateUnknown => Self::StateUnknown,
        }
    }
}

/// Repo-level LFS setup state ([`domain::Initialised`]). A three-way tag rather
/// than a bool for the reason the domain type documents: a failed read must not
/// be reported as "this repository is not set up for Git LFS".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum LfsInitialisedDto {
    Yes,
    No,
    Unknown,
}

impl From<domain::Initialised> for LfsInitialisedDto {
    fn from(i: domain::Initialised) -> Self {
        match i {
            domain::Initialised::Yes => Self::Yes,
            domain::Initialised::No => Self::No,
            domain::Initialised::Unknown => Self::Unknown,
        }
    }
}

/// The gate as the UI sees it (DESIGN.md 2.10.4): binary/version state plus
/// repo-level LFS init, plus the single block verdict the domain computed.
/// The UI must not re-derive `blocked` from the two enums —
/// [`domain::Gate::blocked`] owns the severity order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LfsGateDto {
    pub availability: LfsAvailabilityDto,
    /// Repo-level `filter.lfs.process` present (probe `logs/s20.out:32`
    /// configured vs `logs/s117.out:32` empty). `no` alone is not a fault
    /// — a fresh clone of an LFS repo legitimately starts here.
    pub initialised: LfsInitialisedDto,
    /// Copy key for `initialised` itself ([`domain::Initialised::message_key`]),
    /// so a panel can state the state even when nothing is blocked. Sent next to
    /// the tag rather than derived in the renderer, same posture as
    /// `blocked_message_key`.
    pub initialised_message_key: String,
    /// `Some` ⇒ every transfer is refused and the view degrades to
    /// pointer-only; `None` ⇒ transfers allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<LfsBlockCauseDto>,
    /// Copy key for `blocked` when set, from
    /// [`domain::BlockCause::message_key`] (e.g. `lfs.not_initialised`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_message_key: Option<String>,
}

impl From<domain::Gate> for LfsGateDto {
    fn from(gate: domain::Gate) -> Self {
        let blocked = gate.blocked();
        Self {
            availability: gate.availability.into(),
            initialised: gate.initialised.into(),
            initialised_message_key: gate.initialised.message_key().to_string(),
            blocked: blocked.map(LfsBlockCauseDto::from),
            blocked_message_key: blocked.map(|c| c.message_key().to_string()),
        }
    }
}

/// What the worktree bytes of one path are ([`domain::WorktreeKind`]).
/// snake_case tags like every other plain status enum here (`ChangeKindDto`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeKindDto {
    Materialised,
    PointerFile,
    MalformedPointer,
    Absent,
    NotLfsTracked,
}
impl From<domain::WorktreeKind> for WorktreeKindDto {
    fn from(k: domain::WorktreeKind) -> Self {
        match k {
            domain::WorktreeKind::Materialised => Self::Materialised,
            domain::WorktreeKind::PointerFile => Self::PointerFile,
            domain::WorktreeKind::MalformedPointer => Self::MalformedPointer,
            domain::WorktreeKind::Absent => Self::Absent,
            domain::WorktreeKind::NotLfsTracked => Self::NotLfsTracked,
        }
    }
}

/// Where the pointer's object lives ([`domain::ObjectLocation`]). `unknown`
/// travels as its own tag on purpose: the domain refuses to fold it into
/// `cached`, and a wire type that dropped it would tempt the UI to treat a
/// missing cache listing as an all-clear.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ObjectLocationDto {
    Cached,
    NotCached,
    Unknown,
}

impl From<domain::ObjectLocation> for ObjectLocationDto {
    fn from(o: domain::ObjectLocation) -> Self {
        match o {
            domain::ObjectLocation::Cached => Self::Cached,
            domain::ObjectLocation::NotCached => Self::NotCached,
            domain::ObjectLocation::Unknown => Self::Unknown,
        }
    }
}

/// Why git treats one path as an LFS path — the repository's own attribute
/// resolution, never a filename pattern ([`domain::FilterAttribution`]).
///
/// The four "git answered" tags are carried *separately* from the
/// [`LfsPathStatusDto::tracked_by_lfs`] verdict on purpose. A user asking "why is
/// this file not going through LFS" is answered by *this* enum (`unset` — a rule
/// removed it — is a different fix from `unspecified` — no rule covers it), while
/// the verdict answers the stronger "do the rules and the bytes agree". Folding
/// them would either lose the distinction or make the panel re-implement the
/// join [`domain::tracked_by_lfs`] owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum FilterAttributionDto {
    Lfs,
    NotLfs,
    Unset,
    Unspecified,
    Unknown,
}

impl From<domain::FilterAttribution> for FilterAttributionDto {
    fn from(a: domain::FilterAttribution) -> Self {
        match a {
            domain::FilterAttribution::Lfs => Self::Lfs,
            domain::FilterAttribution::NotLfs => Self::NotLfs,
            domain::FilterAttribution::Unset => Self::Unset,
            domain::FilterAttribution::Unspecified => Self::Unspecified,
            domain::FilterAttribution::Unknown => Self::Unknown,
        }
    }
}

/// One path's LFS state as a status row (the gate panel / pointer list feed).
/// `path` is the repository-relative string — `RepoPath` is a domain identity
/// type and, like every other DTO (`ChangeDto::path`), crosses as text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LfsPathStatusDto {
    pub path: String,
    pub kind: WorktreeKindDto,
    pub object: ObjectLocationDto,
    /// Why git treats this path as LFS — the repository's own attribute answer,
    /// never a filename pattern ([`domain::FilterAttribution`]). Travels next to
    /// [`Self::tracked_by_lfs`] rather than being folded into it because the two
    /// answer different questions: this one says *what the rules say*, the verdict
    /// says *whether the rules and the bytes/listing agree*. Collapsing them would
    /// make "no rule covers your file" and "we could not ask" the same badge, the
    /// exact merge the port doc refuses ([`crate::ports::GitLfs::filter_attribution`]).
    pub attribution: FilterAttributionDto,
    /// Whether the repository's own attribute rules route this path through
    /// git-lfs, as three states: `Some(true)` a rule says yes and nothing
    /// contradicts it, `Some(false)` a rule says no (none, an exclusion, or a
    /// different driver) and nothing contradicts it, `None` the two evidence
    /// sources refuse to agree — including the case where the `check-attr`
    /// pass could not answer at all ([`domain::FilterAttribution::Unknown`]).
    ///
    /// [`domain::tracked_by_lfs`] is the only place the two sources meet, and
    /// this field is its answer: the panel must not re-derive a conjunction
    /// the engine already refused to draw. `None` therefore never renders as
    /// "not an LFS file" — the ledger's recorded reason for the whole
    /// attribution pass (DESIGN.md 2.11.4 ①(a) note (a): `git lfs ls-files`
    /// answers the index, so an untracked file matched by `filter=lfs` is
    /// gauged `not_lfs_tracked` from its bytes, and telling that user to add
    /// the `.gitattributes` rule they already have is the wrong sentence).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracked_by_lfs: Option<bool>,
    /// Full oid when established; absent for non-LFS paths
    /// (`domain::ObjectRef`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oid: Option<String>,
    /// Declared object size in bytes from the pointer's own `size=` line.
    ///
    /// `f64` for the boundary rule (module doc). Unreachability proof: the
    /// value is the *pointer-declared* size of one file; exceeding 2^53 would
    /// mean a single LFS-tracked file larger than 8 PiB — no filesystem this
    /// client addresses (FAT32 caps at 4 GiB, NTFS practical files are TiB at
    /// most) can produce it, so no precision is ever lost in practice. Same
    /// argument the `#[specta(type = f64)]` bytes fields in
    /// [`crate::api::advanced`] make per field.
    ///
    /// `None` when only the `ls-files -l` oid is known: the plain listing
    /// carries no machine-readable size (the `-s` suffix is display text —
    /// probe `logs2/q48` shows human-rounded `(700 B)`, refused as truth).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(type = Option<f64>)]
    pub size: Option<u64>,
}

impl From<&domain::PathGauge> for LfsPathStatusDto {
    fn from(g: &domain::PathGauge) -> Self {
        Self {
            path: g.path.as_str().to_string(),
            kind: g.kind.into(),
            object: g.object.into(),
            attribution: g.attribution.into(),
            tracked_by_lfs: domain::tracked_by_lfs(g),
            oid: g.object_id.as_ref().map(|o| o.oid.clone()),
            size: g.object_id.as_ref().and_then(|o| o.size),
        }
    }
}

/// The full LFS status read: gate plus per-path rows, produced in one
/// round trip so the panel cannot render a gate from one instant and rows
/// from another.
///
/// `paths` is one page ([`domain::LFS_STATUS_PAGE_MAX_PATHS`]) of the row set
/// in path order, and [`Self::truncated`] says whether the page is full and
/// more rows therefore exist. The point of pairing them is the same as
/// [`domain::MAX_PLAN_PATHS`] with [`LfsPlanDecisionDto::truncated`]: a cap
/// without the flag reads as "no more LFS files exist", which is a claim about
/// the repository rather than about this payload.
///
/// What the cap does *not* narrow: the plan, its `planned` object set and
/// `bytes_at_stake` are computed by the session from the whole row set, so a
/// repository past one page still gets a correct plan and a correct transfer —
/// only the checklist in the panel is shortened.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LfsStatusDto {
    pub gate: LfsGateDto,
    pub paths: Vec<LfsPathStatusDto>,
    /// `paths` fills a whole page, so at least one further LFS path exists in
    /// the repository that is not listed here.
    pub truncated: bool,
}

/// The planned transfer ([`domain::LfsPlan`]), tagged so the UI says exactly
/// which git-lfs spawn the engine would run. Paths cross as strings (see
/// [`LfsPathStatusDto::path`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum LfsPlanDto {
    FetchAll,
    FetchPaths { paths: Vec<String> },
    PullAll,
    PullPaths { paths: Vec<String> },
    PushAll { remote: String },
    PushObjectIds { remote: String, oids: Vec<String> },
}

impl From<domain::LfsPlan> for LfsPlanDto {
    fn from(p: domain::LfsPlan) -> Self {
        let paths = |v: Vec<crate::domain::ids::RepoPath>| {
            v.into_iter().map(|p| p.as_str().to_string()).collect()
        };
        match p {
            domain::LfsPlan::FetchAll => Self::FetchAll,
            domain::LfsPlan::FetchPaths(v) => Self::FetchPaths { paths: paths(v) },
            domain::LfsPlan::PullAll => Self::PullAll,
            domain::LfsPlan::PullPaths(v) => Self::PullPaths { paths: paths(v) },
            domain::LfsPlan::PushAll { remote } => Self::PushAll { remote },
            domain::LfsPlan::PushObjectIds { remote, oids } => Self::PushObjectIds { remote, oids },
        }
    }
}

/// Why the decision looks like this ([`domain::PlanReason`]). `blocked`
/// nests the cause rather than flattening, matching the domain and keeping
/// one severity truth.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum LfsPlanReasonDto {
    Ready,
    Blocked {
        cause: LfsBlockCauseDto,
    },
    NothingToDo,
    EmptyScope,
    NoEligiblePaths,
    /// The path the include list cannot address, so the copy can name it
    /// (`{{context}}`). Mirrors the domain payload for the reason documented
    /// there: the deny list is engine knowledge, so the UI is given the offender
    /// rather than a rule to re-implement.
    UnaddressableScope {
        path: String,
    },
    UnresolvedPushOids,
}

impl From<domain::PlanReason> for LfsPlanReasonDto {
    fn from(r: domain::PlanReason) -> Self {
        match r {
            domain::PlanReason::Ready => Self::Ready,
            domain::PlanReason::Blocked(cause) => Self::Blocked {
                cause: cause.into(),
            },
            domain::PlanReason::NothingToDo => Self::NothingToDo,
            domain::PlanReason::EmptyScope => Self::EmptyScope,
            domain::PlanReason::NoEligiblePaths => Self::NoEligiblePaths,
            domain::PlanReason::UnaddressableScope { path } => Self::UnaddressableScope { path },
            domain::PlanReason::UnresolvedPushOids => Self::UnresolvedPushOids,
        }
    }
}

/// What one path would do in the plan ([`domain::EntryAction`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum EntryActionDto {
    NeedsTransfer,
    TransferNotNeeded,
    ContentPresentSkip,
    NotLfsTracked,
    BlockedMalformedPointer,
    PushBlockedMissingCache,
}

impl From<domain::EntryAction> for EntryActionDto {
    fn from(a: domain::EntryAction) -> Self {
        match a {
            domain::EntryAction::NeedsTransfer => Self::NeedsTransfer,
            domain::EntryAction::TransferNotNeeded => Self::TransferNotNeeded,
            domain::EntryAction::ContentPresentSkip => Self::ContentPresentSkip,
            domain::EntryAction::NotLfsTracked => Self::NotLfsTracked,
            domain::EntryAction::BlockedMalformedPointer => Self::BlockedMalformedPointer,
            domain::EntryAction::PushBlockedMissingCache => Self::PushBlockedMissingCache,
        }
    }
}

/// One planned path. `message_key` rides per row (the `RecoveryDto::action_key`
/// posture) so a new row surface cannot invent its own action→copy table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LfsPlanEntryDto {
    pub path: String,
    pub kind: WorktreeKindDto,
    pub object: ObjectLocationDto,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oid: Option<String>,
    /// Size proof identical to [`LfsPathStatusDto::size`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(type = Option<f64>)]
    pub size: Option<u64>,
    pub action: EntryActionDto,
    pub message_key: String,
}

impl From<domain::PlanEntry> for LfsPlanEntryDto {
    fn from(e: domain::PlanEntry) -> Self {
        Self {
            path: e.path.as_str().to_string(),
            kind: e.kind.into(),
            object: e.object.into(),
            oid: e.object_id.as_ref().map(|o| o.oid.clone()),
            size: e.object_id.as_ref().and_then(|o| o.size),
            action: e.action.into(),
            message_key: e.action.message_key().to_string(),
        }
    }
}

/// The whole decision ([`domain::PlanDecision`]) as one answer. The gate half
/// is `allowed` alone — everything else is display/telemetry, and the
/// `Some ⇔ allowed` coupling of `plan` is preserved (never sent contradicted).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LfsPlanDecisionDto {
    pub allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<LfsPlanDto>,
    pub reason: LfsPlanReasonDto,
    /// Copy key for the reason, from [`domain::PlanReason::message_key`].
    pub reason_message_key: String,
    /// DESIGN.md 2.10.4 degrade in effect: transfers off, pointer view intact.
    pub degraded_to_pointer_only: bool,
    /// `entries` holds the sorted first [`domain::MAX_PLAN_PATHS`]; the plan
    /// itself still covers everything (same honesty pattern as
    /// [`CheckoutBlockedDto::truncated`], so the UI owes an 「等 N 个」 tail).
    pub truncated: bool,
    pub entries: Vec<LfsPlanEntryDto>,
    /// Declared bytes of the objects that would move.
    ///
    /// `f64`, with the range proof the boundary rule demands: this is a sum
    /// of per-pointer declared sizes over one repository's LFS set; reaching
    /// 2^53 would need more than 8 PiB of tracked objects, and the same
    /// practical-ceiling argument as [`LfsPathStatusDto::size`] applies to the
    /// total (additive over values each already below the bound by the
    /// reality of the files they describe).
    #[specta(type = f64)]
    pub bytes_at_stake: u64,
}

impl From<domain::PlanDecision> for LfsPlanDecisionDto {
    fn from(d: domain::PlanDecision) -> Self {
        Self {
            allowed: d.allowed,
            plan: d.plan.map(LfsPlanDto::from),
            reason_message_key: d.reason.message_key().to_string(),
            reason: d.reason.into(),
            degraded_to_pointer_only: d.degraded_to_pointer_only,
            truncated: d.truncated,
            entries: d.entries.into_iter().map(LfsPlanEntryDto::from).collect(),
            bytes_at_stake: d.bytes_at_stake,
        }
    }
}

/// The verb a captured run corresponds to ([`domain::LfsVerb`]) — echoed in
/// job telemetry so the job log names the same word the plan used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum LfsVerbDto {
    Fetch,
    Pull,
    Push,
    Checkout,
    Other,
}

impl From<domain::LfsVerb> for LfsVerbDto {
    fn from(v: domain::LfsVerb) -> Self {
        match v {
            domain::LfsVerb::Fetch => Self::Fetch,
            domain::LfsVerb::Pull => Self::Pull,
            domain::LfsVerb::Push => Self::Push,
            domain::LfsVerb::Checkout => Self::Checkout,
            domain::LfsVerb::Other => Self::Other,
        }
    }
}

/// An object that did not cross the wire ([`domain::MissingObject`]). The
/// push-failure footer lists these verbatim (probe `logs2/q05.out`
/// `(missing) big.bin (<oid>)`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LfsMissingObjectDto {
    pub path: String,
    pub oid: String,
}

impl From<domain::MissingObject> for LfsMissingObjectDto {
    fn from(m: domain::MissingObject) -> Self {
        Self {
            path: m.path,
            oid: m.oid,
        }
    }
}

/// `(done, total)` from a git-lfs progress line ([`domain::ProgressHint`]).
/// *Hint*-qualified on the wire like the domain: progress output is
/// terminal-formatted and may be absent, so consumers must not require it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LfsProgressHintDto {
    /// Object *counts*, not bytes: bounded by the number of objects in one
    /// transfer, so 2^53 is unreachable (it would take nine quadrillion
    /// LFS objects in a single run).
    #[specta(type = f64)]
    pub done: u64,
    /// Same proof as `done`.
    #[specta(type = f64)]
    pub total: u64,
}

impl From<domain::ProgressHint> for LfsProgressHintDto {
    fn from(h: domain::ProgressHint) -> Self {
        Self {
            done: h.done,
            total: h.total,
        }
    }
}

/// The classified failure ([`domain::LfsFailure`]). `unknown` keeps `rc` and
/// a raw excerpt so the 「显示详情」 dialog can quote the tool instead of
/// inventing an explanation (same posture as [`ApiError::context`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum LfsFailureDto {
    BinaryMissing,
    HookSpawnFailed,
    NotInitialised,
    VersionTooOld,
    RemoteMissingObject {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        oid: Option<String>,
    },
    MissingLocalObject,
    Transport,
    SmudgeFailed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
    // Anything unclassified. `rc` is `i32`: git exit codes are single-digit
    // by construction, so the 2^53 rule is vacuous here and no specta
    // override is needed (same reasoning as the u32 fields on
    // [`crate::api::advanced::CompareDto`]). Documented with `//` rather
    // than `///` per the `RecoveryActionDto` rule quoted in
    // [`LfsAvailabilityStateDto`].
    Unknown {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rc: Option<i32>,
        raw: String,
    },
}

impl From<domain::LfsFailure> for LfsFailureDto {
    fn from(f: domain::LfsFailure) -> Self {
        match f {
            domain::LfsFailure::BinaryMissing => Self::BinaryMissing,
            domain::LfsFailure::HookSpawnFailed => Self::HookSpawnFailed,
            domain::LfsFailure::NotInitialised => Self::NotInitialised,
            domain::LfsFailure::VersionTooOld => Self::VersionTooOld,
            domain::LfsFailure::RemoteMissingObject { oid } => Self::RemoteMissingObject { oid },
            domain::LfsFailure::MissingLocalObject => Self::MissingLocalObject,
            domain::LfsFailure::Transport => Self::Transport,
            domain::LfsFailure::SmudgeFailed { path } => Self::SmudgeFailed { path },
            domain::LfsFailure::Unknown { rc, raw } => Self::Unknown { rc, raw },
        }
    }
}

/// The classified result of one git-lfs run
/// ([`domain::LfsRunOutcome`]). This is *the* load-bearing shape of the lane:
/// four tags, and none of `partial` / `cancelled` / `failed` can be rendered
/// as `complete`. `partial` explicitly means "some bytes moved, these did
/// not" (measured push: 3/4 uploaded then `(missing)` rejection, probe
/// `logs2/q05`/`logs/s96`) — a success flag plus a path list would let a
/// future renderer show the green tick; separate tags cannot.
///
/// Object-level proof still belongs to a re-read of the status lane
/// (`LfsStatusDto`): the domain doc records that rc 0 alone coexists with
/// zero objects moved (probe `logs/s119`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum LfsRunOutcomeDto {
    Complete,
    Partial {
        missing: Vec<LfsMissingObjectDto>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transferred_hint: Option<LfsProgressHintDto>,
    },
    Cancelled,
    Failed {
        failure: LfsFailureDto,
        /// Copy key for `failure` ([`domain::LfsFailure::message_key`]), sent
        /// alongside so renderers do not re-derive it from the tag.
        message_key: String,
    },
}

impl From<domain::LfsRunOutcome> for LfsRunOutcomeDto {
    fn from(o: domain::LfsRunOutcome) -> Self {
        match o {
            domain::LfsRunOutcome::Complete => Self::Complete,
            domain::LfsRunOutcome::Partial {
                missing,
                transferred_hint,
            } => Self::Partial {
                missing: missing.into_iter().map(LfsMissingObjectDto::from).collect(),
                transferred_hint: transferred_hint.map(LfsProgressHintDto::from),
            },
            domain::LfsRunOutcome::Cancelled => Self::Cancelled,
            domain::LfsRunOutcome::Failed(failure) => {
                let message_key = failure.message_key().to_string();
                Self::Failed {
                    failure: failure.into(),
                    message_key,
                }
            }
        }
    }
}

/// One hook situation an install would meet ([`probe::HookState`]).
///
/// Mirrored rather than flattened into booleans because the three cases carry
/// different advice: `owned` means an install has nothing to do to the hooks,
/// `none` means it will create files, and `foreign` is the only case where a
/// plain install *refuses* and `--force` would overwrite something the user
/// wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum HookStateDto {
    Owned,
    None,
    Foreign,
}

impl From<probe::HookState> for HookStateDto {
    fn from(s: probe::HookState) -> Self {
        match s {
            probe::HookState::Owned => Self::Owned,
            probe::HookState::None => Self::None,
            probe::HookState::Foreign => Self::Foreign,
        }
    }
}

/// How much of the `filter.lfs.*` setup the repository has
/// ([`probe::LocalFilterState`]). `partial` keeps both lists rather than a
/// count: the actionable half of a half-configured filter is *which* key
/// survived, and a count would make the UI guess it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum LocalFilterStateDto {
    Absent,
    Partial {
        present: Vec<String>,
        missing: Vec<String>,
    },
    Complete,
}

impl From<probe::LocalFilterState> for LocalFilterStateDto {
    fn from(s: probe::LocalFilterState) -> Self {
        match s {
            probe::LocalFilterState::Absent => Self::Absent,
            probe::LocalFilterState::Partial { present, missing } => {
                Self::Partial { present, missing }
            }
            probe::LocalFilterState::Complete => Self::Complete,
        }
    }
}

/// What an explicit `git lfs install --local` would meet here
/// ([`probe::InstallPreview`]).
///
/// The session answers `None` for "there is nothing to do", which is how the
/// panel *hides* the action; this DTO is what a real preview looks like. Both
/// hook lists travel as the engine's own lists so the confirmation dialog can
/// name the files it is about to touch — DESIGN 2.7 refuses a warning the user
/// cannot verify.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LfsInstallPreviewDto {
    pub availability: LfsAvailabilityDto,
    pub filters: LocalFilterStateDto,
    pub filters_message_key: String,
    pub hook_state: HookStateDto,
    pub hook_state_message_key: String,
    /// Hooks that already call git-lfs — listed so a user who maintains their
    /// own `pre-push` can see which files are *not* in the way.
    pub lfs_owned_hooks: Vec<String>,
    /// Hooks git-lfs does not own. Non-empty ⇔ [`Self::force_available`], and
    /// the only reason `--force` exists as an option at all.
    pub foreign_hooks: Vec<String>,
    /// Every real hook file in the directory, so a count the dialog quotes
    /// excludes git's `*.sample` templates (a fresh clone ships ~14 of them).
    /// Bounded by the adapter's own directory-read cap, far below 2^32.
    pub total_hooks: u32,
    /// The directory an install would write into, as git resolves it
    /// (`core.hooksPath` when set, else this repository's `hooks`).
    pub hooks_dir: String,
    /// `core.hooksPath` moved the hooks somewhere shared, so the write is not
    /// confined to this working copy — the preview has to speak louder.
    pub hooks_path_override: bool,
    /// Whether `--force` may be offered at all: only when something of the
    /// user's would be replaced. Deriving it here rather than in the panel
    /// keeps the destructive option gated by the same evidence that produced
    /// it (the engine's own hook scan).
    pub force_available: bool,
}

impl From<probe::InstallPreview> for LfsInstallPreviewDto {
    fn from(p: probe::InstallPreview) -> Self {
        let filters_message_key = p.filters.message_key().to_string();
        let hook_state = p.hooks.state();
        let hook_state_message_key = hook_state.message_key().to_string();
        let force_available = !p.hooks.foreign.is_empty();
        Self {
            availability: p.availability.into(),
            filters: p.filters.into(),
            filters_message_key,
            hook_state: hook_state.into(),
            hook_state_message_key,
            lfs_owned_hooks: p.hooks.lfs_owned,
            foreign_hooks: p.hooks.foreign,
            total_hooks: p.hooks.total.min(u32::MAX as usize) as u32,
            hooks_dir: p.hooks_dir,
            hooks_path_override: p.hooks_path_override,
            force_available,
        }
    }
}

/// The scope half of a plan request: `all: true`, or an explicit path list.
///
/// A DTO rather than a re-export of [`domain::Scope`] for the same reason the
/// other request types are: the wire shape may gain a field (a `ref` scope,
/// say) without moving a type the domain uses to *decide*, and the boundary has
/// to be able to reject a malformed path before anything reaches git. An empty
/// path list stays representable on purpose — [`domain::PlanReason::EmptyScope`]
/// exists to refuse it politely, whereas a serde default of `All` would
/// silently promote a forgotten selection into a repository-wide transfer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LfsScopeDto {
    /// `true` ⇒ every LFS-tracked path; `false` ⇒ exactly [`Self::paths`].
    pub all: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
}

impl LfsScopeDto {
    /// Resolve into the domain scope, rejecting a path the listing could not
    /// have produced. [`crate::domain::ids::RepoPath::new`] normalises
    /// separators and refuses `..`, so a crafted selection cannot address a
    /// file outside the repository.
    pub fn to_domain(&self) -> Result<domain::Scope, crate::api::ApiError> {
        if self.all {
            return Ok(domain::Scope::All);
        }
        let mut paths = Vec::with_capacity(self.paths.len());
        for path in &self.paths {
            paths.push(
                crate::domain::ids::RepoPath::new(path)
                    .map_err(|_| crate::api::ApiError::invalid_path(path.clone()))?,
            );
        }
        Ok(domain::Scope::Paths(paths))
    }
}

/// Delivery evidence after one LFS run, answering what the exit code cannot.
///
/// [`LfsRunOutcomeDto`] reports what git-lfs *said*; this reports what the
/// object cache now *shows*, re-read after the child exited. The split is not
/// belt-and-braces: a measured `git lfs fetch --all` exits 0 having moved
/// nothing (`.tmp/laneC/lfs-probe/logs/s119` — rc 0, one `Fetching reference`
/// line), and `Partial` is printed only by the push family, so a download that
/// quietly did nothing would otherwise reach the user as a success to act on.
///
/// Three states rather than a bool because the middle case is real: when the
/// cache walk failed or stopped at [`domain::LFS_CACHE_SCAN_MAX_ENTRIES`] the
/// re-read proves nothing, and reading "nothing is missing" out of an unreadable
/// cache is the same lie as reading it out of rc 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum LfsDeliveryDto {
    /// Every object the plan named is now in the local cache.
    AllPresent,
    /// The cache was readable and at least one planned object is provably not
    /// in it — the honest "it did not work".
    Incomplete,
    /// The cache could not be read, so delivery is unverifiable. Never collapsed
    /// into [`Self::AllPresent`].
    Unverifiable,
}

/// A run plus what the engine can prove about it afterwards.
///
/// The three counts are carried separately rather than as one boolean because
/// the plan the panel saw is capped for display ([`domain::MAX_PLAN_PATHS`])
/// while the spawn may address more; "all objects arrived" has to be able to
/// show *how many* it means. The counts are bounded by the number of objects a
/// repository can hold, so 2^53 is unreachable for the same physical reason the
/// byte fields in this file give.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LfsRunReportDto {
    pub outcome: LfsRunOutcomeDto,
    pub delivery: LfsDeliveryDto,
    #[specta(type = f64)]
    pub checked: u64,
    #[specta(type = f64)]
    pub present: u64,
    #[specta(type = f64)]
    pub missing: u64,
    /// A dry run never transfers, so there is nothing to have delivered;
    /// `delivery` is then [`LfsDeliveryDto::Unverifiable`] and this flag is what
    /// stops the panel from rendering a preview as a failure.
    pub dry_run: bool,
    /// The run may have rewritten working-tree files, so the caller must adopt this
    /// snapshot before showing change rows. Present exactly when the session
    /// invalidated its own cache — a non-dry **pull** whose child exited with
    /// something to report — and absent otherwise. The asymmetry is the one on
    /// [`crate::app::session::RepoSession::run_lfs_plan`]'s invalidation rule: a
    /// fetch moved only cache objects, which no change row describes, and a hard
    /// pull *failure* means the object never arrived, so the checkout step never
    /// ran and the working tree is what it was.
    ///
    /// The fresh snapshot travels here rather than a `needs_refresh: bool` because
    /// the engine computed it anyway: a flag would make the panel pay for a second
    /// status walk to learn what this answer already knows (the 100k-file status
    /// bench prices that walk at ~289 ms), and a bool is also the weaker claim —
    /// it says "something may have changed" where this says "here is what it is
    /// now". `Option` rather than unconditional for the fetch case: a snapshot on
    /// a fetch-only answer would invite the renderer to treat unchanged rows as
    /// evidence that the transfer did something to the working tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<crate::api::Snapshot>,
}

impl From<domain::DeliveryVerdict> for LfsDeliveryDto {
    fn from(v: domain::DeliveryVerdict) -> Self {
        match v {
            domain::DeliveryVerdict::AllPresent => Self::AllPresent,
            domain::DeliveryVerdict::Incomplete => Self::Incomplete,
            domain::DeliveryVerdict::Unverifiable => Self::Unverifiable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_delivery_verdicts_survive_the_wire_one_to_one() {
        // Three states, no collapse: the whole reason `Unverifiable` exists is
        // that an unreadable cache must not render as "all arrived", so the
        // mapping is pinned arm by arm rather than trusting `Copy`.
        assert_eq!(
            LfsDeliveryDto::from(domain::DeliveryVerdict::AllPresent),
            LfsDeliveryDto::AllPresent
        );
        assert_eq!(
            LfsDeliveryDto::from(domain::DeliveryVerdict::Incomplete),
            LfsDeliveryDto::Incomplete
        );
        assert_eq!(
            LfsDeliveryDto::from(domain::DeliveryVerdict::Unverifiable),
            LfsDeliveryDto::Unverifiable
        );
    }

    #[test]
    fn a_status_page_only_claims_more_rows_exist_when_it_is_full() {
        let gate = LfsGateDto::from(domain::Gate {
            availability: domain::LfsAvailability::Present(domain::MEASURED_LFS_VERSION),
            initialised: domain::Initialised::Yes,
        });
        let mut dto = LfsStatusDto {
            gate,
            paths: Vec::new(),
            truncated: domain::status_page_truncated(0),
        };
        assert!(!dto.truncated);
        dto.truncated = domain::status_page_truncated(domain::LFS_STATUS_PAGE_MAX_PATHS);
        assert!(dto.truncated);
        // The flag is a property of the row page only: the plan DTO carries its
        // own `truncated` for its own cap, so the two must not be conflated.
        let json = serde_json::to_string(&dto).unwrap();
        assert!(json.contains("\"truncated\":true"));
        assert!(json.contains("\"paths\":[]"));
    }

    #[test]
    fn install_preview_offers_force_only_over_foreign_hooks() {
        // The `--force` rule is a wire-level invariant, not UI policy: an
        // install with nothing of the user's in the way must not present an
        // option whose only effect is to overwrite.
        let preview = probe::InstallPreview {
            availability: domain::LfsAvailability::Present(domain::MEASURED_LFS_VERSION),
            filters: probe::LocalFilterState::Absent,
            hooks: probe::HooksInventory::from_hooks(Vec::<(String, String)>::new()),
            hooks_dir: ".git/hooks".into(),
            hooks_path_override: false,
        };
        let dto: LfsInstallPreviewDto = preview.into();
        assert!(!dto.force_available);
        assert_eq!(dto.hook_state, HookStateDto::None);
        assert_eq!(dto.hook_state_message_key, "lfs.hooks.none");
        assert_eq!(dto.filters_message_key, "lfs.filters.absent");

        let with_foreign = probe::InstallPreview {
            availability: domain::LfsAvailability::Present(domain::MEASURED_LFS_VERSION),
            filters: probe::LocalFilterState::Complete,
            hooks: probe::HooksInventory {
                lfs_owned: Vec::new(),
                foreign: vec!["pre-push".into()],
                total: 1,
            },
            hooks_dir: ".git/hooks".into(),
            hooks_path_override: false,
        };
        let dto: LfsInstallPreviewDto = with_foreign.into();
        assert!(dto.force_available);
        assert_eq!(dto.hook_state, HookStateDto::Foreign);
        assert_eq!(dto.hook_state_message_key, "lfs.hooks.foreign");
    }

    #[test]
    fn scope_dto_keeps_empty_selection_distinguishable_from_all() {
        // `{ "all": false }` must not become `All`: the domain refuses it as
        // `EmptyScope`, and defaulting it to "everything" is the exact widening
        // this boundary exists to prevent.
        let empty: LfsScopeDto = serde_json::from_str(r#"{"all":false}"#).unwrap();
        assert_eq!(empty.to_domain().unwrap(), domain::Scope::Paths(vec![]));
        let all: LfsScopeDto = serde_json::from_str(r#"{"all":true}"#).unwrap();
        assert_eq!(all.to_domain().unwrap(), domain::Scope::All);
        let bad = LfsScopeDto {
            all: false,
            paths: vec!["../escape".into()],
        };
        assert_eq!(bad.to_domain().unwrap_err().code, "router.invalid_path");
    }

    #[test]
    fn availability_wire_shape_is_camel_case_tagged() {
        let dto: LfsAvailabilityDto = domain::LfsAvailability::VersionTooOld(domain::LfsVersion {
            major: 2,
            minor: 9,
            patch: 0,
        })
        .into();
        let json = serde_json::to_string(&dto).unwrap();
        assert!(json.contains("\"type\":\"versionTooOld\""), "{json}");
        assert!(
            json.contains("\"messageKey\":\"lfs.version_too_old\""),
            "{json}"
        );
        assert!(json.contains("\"minor\":9"), "{json}");
    }

    #[test]
    fn outcome_partial_is_its_own_tag_and_round_trips() {
        // The one invariant the task brief demands at the wire level:
        // "some transferred" cannot serialise into anything `complete` could
        // produce.
        let outcome = domain::LfsRunOutcome::Partial {
            missing: vec![domain::MissingObject {
                path: "big.bin".into(),
                oid: "e8bdbb1f54e11d58e9ff49ce7f7e1b4b3874327609f7b858fe5817cdba4aaecf".into(),
            }],
            transferred_hint: Some(domain::ProgressHint { done: 3, total: 4 }),
        };
        let dto: LfsRunOutcomeDto = outcome.into();
        let json = serde_json::to_string(&dto).unwrap();
        assert!(json.contains("\"type\":\"partial\""), "{json}");
        assert!(!json.contains("complete"), "{json}");
        let back: LfsRunOutcomeDto = serde_json::from_str(&json).unwrap();
        assert_eq!(back, dto);
    }

    #[test]
    fn gate_dto_never_sends_contradicted_blocked_pairs() {
        // `blocked` and its key are filled from the same domain verdict.
        let gate = domain::Gate {
            availability: domain::LfsAvailability::Present(domain::MEASURED_LFS_VERSION),
            initialised: domain::Initialised::No,
        };
        let dto: LfsGateDto = gate.into();
        assert_eq!(dto.blocked, Some(LfsBlockCauseDto::NotInitialised));
        assert_eq!(
            dto.blocked_message_key.as_deref(),
            Some("lfs.not_initialised")
        );
        let json = serde_json::to_string(&dto).unwrap();
        assert!(json.contains("\"blocked\":\"notInitialised\""), "{json}");
    }

    #[test]
    fn plan_decision_omits_absent_optionals_and_keeps_keys_out_of_ui_hands() {
        let decision = domain::PlanDecision {
            allowed: false,
            plan: None,
            reason: domain::PlanReason::EmptyScope,
            degraded_to_pointer_only: false,
            truncated: false,
            entries: Vec::new(),
            planned: Vec::new(),
            bytes_at_stake: 0,
        };
        let dto: LfsPlanDecisionDto = decision.into();
        let json = serde_json::to_string(&dto).unwrap();
        assert!(!json.contains("\"plan\""), "None must be omitted: {json}");
        assert!(
            json.contains("\"reasonMessageKey\":\"lfs.plan.empty_scope\""),
            "{json}"
        );
    }
}
