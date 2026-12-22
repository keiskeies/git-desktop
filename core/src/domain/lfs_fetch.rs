//! LFS fetch/push *decision* layer (DESIGN.md 4.6, 4.10; degrade rule DESIGN.md 2.10.4;
//! open question Q4/D50).
//!
//! This module answers two questions and nothing else:
//!
//! 1. **May we transfer LFS objects at all, and in which mode?**
//!    ([`Gate`], [`LfsAvailability`], [`decide_fetch`], [`decide_pull`],
//!    [`decide_push`]).
//! 2. **Given the data we already have, what exactly would a transfer move?**
//!    ([`PlanDecision`], [`LfsPlan`], [`PlanEntry`]) — and when a run has
//!    happened, **what really happened** ([`classify_run`],
//!    [`LfsRunOutcome`]).
//!
//! It is a pure decision module: std only, no adapters, no `ApiError`, and —
//! per D40 — no user-facing sentences; every outcome carries a `message_key`
//! the UI localises (same contract as `checkout::BlockReason::message_key` and
//! `errorscan::Recovery`). It *decides from data*; it never runs git. The
//! sibling rule that makes this possible is DESIGN.md 2.10.4: when LFS is not
//! usable the client degrades to **pointer-only** mode instead of failing —
//! that degrade is a value here ([`PlanDecision::degraded_to_pointer_only`]),
//! not an error.
//!
//! Q4/D50 note: DESIGN.md 9 still leaves "do we ever spawn `git lfs pull` /
//! `git lfs push` or speak the batch API directly" undecided. This module is
//! deliberately spawn-agnostic: plans describe *what* to move; whoever owns
//! the spawn (the `GitSync` adapter the main agent wires) decides *how*.
//!
//! ## Measured oracle
//!
//! Every parser here is anchored to output captured from git 2.56.0.windows.2
//! + git-lfs/3.8.0 in probe repos under `.tmp/laneC/lfs-probe/` (logs are
//!   `<id>.out` / `<id>.err`, one line per case in `rc.log`). Cited log ids
//!   inline below; the unit tests embed the captured bytes verbatim.
//!
//! ## Two measured facts that shape the whole API
//!
//! * **`rc 0` does not mean "objects transferred".** `git lfs pull` in a
//!   repository where LFS filters are not installed exits **0** and says on
//!   stdout "Skipping object checkout, Git LFS is not installed for this
//!   repository." (`logs/s118` — rc recorded in `logs/rc.log`), and
//!   `git lfs fetch` in the same state exits 0 with only "Fetching reference
//!   refs/heads/main" on stderr and no object traffic at all
//!   (`logs/s119`). Conversely `git lfs push --all` with one local object
//!   missing exits **2** *after uploading 3 of 4 objects* (`logs2/q05`).
//!   Therefore exit codes are classified together with anchored output lines
//!   ([`classify_run`]) — and a caller can only ever observe
//!   [`LfsRunOutcome::Complete`] when neither a failure anchor nor a
//!   partial-upload anchor matched. "Some objects moved" is
//!   [`LfsRunOutcome::Partial`], a different variant; there is no boolean that
//!   conflates them.
//! * **git-lfs's own "downloaded" marker is not ground truth about the
//!   object cache.** With the cache object deleted but the worktree file still
//!   materialised, `git lfs ls-files` still printed `*`
//!   (`logs2/q47`+`logs2/q46`, verified against `find F/.git/lfs/objects` —
//!   the directory listing disagrees) and `ls-files -j` still reported
//!   `"downloaded": false` flipping only by luck (`logs3/r41` vs `logs4/t04`).
//!   Hence this module never parses that marker: cache truth comes from the
//!   adapter-listed object directory joined with
//!   [`lfs::Pointer::local_object_path`] ([`LocalCache`]), and worktree truth
//!   from [`lfs::scan`] over the file bytes.
#![allow(clippy::unnecessary_wraps)] // decision constructors keep one shape

use crate::domain::ids::RepoPath;
use crate::domain::lfs::{self, PointerScan};
use std::collections::BTreeSet;

// ---------------------------------------------------------------------------
// Availability
// ---------------------------------------------------------------------------

/// Newest-major/minor of the git-lfs releases whose behaviour this module has
/// actually measured (see the oracle note in the module doc). `parse` accepts
/// anything newer (forward-compatible: `at_least` keeps comparing numerically)
/// but anything below `MIN_LFS_VERSION` is refused rather than guessed at.
pub const MEASURED_LFS_VERSION: LfsVersion = LfsVersion {
    major: 3,
    minor: 8,
    patch: 0,
};

/// Floor for *object transfer* operations. Rationale, stated honestly:
///
/// * Every output shape parsed below was measured on git-lfs 3.8.0 only; the
///   probe suite cannot reach older binaries offline, so any floor below what
///   we measured is a *policy* choice, not a measurement. 3.0.0 is the line
///   whose published changelog (3.0.0, "fsck checks that files which should
///   be pointers are" / "keep all the blobSizeCutoff checks consistent")
///   fixes exactly the pointer-detection inconsistencies that
///   [`crate::domain::lfs::scan`] mirrors; before 3.0 we refuse to promise the
///   two agree.
/// * Being below the floor is **not fatal** — it triggers the same
///   pointer-only degrade as a missing binary (DESIGN.md 2.10.4), so the worst
///   case a real user hits is a disabled transfer button with an explanation,
///   never a wrong transfer.
///
/// The floor is documented rather than implied so raising it later is a
/// visible decision, not a silent drift.
pub const MIN_LFS_VERSION: LfsVersion = LfsVersion {
    major: 3,
    minor: 0,
    patch: 0,
};

/// Parsed `git-lfs/x.y.z` release. [`LfsVersion::parse`] only accepts the
/// measured `git-lfs/` anchor at the start of a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LfsVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl LfsVersion {
    /// Parse the *first* version-shaped line. Measured happy shape
    /// (`logs/s117.out:1`, first line of `git lfs env`; identical prefix in
    /// `git lfs version` output):
    /// `git-lfs/3.8.0 (GitHub; windows amd64; go 1.27.0; git aece9221)`
    /// — so: line starts with `git-lfs/`, then `major.minor.patch` digits;
    /// everything from the first non-digit after the patch (rc suffix, the
    /// ` (` tail) is ignored. Leading blank lines are skipped because
    /// `git lfs env` on some platforms prints them; text before the anchor
    /// disqualifies the line (a repo file containing the string must not
    /// parse).
    pub fn parse(line: &str) -> Option<LfsVersion> {
        let rest = line.trim_start().strip_prefix("git-lfs/")?;
        let (major, rest) = take_digits(rest)?;
        let rest = rest.strip_prefix('.')?;
        let (minor, rest) = take_digits(rest)?;
        let rest = rest.strip_prefix('.')?;
        let (patch, _) = take_digits(rest)?;
        Some(LfsVersion {
            major,
            minor,
            patch,
        })
    }

    /// First parsable line in a multi-line output (`git lfs env` puts the
    /// version first — `logs/s117.out:1`; `git lfs version` is single-line —
    /// `logs/s116.out` shape). Returns `None` for the binary-missing shape,
    /// whose stderr (`git: 'lfs' is not a git command.`, `logs/e00.err`)
    /// carries no version.
    pub fn parse_output(output: &str) -> Option<LfsVersion> {
        output.lines().find_map(Self::parse)
    }

    pub const fn at_least(&self, other: LfsVersion) -> bool {
        match (self.major > other.major, self.major < other.major) {
            (true, _) => true,
            (false, true) => false,
            (false, false) => match (self.minor > other.minor, self.minor < other.minor) {
                (true, _) => true,
                (false, true) => false,
                (false, false) => self.patch >= other.patch,
            },
        }
    }
}

fn take_digits(s: &str) -> Option<(u32, &str)> {
    // `find` returns None when the whole remainder is digits (a bare
    // `git-lfs/3.8.0` line) — that still parses; only *zero* digits fail.
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    if end == 0 {
        return None;
    }
    s[..end].parse().ok().map(|v| (v, &s[end..]))
}

/// Is the git-lfs binary present and new enough? Sourced from
/// `GitCapabilitiesDto.lfs_version` (api/mod.rs:47) *after* parsing through
/// [`LfsVersion::parse`] — the raw string is never trusted shape-wise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LfsAvailability {
    Present(LfsVersion),
    /// `git lfs …` answered `git: 'lfs' is not a git command.` (rc 1) —
    /// measured `logs/e00.err`, `logs/e01.err`, `logs3/r63.err`.
    BinaryMissing,
    /// Present but below [`MIN_LFS_VERSION`] — kept as an explicit arm so the
    /// UI can offer "upgrade git-lfs" instead of the generic install prompt.
    VersionTooOld(LfsVersion),
    /// The `git lfs version` call succeeded but no line parsed
    /// ([`LfsVersion::parse_output`] returned `None`). Kept separate from
    /// [`Self::BinaryMissing`] on purpose: a vendor wrapper or a decorated
    /// banner that exits 0 would otherwise be reported as "git-lfs is not
    /// installed", sending the user to reinstall a dependency that is present.
    /// Carries the trimmed raw banner for `ApiError.context` only — never
    /// rendered as body text (DESIGN 4.12: keys to the UI, raw bytes to the
    /// detail drawer). Produced by
    /// [`crate::domain::lfs_probe::availability_of`].
    Unrecognised(String),
}

impl LfsAvailability {
    pub fn message_key(&self) -> &'static str {
        match self {
            LfsAvailability::Present(_) => "lfs.available",
            LfsAvailability::BinaryMissing => "lfs.binary_missing",
            LfsAvailability::VersionTooOld(_) => "lfs.version_too_old",
            LfsAvailability::Unrecognised(_) => "lfs.version_unreadable",
        }
    }

    pub fn version(&self) -> Option<LfsVersion> {
        match self {
            LfsAvailability::Present(v) | LfsAvailability::VersionTooOld(v) => Some(*v),
            LfsAvailability::BinaryMissing | LfsAvailability::Unrecognised(_) => None,
        }
    }
}

/// The repository-side "is this repo set up" answer, with an explicit third
/// state. Sourced from `git lfs env` without running any transfer: the config
/// dump ends with `git config filter.lfs.process = ` followed by the quoted
/// value — `"git-lfs filter-process"` when configured (`logs/s20.out:32`) vs
/// `""` in a fresh clone (`logs/s117.out:32`).
///
/// A bool would force the caller that could not read `git lfs env` to pick a
/// side, and both sides are user-visible lies. `false` tells the user their
/// repository "is not set up for Git LFS" when all that happened is that a probe
/// failed; `true` lets a transfer run in a repository that may genuinely be
/// uninitialised, where — measured, D88 — `git add` commits the real bytes in
/// silence and the resulting commit cannot be repaired by clicking. `Unknown`
/// blocks the transfer *and* says why, which is the only option that is neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Initialised {
    Yes,
    No,
    /// `git lfs env` did not run, or printed no
    /// `git config filter.lfs.process` line — the exact `None` that
    /// [`env_reports_initialised`] returns for that case.
    Unknown,
}

impl Initialised {
    /// Copy key for the state itself, as opposed to [`BlockCause`]'s key which
    /// explains a *block*. `unknown` has its own key because the actionable
    /// advice differs from `no`'s: one is "retry / check the installation", the
    /// other is "run the setup".
    pub fn message_key(self) -> &'static str {
        match self {
            Initialised::Yes => "lfs.initialised.yes",
            Initialised::No => "lfs.initialised.no",
            Initialised::Unknown => "lfs.initialised.unknown",
        }
    }
}

/// The repository-side half of the gate: are LFS *filters installed in this
/// repo*? See [`Initialised`] for why the answer is not a bool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gate {
    pub availability: LfsAvailability,
    /// *Measured:* a fresh clone of an LFS repo has the filters absent, and every
    /// `pull`/`checkout` there refuses with "Git LFS is not installed" while
    /// `fetch` silently no-ops (`logs/s118`, `logs2/q20`, `logs/s119`);
    /// `git lfs install --local` answers "Updated Git hooks.\nGit LFS
    /// initialized." (`logs/s05.out`).
    pub initialised: Initialised,
}

/// Why transfers are blocked, mapped 1:1 onto a message key. Each variant
/// degrades the session to pointer-only mode (DESIGN.md 2.10.4) rather than
/// erroring the repository view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockCause {
    BinaryMissing,
    VersionTooOld,
    /// The binary answered but its version could not be read, so the floor
    /// cannot be checked. Blocks transfers: an unverified git-lfs may lack the
    /// `filter-process` shape this lane relies on, and the failure mode of
    /// guessing "new enough" is a silently half-transferred repository.
    VersionUnreadable,
    NotInitialised,
    /// The initialisation state could not be read ([`Initialised::Unknown`]).
    /// Separate from [`Self::NotInitialised`] because the two sentences send the
    /// user to different fixes, and because reporting "not set up" on a read
    /// failure is the false confession DESIGN 2.7 refuses.
    StateUnknown,
}

impl BlockCause {
    pub fn message_key(self) -> &'static str {
        match self {
            BlockCause::BinaryMissing => "lfs.binary_missing",
            BlockCause::VersionTooOld => "lfs.version_too_old",
            BlockCause::VersionUnreadable => "lfs.version_unreadable",
            BlockCause::NotInitialised => "lfs.not_initialised",
            BlockCause::StateUnknown => "lfs.state_unknown",
        }
    }
}

impl Gate {
    /// `Some` = every transfer decision must refuse (and degrade). Checked in
    /// severity order: a missing binary outranks a stale one outranks an
    /// unreadable version outranks the repository-side state. Within the
    /// repository side, `Unknown` outranks `No`: if we cannot tell whether the
    /// filters exist, "could not read" is the honest headline rather than a
    /// setup offer the repository may not need.
    pub fn blocked(&self) -> Option<BlockCause> {
        match &self.availability {
            LfsAvailability::BinaryMissing => Some(BlockCause::BinaryMissing),
            LfsAvailability::VersionTooOld(_) => Some(BlockCause::VersionTooOld),
            LfsAvailability::Unrecognised(_) => Some(BlockCause::VersionUnreadable),
            LfsAvailability::Present(_) => match self.initialised {
                Initialised::Yes => None,
                Initialised::No => Some(BlockCause::NotInitialised),
                Initialised::Unknown => Some(BlockCause::StateUnknown),
            },
        }
    }
}

/// Parse the `filter.lfs.process` verdict out of `git lfs env` output.
/// Returns `None` when no such line exists (older/newer env layouts we have
/// not measured) — callers must treat `None` as "unknown", not "false".
pub fn env_reports_initialised(env_output: &str) -> Option<bool> {
    // Measured tail shape (`logs/s20.out:32`, `logs/s117.out:32`): the line
    // literally starts `git config filter.lfs.process = ` inside the
    // `git config` dump; anchoring on the full prefix keeps a *repository
    // file* containing the phrase out of the verdict.
    let rest = env_output
        .lines()
        .find_map(|l| l.strip_prefix("git config filter.lfs.process = "))?;
    match rest
        .trim_end()
        .trim_start_matches('"')
        .trim_end_matches('"')
    {
        "" => Some(false),
        _ => Some(true),
    }
}

// ---------------------------------------------------------------------------
// Object cache
// ---------------------------------------------------------------------------

/// The set of LFS object ids physically present under
/// `.git/lfs/objects/{xx}/{yy}/{oid}` (spec sharding, mirrored by
/// [`lfs::Pointer::local_object_path`]). Built by the adapter from a
/// *directory listing*; never from `git lfs ls-files`' marker, which the
/// module doc explains we do not trust (`logs2/q46`+`logs2/q47` vs the
/// matching `find` output captured alongside).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalCache {
    oids: BTreeSet<String>,
}

impl LocalCache {
    /// Accepts repo-relative object paths in either separator style
    /// (`.git/lfs/objects/4d/7a/4d7a…`, absolute or gitdir-relative — only
    /// the final component is inspected). Components that are not 64-char
    /// lower-case hex (temp files, `incoming/` leftovers from interrupted
    /// downloads) are skipped — an interrupted download must not read as
    /// cached.
    pub fn from_object_paths<I, S>(paths: I) -> LocalCache
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut cache = LocalCache::default();
        for p in paths {
            let name = p
                .as_ref()
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if is_hex_oid(&name) {
                cache.oids.insert(name);
            }
        }
        cache
    }

    /// Lookup against the lower-case index, admitting one re-spelling on a miss.
    ///
    /// Which callers can actually reach the miss is worth naming, because the
    /// two readings a *plan* is built from cannot: a scanned pointer's oid is
    /// lower-case by construction ([`crate::domain::lfs::OidProblem::NotLowercaseHex64`]
    /// rejects `OID SHA256:` upper case as malformed, `domain/lfs.rs:759`) and a
    /// listing oid only enters a gauge after [`is_hex_oid`] admits it, which also
    /// rejects upper case. What *can* arrive in either spelling is an oid that
    /// came back over the wire — [`LfsPlan::PushObjectIds`] oids round-trip
    /// through the UI, and a delivery check that re-spells them must not answer
    /// "not cached" for bytes that are on disk. The git-lfs storage layout is
    /// lower-case (measured: `LocalMediaDir=…\.git\lfs\objects`, object at
    /// `<dir>/<2>/<2>/<64>`), so that is what gets indexed and this is the one
    /// place the difference is absorbed.
    ///
    /// Rejected rather than attempted: normalising inside [`Self::from_object_paths`]
    /// alone would leave the index lower-case and this lookup exact, which is the
    /// same asymmetry that makes a wire-spelled oid look absent.
    pub fn has(&self, oid: &str) -> bool {
        if self.oids.contains(oid) {
            return true;
        }
        let lowered = oid.to_ascii_lowercase();
        lowered != oid && self.oids.contains(&lowered)
    }

    pub fn len(&self) -> usize {
        self.oids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.oids.is_empty()
    }
}

pub fn is_hex_oid(s: &str) -> bool {
    s.len() == lfs::POINTER_OID_HEX_LEN
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// ---------------------------------------------------------------------------
// Path-scoped transfers: what git-lfs's `--include` can actually address
// ---------------------------------------------------------------------------

/// Whether one repository path can be handed to `git lfs <verb> --include=<p>`
/// and be guaranteed to mean *that path and nothing else*.
///
/// This check exists because the include list is **not** a path list. Measured
/// 2026-12-10 against git-lfs/3.8.0 in `.tmp/m33-lfsprobe/`, every case run with
/// its own command echoed into the log (`logs/m9-include.txt`, `### CMD:` lines;
/// the earlier `p2/p3/p6/p7/p8` captures recorded output only, which is how their
/// labels drifted, so `m9-include.txt` is the citation of record). Each "matched
/// nothing" was checked against `lfs ls-files` of the same repository, so an
/// empty answer is never a misread of an empty tree:
///
/// * a comma **separates list items** — `--include=c,ma/a,b.bin` (a real file
///   whose directory and name both contain commas) matched **nothing**, while
///   `--include=tiny.bin,b2.bin` matched **both** files. So a comma does not
///   merely misfire, it re-interprets the value as other paths.
/// * `[` is a **character class** — `only[open/a.txt` and `br[k]/x?.bin` each
///   matched nothing when spelled literally, and `--include=a[b].bin` matched
///   the file `ab.bin` (`logs/m13-glob.txt`), so a bracket pair does not merely
///   misfire, it selects a *different* file.
/// * `?` is a **single-character glob**. This one needed a second, plumbing-only
///   measurement (`logs/m13-glob.txt`, `logs/m13b-literal.txt`) because the m9
///   run could not prove it: Windows refuses to *create* a file named with `?`
///   (`touch 'lit?.txt'` fails) and so does git's own index on Windows
///   (`update-index --cacheinfo` → `error: Invalid path 'lit?x.bin'`), so every
///   m9 "fixture" for this bullet was really U+F037, and a pattern spelling an
///   ASCII `?` then failed for the boring reason that no such path exists.
///   Through plumbing — pointer blobs committed by oid with the paths never
///   checked out, `core.protectNTFS=false` to stand in for a repository
///   authored on a system that allows the name — the answer is unambiguous:
///   the tracked path `axq.bin` **was** matched by `--include=a?q.bin`.
/// * `*` is a **multi-character glob that crosses `/`**, which is why it is in
///   the deny list and not merely a footnote. Measured with the same plumbing:
///   the tracked name `a*b.bin` was matched by `--include=a*b.bin` **and also**
///   by `ab.bin` and `a]b.bin`, and `lit?x.bin` by `--include=lit?x.bin`
///   **and also** by the decoy `lit2x.bin`. A star therefore never only
///   under-selects, it *over-selects* — and, exactly like the comma case below,
///   it exits **0**, so the panel would report
///   [`LfsRunOutcome::Complete`] after moving objects nobody asked for.
///   `--include=only*` matched `only[open/a.txt` (m9), so the crossing is not
///   an artefact of the flat probe layout.
/// * `\` **never matches a literal backslash**. A tracked path named
///   `back\slash.bin` matched nothing spelled as `back\slash.bin`, nothing
///   spelled as `back\\slash.bin`, and was matched by `back?slash.bin` and
///   `back*slash.bin` (`logs/m13b-literal.txt`, `logs/m13c-escape.txt`) — so the
///   matcher treats `\` as a pattern metacharacter with no spelling that
///   reproduces the byte. Same story for `*` in a name: the tracked `a*b.bin`
///   was matched by `a*b.bin` and by `a?b.bin` but not by `a\*b.bin`.
///   Backslash is excluded from the deny list anyway, see
///   [`LFS_INCLUDE_UNADDRESSABLE_CHARS`] — a refusal cannot offer a rename that
///   works, because for this character none exists.
/// * a repeated `-I` **overwrites** rather than accumulates — `-I b2.bin
///   -I tiny.bin` matched only `tiny.bin`. The list must go as a single
///   `--include=<joined>` argument.
/// * spaces, quotes, non-ASCII, `]`, `{`, `}` and a leading `!` are **safe** —
///   `sp dir/中 文 'q'.bin`, `br]k/y{1}.bin` and `!bang.bin` each matched
///   exactly themselves. The leading `!` is called out because `.gitignore`
///   taught everyone to expect negation here; git-lfs's include list has none.
///
/// Which is why the rule is a *deny list* of the four characters measurement
/// showed to change meaning, rather than an allow list of "boring" names: an
/// allow list would refuse every CJK filename for no evidence at all — and the
/// CJK case is measured *safe*, so refusing it would be a plain regression. The
/// files most likely to be LFS objects are exactly the ones with names no ASCII
/// allow list imagined.
///
/// Nor is "let the user type a wildcard instead" a way out, which matters
/// because it is the obvious workaround to offer. It partly works, which is the
/// problem: `--include=only*` did reach `only[open/a.txt`, but `--include=c,ma*`
/// and `--include=br[k*` reached nothing, and a star that does match also
/// matches neighbours (`lit?x.bin` above). A pattern field would therefore be
/// right often enough to look trustworthy and wrong in a direction the user
/// cannot see. The scope this client sends is always a list of paths read back
/// from git-lfs's own listing, never a pattern a human typed, so the only scope
/// that provably covers these files is "everything" ([`Scope::All`], which
/// spawns `--all` and carries no path list at all) — and the copy must say that
/// rather than advise "pick the folder instead".
///
/// The refusal matters because the alternative is silently wrong, and worse than
/// "nothing happened". A comma-bearing name inside a mixed selection splits into
/// junk patterns *and keeps the rest of the list*, measured:
/// `--include=c,ma/plain.bin,b2.bin` transferred **only** `b2.bin` and exited
/// **0**. So the run reports [`LfsRunOutcome::Complete`] after a **partial**
/// transfer — the panel would say "done" while the file the user actually
/// selected is still a pointer. A glob-bearing name fails the same quiet way and
/// in the opposite direction: `--include=lit?x.bin` matched the decoy `lit2x.bin`
/// as well and also exited **0**, so the panel would say "done" having also
/// transferred a file the user never selected. Hence
/// [`PlanReason::UnaddressableScope`] refuses the *scope*, before any of it can
/// move.
pub fn include_addressable(path: &RepoPath) -> bool {
    !path.as_str().contains(['[', '?', '*', ','])
}

/// The first path in `paths` that git-lfs's include list cannot address, if any.
///
/// Returns the path itself, not just a boolean: the task centre's detail line
/// has to name the file the user selected, and "your selection contains a
/// comma somewhere" is not actionable when the repository has forty of them.
/// First rather than all because the message points at one offender and the
/// panel lists the selection anyway; a caller wanting every offender can filter
/// with [`include_addressable`] itself.
pub fn first_unaddressable_path(paths: &[RepoPath]) -> Option<&RepoPath> {
    paths.iter().find(|p| !include_addressable(p))
}

/// Join a path list into the single value `--include=` expects.
///
/// The separator is `,` because that is the only spelling that carries more
/// than one path: [`first_unaddressable_path`] has already ruled out the
/// characters that the list would re-parse, so a plain join is exact — no
/// quoting language, no escape character, and nothing for a future caller to
/// get wrong. Empty input yields an empty string; the caller is expected to have
/// refused it ([`PlanReason::EmptyScope`]) because an empty include means
/// "everything" to git-lfs.
pub fn join_include_list(paths: &[RepoPath]) -> String {
    // Written as a push loop rather than `Vec::join` so the separator stays a
    // `char` — the same spelling as [`LFS_INCLUDE_UNADDRESSABLE_CHARS`], which
    // is what a caller needs when it explains the refusal.
    let mut joined = String::new();
    for (i, path) in paths.iter().enumerate() {
        if i > 0 {
            joined.push(LFS_INCLUDE_SEPARATOR);
        }
        joined.push_str(path.as_str());
    }
    joined
}

/// The separator git-lfs splits an `--include` value on — see
/// [`include_addressable`], whose first bullet is the measurement.
pub const LFS_INCLUDE_SEPARATOR: char = ',';

/// Which characters an include value cannot contain, for the sentence that
/// refuses it. Exposed so the copy names the real constraint instead of a
/// generic "invalid path": the user needs to know the file name is the problem,
/// not the file.
///
/// Four, and only four, because each is measured to change the meaning of the
/// value ([`include_addressable`] carries the captures). The ordering is the
/// order the copy reads best in, not a priority: none of them is "worse" than
/// the others, they fail in different directions.
///
/// `\` is deliberately **absent** even though it changes meaning too — measured,
/// `back\slash.bin` is a tracked path that no `--include` spelling reaches, not
/// even `back\\slash.bin` ([`include_addressable`]'s backslash bullet). So
/// naming it here would promise the user that renaming the file fixes
/// something, when for that one character nothing they can rename it *to*
/// matters either; a refusal that cannot be acted on is noise. It is also
/// excluded because on Windows a `\` inside a repository path is the separator
/// [`crate::domain::ids::RepoPath::from_git_output`] normalises away, so it
/// would refuse a path shape that cannot actually occur.
pub const LFS_INCLUDE_UNADDRESSABLE_CHARS: [char; 4] = ['[', '?', '*', ','];

// ---------------------------------------------------------------------------
// Spawning a plan: the argv, built where it can be unit-tested
// ---------------------------------------------------------------------------

/// A plan the adapter layer cannot spawn as given.
///
/// Carries no error code and no sentence: [`Self::message_key`] plus
/// [`Self::value`] are the two halves the panel needs, and the caller maps them
/// onto a code the way `submodule::SubmoduleRequestError::code` does. The point
/// of the type is that the refusal happens *before* argv exists, so a plan the
/// user approved can never reach git in a mutated shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpawnError {
    /// `dry_run` was asked for a subcommand git-lfs has no dry run for.
    /// Measured: `git lfs pull --dry-run` exits **127** with
    /// `Error: unknown flag: --dry-run` (`p5-pulldry`), and `git lfs install`
    /// answers the same way. A preview must come from readings, not from this.
    NoDryRun { verb: LfsVerb },
    /// A `--object-id` push was asked for with no oids. Measured: `git lfs push
    /// --dry-run --object-id origin` exits **1** with `At least one object ID
    /// must be supplied with --object-id` (`m9-push.txt`). Beyond the usage
    /// error, a push whose oid list is empty is a plan that says "upload these
    /// specific objects" while naming none, which is never what a caller meant.
    EmptyOidList,
    /// The path list of a fetch/pull reached the spawn still containing a
    /// character the include list re-parses. Normally the decision layer
    /// refuses first ([`PlanReason::UnaddressableScope`]); this arm exists
    /// because the adapter must not *assume* it was consulted — every other
    /// caller of [`lfs_argv`] (a future CLI, a test) has to be refused too.
    UnaddressablePath { path: String },
    /// A push named no remote. Measured (`m9-push.txt`): `push --dry-run --all`
    /// with no positional exits **2** with `Specify a remote and a remote branch
    /// name`, and a *named* but unknown remote exits **2** with
    /// `Invalid remote name "nonexistent-remote": invalid remote name:
    /// "D:\…\repo\nonexistent-remote"` — the engine's own words for resolving the
    /// positional as a **path**, which is the hazard this arm and
    /// [`crate::ports::GitLfs::validate_remote`] exist to keep out of argv.
    MissingRemote,
}

impl SpawnError {
    pub fn message_key(&self) -> &'static str {
        match self {
            SpawnError::NoDryRun { .. } => "lfs.spawn.no_dry_run",
            SpawnError::EmptyOidList => "lfs.spawn.empty_oid_list",
            SpawnError::UnaddressablePath { .. } => "lfs.plan.unaddressable_scope",
            SpawnError::MissingRemote => "lfs.spawn.missing_remote",
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            // Every arm here is "this request cannot be built", which is exactly
            // what E_INVALID_ARGS means; none of them is a repository or network
            // problem, so none of them should invite the user to fix the remote.
            SpawnError::NoDryRun { .. }
            | SpawnError::EmptyOidList
            | SpawnError::UnaddressablePath { .. }
            | SpawnError::MissingRemote => crate::ports::E_INVALID_ARGS,
        }
    }

    /// The value the task centre can show next to the sentence.
    pub fn value(&self) -> Option<&str> {
        match self {
            SpawnError::UnaddressablePath { path } => Some(path.as_str()),
            SpawnError::NoDryRun { .. } | SpawnError::EmptyOidList | SpawnError::MissingRemote => {
                None
            }
        }
    }
}

/// Build the argv for one [`LfsPlan`], the `git lfs` part only (the program and
/// the `-c` credential prefix are the adapter's, and stay there).
///
/// This lives beside the plan rather than in `adapters/cli.rs` for the reason
/// the worktree and submodule lanes already document: argv ordering is a
/// decision, so it belongs where unit tests can pin it. The adapter's job is
/// then only to spawn what it is handed, which is what makes `LfsPlan` an
/// honest audit record — there is no code path where an adapter "helpfully"
/// adds a flag and the record still claims to describe the run.
///
/// Measured shapes (git-lfs/3.8.0, `logs/m9-include.txt` / `m9-push.txt` /
/// `m9-dry.txt` in `.tmp/m33-lfsprobe/`, each case recorded with its own command
/// and exit status): `--include=<joined>` (one argument, `=` form); `--all`;
/// `push --dry-run --all <remote>` rc 0; `push --dry-run --object-id <remote>
/// <oid>` rc 0; `fetch --dry-run` exists and prints its plan (rc 0, stdout
/// `3 objects found, done.`), `pull --dry-run` **does not** (127 `unknown flag`)
/// — hence [`SpawnError::NoDryRun`]. Note the asymmetry is per subcommand, not
/// per direction: `fetch` has the flag and `pull` does not, so the flag's
/// position in argv below is only ever `push`/`fetch`, never `pull`.
///
/// The remote is emitted as a positional with **no `--` guard**, deliberately:
/// `git lfs push --dry-run --all -- origin` was measured to work identically
/// (`m9-push.txt`), but `git-lfs`'s own flag parser is a Go `flag.FlagSet` that
/// stops at the first non-flag argument, so a guard that a *future* version stops
/// accepting would surface as a confusing "unknown command --" rather than as the
/// rejection it should be. The remote is validated by the caller before it gets
/// here ([`crate::ports::GitLfs::validate_remote`], whose doc records the
/// remote-resolved-as-path measurement), and a validated name cannot begin with
/// `-`, which is the only thing a guard could have protected against.
pub fn lfs_argv(plan: &LfsPlan, dry_run: bool) -> Result<Vec<String>, SpawnError> {
    let mut argv: Vec<String> = Vec::new();
    match plan {
        LfsPlan::FetchAll => {
            argv.push("fetch".to_string());
            if dry_run {
                argv.push("--dry-run".to_string());
            }
            argv.push("--all".to_string());
        }
        LfsPlan::FetchPaths(paths) => {
            argv.push("fetch".to_string());
            if dry_run {
                argv.push("--dry-run".to_string());
            }
            argv.push(include_flag(paths)?);
        }
        LfsPlan::PullAll => {
            if dry_run {
                return Err(SpawnError::NoDryRun {
                    verb: LfsVerb::Pull,
                });
            }
            argv.push("pull".to_string());
            // `--all` is not passed: `git lfs pull` takes no such flag (its help,
            // captured in `m9-dry.txt`, lists `[options] [<remote>]` and no
            // `--all`), and inventing one to look symmetric with `fetch --all`
            // would be caught by the same 127 that catches `pull --dry-run`.
        }
        LfsPlan::PullPaths(paths) => {
            if dry_run {
                return Err(SpawnError::NoDryRun {
                    verb: LfsVerb::Pull,
                });
            }
            argv.push("pull".to_string());
            argv.push(include_flag(paths)?);
        }
        LfsPlan::PushAll { remote } => {
            if remote.trim().is_empty() {
                return Err(SpawnError::MissingRemote);
            }
            argv.push("push".to_string());
            if dry_run {
                argv.push("--dry-run".to_string());
            }
            argv.push("--all".to_string());
            argv.push(remote.clone());
        }
        LfsPlan::PushObjectIds { remote, oids } => {
            if remote.trim().is_empty() {
                return Err(SpawnError::MissingRemote);
            }
            if oids.is_empty() {
                return Err(SpawnError::EmptyOidList);
            }
            argv.push("push".to_string());
            if dry_run {
                argv.push("--dry-run".to_string());
            }
            argv.push("--object-id".to_string());
            argv.push(remote.clone());
            // `--` is deliberately *not* inserted before the oids: they are
            // already validated 64-hex by the plan's own constructor contract,
            // and a guard here would sit between the flag and its operands,
            // which is where the measured shape (`p4-pushoid`) has none.
            for oid in oids {
                argv.push(oid.clone());
            }
        }
    }
    Ok(argv)
}

/// `--include=<a,b>`, refusing what the list cannot carry.
fn include_flag(paths: &[RepoPath]) -> Result<String, SpawnError> {
    if let Some(bad) = first_unaddressable_path(paths) {
        return Err(SpawnError::UnaddressablePath {
            path: bad.as_str().to_string(),
        });
    }
    Ok(format!("--include={}", join_include_list(paths)))
}

// ---------------------------------------------------------------------------
// Per-path gauges
// ---------------------------------------------------------------------------

/// What the worktree bytes of one LFS-candidate path currently are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorktreeKind {
    /// The file is in the LFS tracked set and its bytes are *not* pointer
    /// shaped ⇒ real content is on disk.
    Materialised,
    /// Bytes parse as a canonical-enough pointer ([`lfs::scan`] verdict
    /// `Pointer`) ⇒ the real content is *not* on disk regardless of what any
    /// tool claims.
    PointerFile,
    /// Bytes are pointer-shaped but malformed (truncated smudge, hand-edited
    /// file). Transfer decisions must not touch these; the pointer card
    /// warning in `domain::lfs` owns the explanation.
    MalformedPointer,
    /// No worktree bytes (deleted, skipped-smudge checkout, `GIT_LFS_SKIP_SMUDGE`).
    Absent,
    /// Neither tracked by LFS nor pointer-shaped: an ordinary file.
    NotLfsTracked,
}

/// Where the object the pointer names lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectLocation {
    Cached,
    NotCached,
    /// Cache listing unavailable (listing failed / not attempted) or the
    /// pointer's identity could not be established. `Unknown` must never be
    /// optimistically folded into `Cached`.
    Unknown,
}

/// Why the configured attributes make git treat one path as an LFS path —
/// the answer of one batch `git check-attr -z filter --stdin` pass, kept as
/// distinct tags because each tag is a different fact with a different fix.
///
/// Basis: probe `.tmp/laneA-attr-1213` (git 2.56.0.windows.2, captured bytes
/// in `out2.bin`, replayed verbatim by the `fold_filter_chunk` tests in
/// `adapters/cli.rs`). The probe pins what each git answer is evidence of:
///
/// - `lfs`        — a rule set the value to lfs, macro-expansion included
///   (`*.macro attr-macro` with `[attr]attr-macro -filter`
///   answers `unset`, so the macro folds in that same pass —
///   nothing here re-implements `.gitattributes` matching).
/// - `unset`      — a rule explicitly removed the attribute (`*.neg -filter`,
///   and a child `.gitattributes` beating a parent rule:
///   `sub/: *.bin -filter` over `*.bin filter=lfs`).
/// - `unspecified`— no attribute rule covers the path; also the answer inside
///   an initialised repo with no `.gitattributes` at all
///   (DESIGN.md 5.2 note (a): it answers `unspecified`, never
///   errors), and rc stays 0 for untracked/absent paths.
/// - `not_lfs`    — a rule set `filter` to something that names no git-lfs
///   driver: git's bare-set marker `set` (`*.raw filter`) or a
///   literal value like `true`. git will not run git-lfs on
///   these paths; this is the one tag *not* printed by git and
///   the only classification this module adds, because "some
///   other driver" and "no driver" are both answers to
///   "why/why-not LFS" while `unknown` below is the absence of
///   an answer.
///
/// The remainder the engine adds, so that "the engine could not ask" and "no
/// rule covers this path" are never the same tag — the same honesty rule
/// [`ObjectLocation::Unknown`] enforces for the cache:
///
/// - `unknown`    — attribution could not be resolved: the check-attr spawn
///   failed, the path went unanswered, or the answer is not
///   one of git's observed values (a future git answer is not
///   quietly folded into the nearest-looking tag).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FilterAttribution {
    /// A resolved attribute rule names the git-lfs filter for this path.
    Lfs,
    /// A resolved rule names `filter`, but as a value that is not the git-lfs
    /// driver — see [`classify_filter_value`] for the measured value set.
    NotLfs,
    /// A rule explicitly removed `filter` (`-filter`), here or in a nearer
    /// `.gitattributes` — the exclusion is itself a decision worth its own
    /// tag next to [`Self::Unspecified`].
    Unset,
    /// No attribute rule covers the path.
    Unspecified,
    /// Attribution is unavailable — unanswered, unclassifiable, or the
    /// resolution itself failed. Never merged into [`Self::Unspecified`].
    Unknown,
}

/// Map one `git check-attr` answer for the `filter` attribute onto a
/// [`FilterAttribution`]. The value is byte-exact what git printed: probe
/// `.tmp/laneA-attr-1213/out2.bin` captured `lfs` / `unset` / `unspecified` /
/// `set`, and the git attribute machinery additionally answers literal
/// string values verbatim (`filter=driver` → `driver`). The values below are
/// the whole set that provably does *not* name the git-lfs driver:
///
/// - `set` is git's marker for "attribute on, no value" (bare `filter` in a
///   `.gitattributes`) — no driver named, so no git-lfs.
/// - `true` / `false` are what `filter=true` style rules answer; git looks
///   for a filter *named* `true`/`false`, which does not exist.
///
/// Everything else — including any future git value — stays
/// [`FilterAttribution::Unknown`] rather than being guessed toward the
/// nearest tag; an unrecognised answer means "we do not know", not "no".
pub fn classify_filter_value(value: &str) -> FilterAttribution {
    match value {
        "lfs" => FilterAttribution::Lfs,
        "unset" => FilterAttribution::Unset,
        "unspecified" => FilterAttribution::Unspecified,
        "set" | "true" | "false" => FilterAttribution::NotLfs,
        _ => FilterAttribution::Unknown,
    }
}

/// Join one path's attribute answer with its bytes/listing verdict — the only
/// sanctioned place the two meet, so the pane and every gate read one verdict
/// instead of re-deriving a conjunction each. `None` means "the two sources
/// refuse to agree", and is never a quiet no.
///
/// - `Some(true)` — the rule names git-lfs and nothing contradicts it. A
///   materialised file under that rule is just its smudged form; an absent
///   one (deleted, or a new untracked candidate) is still what git-lfs will
///   run on. `PointerFile` bytes *corroborate* the rule;
///   [`WorktreeKind::MalformedPointer`] under an lfs rule is the same path
///   broken, not a different path.
/// - `Some(false)` — the rule denies git-lfs (no rule, an exclusion, or
///   another driver) and the gauge's own kind word denies it too:
///   [`WorktreeKind::NotLfsTracked`], whose definition already embeds "not in
///   the LFS tracked set AND not pointer-shaped". Both evidence sources
///   agreeing is what licenses the no.
/// - `None` — every other pairing, because it is a live contradiction this
///   lane must show rather than settle:
///   - rule `lfs` + kind `NotLfsTracked`: the measured `git lfs ls-files`
///     silent-omission asymmetry (probe repo D, `logs/s130`+`logs/s133` —
///     the listing omits paths whose committed blob is not a pointer), the
///     rule says yes, the gauge's kind word says no;
///   - negative rule + `Materialised`: that kind embeds "in the LFS tracked
///     set", so the listing still claims LFS machinery;
///   - negative rule + `PointerFile`/`MalformedPointer`: pointer bytes under
///     no (or an excluding) rule — [`WorktreeKind::MalformedPointer`]'s
///     "trust the bytes, report the contradiction" posture;
///   - negative rule + `Absent`: `Absent` conflates tracked-deleted (listing
///     still claims the object) and never-known paths, and the gauge cannot
///     tell them apart, so it refuses.
///   - [`FilterAttribution::Unknown`] always — unavailable attribution never
///     becomes a verdict in either direction.
pub fn tracked_by_lfs(gauge: &PathGauge) -> Option<bool> {
    match (gauge.attribution, gauge.kind) {
        (FilterAttribution::Lfs, WorktreeKind::NotLfsTracked) => None,
        (FilterAttribution::Lfs, _) => Some(true),
        (
            FilterAttribution::NotLfs | FilterAttribution::Unset | FilterAttribution::Unspecified,
            WorktreeKind::NotLfsTracked,
        ) => Some(false),
        _ => None,
    }
}

/// One path, one verdict. Produced by [`gauge_path`] from data the adapter
/// already has or can cheaply read; the module never opens files itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathGauge {
    pub path: RepoPath,
    pub kind: WorktreeKind,
    pub object: ObjectLocation,
    /// Why git treats this path as LFS — see [`FilterAttribution`]. The
    /// engine's only non-guessing answer to "is this really an LFS path":
    /// derived from the repository's own attribute resolution, never from a
    /// filename pattern or content sniffing.
    pub attribution: FilterAttribution,
    /// oid + declared size when they could be established (from a scanned
    /// pointer, or from the tracked-listing oid for [`WorktreeKind::Absent`]
    /// paths). `None` for non-LFS paths.
    pub object_id: Option<ObjectRef>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectRef {
    pub oid: String,
    /// Declared size in bytes; `None` when the pointer bytes were absent and
    /// only the listing oid is known (`ls-files` plain output carries no
    /// machine size; the `-s` suffix is display text — `logs2/q48` shows
    /// `(700 B)` human-rounded, so we refuse to parse it as truth).
    pub size: Option<u64>,
}

/// Classify one path.
///
/// * `worktree` — file bytes or `None` if absent. [`lfs::scan`] decides the
///   pointer/materialised split (same cutoff/anchors as the diff renderer,
///   so the two can never disagree).
/// * `tracked` — the path appears in `git lfs ls-files` (plain or `-l`).
///   Note the measured asymmetry: `ls-files` *silently omits* paths whose
///   committed blob is not a pointer even when the attribute matches
///   (probe repo D, `logs/s130`+`logs/s133`), so `tracked=false` +
///   pointer-shaped bytes is possible and still means `PointerFile` — bytes
///   outrank the listing, never the reverse.
/// * `tracked_oid` — the full oid from `ls-files -l` for this path, used to
///   locate the object when the worktree bytes are absent.
/// * `attribution` — the path's attribute answer, folded by the caller from
///   the batch `GitLfs::filter_attribution` map through
///   [`classify_filter_value`]; a path the pass could not answer arrives as
///   [`FilterAttribution::Unknown`] and stays exactly that. The attribute
///   word rides alongside the bytes/listing verdict — it never rewrites
///   `kind` (bytes outrank listings, the ledger's rule) — and the two meet
///   only in [`tracked_by_lfs`].
pub fn gauge_path(
    path: RepoPath,
    worktree: Option<&[u8]>,
    tracked: bool,
    tracked_oid: Option<&str>,
    cache: Option<&LocalCache>,
    attribution: FilterAttribution,
) -> PathGauge {
    let locate = |oid: &str| match cache {
        None => ObjectLocation::Unknown,
        Some(c) if c.has(oid) => ObjectLocation::Cached,
        Some(_) => ObjectLocation::NotCached,
    };
    match worktree.map(lfs::scan) {
        Some(PointerScan::Pointer(p)) => {
            let object = locate(&p.oid);
            PathGauge {
                path,
                kind: WorktreeKind::PointerFile,
                object,
                attribution,
                object_id: Some(ObjectRef {
                    oid: p.oid.clone(),
                    size: Some(p.size),
                }),
            }
        }
        Some(PointerScan::Malformed(_)) => PathGauge {
            path,
            kind: WorktreeKind::MalformedPointer,
            object: ObjectLocation::Unknown,
            attribution,
            object_id: None,
        },
        Some(PointerScan::NotAPointer) if tracked => {
            // Real bytes on disk. The object may still be missing from the
            // cache — that only matters for *push* — so report the listing
            // oid's location when known.
            let (object, object_id) = match tracked_oid.filter(|o| is_hex_oid(o)) {
                Some(oid) => (locate(oid), Some(oid.to_string())),
                None => (ObjectLocation::Unknown, None),
            };
            PathGauge {
                path,
                kind: WorktreeKind::Materialised,
                object,
                attribution,
                object_id: object_id.map(|oid| ObjectRef { oid, size: None }),
            }
        }
        Some(PointerScan::NotAPointer) => PathGauge {
            path,
            kind: WorktreeKind::NotLfsTracked,
            object: ObjectLocation::Unknown,
            attribution,
            object_id: None,
        },
        None => {
            // Absent from the worktree: still an LFS path if the listing says
            // so; the object location decides whether restoring costs a
            // transfer.
            if tracked {
                match tracked_oid.filter(|o| is_hex_oid(o)) {
                    Some(oid) => PathGauge {
                        path,
                        kind: WorktreeKind::Absent,
                        object: locate(oid),
                        attribution,
                        object_id: Some(ObjectRef {
                            oid: oid.to_string(),
                            size: None,
                        }),
                    },
                    None => PathGauge {
                        path,
                        kind: WorktreeKind::Absent,
                        object: ObjectLocation::Unknown,
                        attribution,
                        object_id: None,
                    },
                }
            } else {
                PathGauge {
                    path,
                    kind: WorktreeKind::Absent,
                    object: ObjectLocation::Unknown,
                    attribution,
                    object_id: None,
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Plans
// ---------------------------------------------------------------------------

/// Cap on the per-path list a plan carries. Same basis and number as
/// `checkout::MAX_BLOCKED_PATHS` (`core/src/domain/checkout.rs:23`, rationale
/// at :150 — the list is rendered in a fixed-height dialog and capped so the
/// IPC payload stays bounded); one number across the app means one truncation
/// story in the UI. Exceeding it sets [`PlanDecision::truncated`] and shortens
/// only `entries`: the plan and the numbers are computed from the whole
/// selection first, because for a path-scoped push the plan *is* a reduction
/// over the entries (their oids), and for a download it is `NeedsTransfer`
/// across them that decides whether a transfer exists at all.
///
/// `truncated` is deliberately **not** a [`PlanReason`] arm and carries no
/// `message_key`: the reason answers "why this plan" and truncation is
/// orthogonal to it (a `Ready` plan can be truncated and so can a `Blocked`
/// one), so folding them together would make a plan that is both ready and
/// truncated have to pick a lie. The notice is therefore the UI's own tail
/// copy, stated alongside the list it qualifies — same posture as
/// `ConflictClassDto` (`api/advanced.rs`), where the engine ships structure
/// and the UI owns the words.
pub const MAX_PLAN_PATHS: usize = 100;

/// Entries a caller may ask [`crate::ports::GitLfs::cache_object_paths`] to
/// read from git-lfs's object directory in one go.
///
/// This is a *policy ceiling, stated as one*, and it lives here rather than in
/// the adapter because the consequence of hitting it is a domain fact:
/// `truncated` reaches [`ObjectLocation::Unknown`] (see the field doc), which
/// removes a re-download offer rather than authorising one. A cap that degrades
/// to "less useful" may be a judgement call; a cap that degrades to "wrong"
/// could not be.
///
/// The number is not read off a measurement because nothing measurable fixes
/// it: the legitimate size of an object cache is "however many LFS objects this
/// repository can reference", and git-lfs's own layout (measured 2026-12-10:
/// `<dir>/<oid[..2]>/<oid[2..4]>/<oid>`, so at most 256 shard directories per
/// level) bounds the *shape* of the tree, never its fill. What the number does
/// price is the walk of a pathological `LocalMediaDir` — a hand-edited
/// `lfs.tempdir` aimed at a large directory tree — and it sits four orders of
/// magnitude above anything the probes in `.tmp/m33-lfsprobe` produced, so no
/// ordinary repository is affected. 65 536 objects is also 256 objects per
/// shard directory across a whole shard level: a repository holding more local
/// LFS media than that has a cache measured in gigabytes, where this scan is
/// not the slow part of opening it anyway.
pub const LFS_CACHE_SCAN_MAX_ENTRIES: usize = 65_536;

/// Paths per [`crate::ports::GitLfs::worktree_heads`] call when the session
/// reads a status.
///
/// This is **not** a cap on how many paths a status read may cover — the row
/// set is deliberately uncapped (see the module note on the status payload) and
/// the session walks it in chunks, so no path is ever dropped or misreported
/// because a list was long. It bounds *transient memory*: the port returns one
/// `Vec<u8>` per path and the whole vector is alive at once, and each entry is
/// at most [`crate::domain::lfs::POINTER_SCAN_CUTOFF`] bytes because that is
/// where the adapter stops reading. 4 096 × 1 024 B = 4 MiB, which is the same
/// "one order of magnitude below the 150 MB idle-RSS row of DESIGN.md 3"
/// posture that prices `ORDER_WALK_ROW_BUDGET` (`app/mod.rs`) — a per-call
/// working set must stay small next to the budget it is charged against,
/// otherwise one read of one repository can consume the row by itself.
///
/// The chunk boundary is free in time, and that is why chunking rather than
/// capping is the honest fix here. [`worktree_heads`] is pure filesystem
/// reads — no process spawn, unlike every other LFS reading — and the per-path
/// cost was measured at 0.0133–0.0170 ms (`.tmp/m35-headcost/m35-headcost.log`,
/// n = 1 000 and n = 5 000), so a chunk costs 55–70 ms against the ≈441.6 ms
/// spawn floor of the same status read. Cutting the row list instead would have
/// to be justified by a cost that does not exist: the row loop is about 15% of
/// one status read, so any time-based cap on it would be a number with a fake
/// derivation.
pub const LFS_HEAD_READ_CHUNK_MAX_PATHS: usize = 4_096;

/// Which transfer the caller wants. Mirrors the four spawn shapes the adapter
/// lane can produce; all were probed with a local plain-path remote
/// (`file:///`-style URL, local transport) except where a doc note says the
/// success shape could not be produced offline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LfsPlan {
    /// `git lfs fetch --all` — download objects, no worktree change.
    /// Measured: success exits 0 printing only `Fetching reference refs/heads/<b>`
    /// on stderr (`logs/s119`); NOT proof objects moved (module doc).
    FetchAll,
    /// `git lfs fetch -I <paths>` (`-I/--include` measured via pull, `logs3/r42`).
    FetchPaths(Vec<RepoPath>),
    /// `git lfs pull` — fetch + smudge. Measured success: rc 0, **both
    /// streams empty** (`logs3/r42` after `pull -I`), so no output line may be
    /// required for success.
    PullAll,
    /// `git lfs pull -I <paths>` (`logs3/r42`, rc 0 silent).
    PullPaths(Vec<RepoPath>),
    /// `git lfs push --all <remote>`. Measured partial failure: rc 2 after
    /// uploading 3/4 (`logs2/q05`, `logs/s96`); full-success against the local
    /// remote also rc 0 (`logs3/r17`+`logs3/r19` upload progress lines).
    PushAll { remote: String },
    /// `git lfs push --object-id <remote> <oid>…` — the precise push used when
    /// the caller resolved oids itself (e.g. from [`lfs::scan`] of staged
    /// blobs). Measured failure shape: rc 2, stderr line starting
    /// `Unable to stat local media path:` (`logs2/q07.err`, `logs3/r50.err`).
    /// Measured success with all objects present was **not** captured offline;
    /// classification of its success relies on the universal "rc 0 with no
    /// anchor" rule, not on a measured success fixture.
    PushObjectIds { remote: String, oids: Vec<String> },
}

/// Why a decision looks the way it does — carried on every `PlanDecision`,
/// ready for `message_key`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanReason {
    /// Plan is executable as shown.
    Ready,
    /// Gate blocked transfers; pointer-only degrade in effect (DESIGN.md 2.10.4).
    Blocked(BlockCause),
    /// Nothing to move: every selected path is already satisfied.
    NothingToDo,
    /// The caller asked for an explicit path list that is empty — refusing is
    /// safer than silently promoting to `All`.
    EmptyScope,
    /// Every selected path was malformed-pointer or non-LFS; nothing left.
    NoEligiblePaths,
    /// The explicit path list contains a file name git-lfs's `--include` cannot
    /// address — see [`include_addressable`] for the measurement. Refusing is
    /// the only honest option: the spawn would exit **0** while transferring
    /// other files (a comma) or nothing at all (a `[`/`?` glob), so
    /// [`classify_run`] would call it [`LfsRunOutcome::Complete`].
    ///
    /// Carries the offending path because the rule is engine knowledge: if the
    /// UI had to point at the file it would need its own copy of the deny list,
    /// and two copies of a measurement drift. Interpolated as `{{context}}`.
    ///
    /// Deliberately not folded into [`PlanReason::EmptyScope`]: that one is a
    /// benign "you selected nothing", this one is "your selection is valid but
    /// this tool cannot express it", and the advice differs — and the advice is
    /// only "transfer everything", because [`include_addressable`] measures that
    /// a folder-prefix spelling fails for these same names.
    UnaddressableScope { path: String },
    /// A path-scoped push had a file to upload whose object id we do not know,
    /// so the precise `push --object-id` list could not be built.
    ///
    /// Refusing is a deliberate non-widening: the only other plan shape that
    /// would move those bytes is `push --all`, which uploads every object the
    /// repository can reach to a shared remote — an effect the user did not ask
    /// for and cannot undo. [`PlanReason::UnaddressableScope`] refuses for a
    /// naming reason; this one refuses for an *evidence* reason, which is why it
    /// has its own key rather than sharing that sentence.
    UnresolvedPushOids,
}

impl PlanReason {
    pub fn message_key(&self) -> &'static str {
        match self {
            PlanReason::Ready => "lfs.plan.ready",
            PlanReason::Blocked(cause) => cause.message_key(),
            PlanReason::NothingToDo => "lfs.plan.nothing_to_do",
            PlanReason::EmptyScope => "lfs.plan.empty_scope",
            PlanReason::NoEligiblePaths => "lfs.plan.no_eligible_paths",
            PlanReason::UnaddressableScope { .. } => "lfs.plan.unaddressable_scope",
            PlanReason::UnresolvedPushOids => "lfs.plan.push_oids_unresolved",
        }
    }
}

/// What one path would contribute to the plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryAction {
    /// Object must cross the wire (down for fetch/pull, up for push).
    NeedsTransfer,
    /// Object already local (fetch/pull) — `pull` may still smudge, no bytes
    /// move.
    TransferNotNeeded,
    /// Worktree already has real content (fetch/pull scope) — nothing to do.
    ContentPresentSkip,
    /// Ordinary non-LFS file selected by the caller; ignored by LFS transfer.
    NotLfsTracked,
    /// Malformed pointer bytes; transfers must not touch them.
    BlockedMalformedPointer,
    /// Push direction: the committed pointer's object is *missing locally* —
    /// pushing now would reproduce the measured `Git LFS upload failed:
    /// (missing)` rejection (`logs/s96`), so the actionable advice is
    /// "fetch first". This is an entry action rather than a hard block: the
    /// rest of the push may proceed with `--all`.
    PushBlockedMissingCache,
}

impl EntryAction {
    pub fn message_key(self) -> &'static str {
        match self {
            EntryAction::NeedsTransfer => "lfs.entry.needs_transfer",
            EntryAction::TransferNotNeeded => "lfs.entry.transfer_not_needed",
            EntryAction::ContentPresentSkip => "lfs.entry.content_present",
            EntryAction::NotLfsTracked => "lfs.entry.not_lfs_tracked",
            EntryAction::BlockedMalformedPointer => "lfs.entry.malformed_pointer",
            EntryAction::PushBlockedMissingCache => "lfs.entry.missing_local_object",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanEntry {
    pub path: RepoPath,
    pub kind: WorktreeKind,
    pub object: ObjectLocation,
    pub object_id: Option<ObjectRef>,
    pub action: EntryAction,
}

/// The full answer to one decision call. `allowed` is the only field a
/// transfer gate may read; everything else is display/telemetry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanDecision {
    pub allowed: bool,
    /// `Some` ⇔ `allowed`.
    pub plan: Option<LfsPlan>,
    pub reason: PlanReason,
    /// DESIGN.md 2.10.4: transfers are off, the repository view keeps working on
    /// pointers alone. True whenever `Blocked`.
    pub degraded_to_pointer_only: bool,
    /// More eligible paths than [`MAX_PLAN_PATHS`]; `entries` then holds the
    /// sorted-first `MAX_PLAN_PATHS`. The cap is applied to the *list only*, after
    /// `plan`, `reason` and `bytes_at_stake` were computed from the whole
    /// selection — so a 150-path selection is never decided as if it were 100.
    pub truncated: bool,
    pub entries: Vec<PlanEntry>,
    /// The deduplicated objects this decision intends to move, **uncapped**.
    ///
    /// Separated from [`Self::entries`] because that list is shortened to
    /// [`MAX_PLAN_PATHS`] for display while the spawn may address more, and the
    /// post-run check in [`crate::ports::GitLfs::cache_object_paths`] has to count
    /// the same objects the child was told to move — a delivery report built from
    /// the capped list would silently certify the first 100 of 150 files as the
    /// whole job.
    ///
    /// Empty whenever `allowed` is false (nothing spawns), and empty for
    /// [`LfsPlan::PushAll`] in particular: git-lfs chooses that object set from the
    /// remote's own state, which this crate never contacts, so enumerating one
    /// from the worktree would be a guess presented as a plan.
    pub planned: Vec<String>,
    /// Sum of declared sizes of the objects that would move. Exact only for
    /// paths whose pointer bytes were scanned; absent-path entries contribute
    /// 0 (their size is unknown — see [`ObjectRef::size`]).
    ///
    /// `0` whenever `allowed` is false: this is the number the transfer control
    /// quotes ("about 1.2 GB will be downloaded"), and a refused decision has no
    /// transfer to quote. The `entries` keep describing the files, so the panel
    /// can still explain *why* nothing will move.
    pub bytes_at_stake: u64,
}

/// Scope half of a decision: everything LFS-tracked, or this explicit list
/// (dedup + sort happens here so plans are deterministic).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    All,
    Paths(Vec<RepoPath>),
}

/// Decide a *download* (`fetch` = objects only, `pull` = objects + smudge).
/// `pull == false` skips `ContentPresentSkip` short-circuits only in
/// classification order — behaviour is identical because a materialised path
/// never needs bytes either way; the flag exists so callers pass the verb
/// they intend to spawn and telemetry says the same word.
pub fn decide_fetch(gate: &Gate, gauges: &[PathGauge], scope: &Scope, pull: bool) -> PlanDecision {
    cap_display(decide_fetch_raw(gate, gauges, scope, pull))
}

/// The display cap, applied once, after every quantity has been reduced from the
/// full selection. Kept out of [`select`] so that nothing which feeds a plan can
/// read a truncated list.
fn cap_display(mut d: PlanDecision) -> PlanDecision {
    if d.truncated {
        d.entries.truncate(MAX_PLAN_PATHS);
    }
    d
}

fn decide_fetch_raw(gate: &Gate, gauges: &[PathGauge], scope: &Scope, pull: bool) -> PlanDecision {
    if let Some(cause) = gate.blocked() {
        return PlanDecision {
            allowed: false,
            plan: None,
            reason: PlanReason::Blocked(cause),
            degraded_to_pointer_only: true,
            truncated: false,
            entries: Vec::new(),
            planned: Vec::new(),
            bytes_at_stake: 0,
        };
    }
    let selected = select(gauges, scope);
    let mut entries: Vec<PlanEntry> = Vec::new();
    let mut bytes_at_stake = 0u64;
    for g in &selected.all {
        let action = match g.kind {
            WorktreeKind::PointerFile | WorktreeKind::Absent => match g.object {
                ObjectLocation::Cached => EntryAction::TransferNotNeeded,
                // Unknown counts as NotCached: refusing to fetch on an
                // unknown cache listing would silently strand the file.
                ObjectLocation::NotCached | ObjectLocation::Unknown => {
                    // Saturating, not `+=`: the sizes come from pointer bytes in
                    // the worktree, which is repository data rather than
                    // engine-computed arithmetic. A malformed-but-parsable
                    // `size: 18446744073709551615` must not panic a decision the
                    // user is only previewing.
                    bytes_at_stake = bytes_at_stake
                        .saturating_add(g.object_id.as_ref().and_then(|o| o.size).unwrap_or(0));
                    EntryAction::NeedsTransfer
                }
            },
            WorktreeKind::Materialised => EntryAction::ContentPresentSkip,
            WorktreeKind::MalformedPointer => EntryAction::BlockedMalformedPointer,
            WorktreeKind::NotLfsTracked => EntryAction::NotLfsTracked,
        };
        entries.push(plan_entry(g, action));
    }
    let needs = entries
        .iter()
        .any(|e| e.action == EntryAction::NeedsTransfer);
    finish_download(gate, &selected, entries, pull, needs, bytes_at_stake)
}

fn finish_download(
    _gate: &Gate,
    selected: &Selected,
    entries: Vec<PlanEntry>,
    pull: bool,
    needs: bool,
    bytes_at_stake: u64,
) -> PlanDecision {
    if !needs {
        let reason = match &selected.scope {
            Scope::Paths(p) if p.is_empty() => PlanReason::EmptyScope,
            _ if entries.iter().all(|e| {
                matches!(
                    e.action,
                    EntryAction::NotLfsTracked | EntryAction::BlockedMalformedPointer
                )
            }) && !entries.is_empty() =>
            {
                PlanReason::NoEligiblePaths
            }
            _ => PlanReason::NothingToDo,
        };
        return PlanDecision {
            allowed: false,
            plan: None,
            reason,
            degraded_to_pointer_only: false,
            truncated: selected.truncated,
            entries,
            planned: Vec::new(),
            bytes_at_stake: 0,
        };
    }
    // A path-scoped download cannot be built at all when one selected name uses
    // a character the include list re-parses. Checked against the *scope* list
    // rather than the entries, because the spawn passes the scope list verbatim:
    // one comma-path elsewhere in the selection corrupts the transfer of the
    // paths that were perfectly addressable. Dropping the offender is not an
    // option — the dialog just showed the user that exact file being transferred.
    if let Some(bad) = match &selected.scope {
        Scope::Paths(list) => first_unaddressable_path(list),
        _ => None,
    } {
        return PlanDecision {
            allowed: false,
            plan: None,
            reason: PlanReason::UnaddressableScope {
                path: bad.as_str().to_string(),
            },
            degraded_to_pointer_only: false,
            truncated: selected.truncated,
            entries,
            planned: Vec::new(),
            // 0, not the bytes the entries describe: the field is what the
            // transfer button promises, and a refusal has no button — same
            // invariant as `Blocked`, `EmptyScope` and `NothingToDo` above.
            bytes_at_stake: 0,
        };
    }
    let plan = match &selected.scope {
        Scope::All if pull => LfsPlan::PullAll,
        Scope::All => LfsPlan::FetchAll,
        Scope::Paths(p) if pull => LfsPlan::PullPaths(p.clone()),
        Scope::Paths(p) => LfsPlan::FetchPaths(p.clone()),
    };
    // `planned` is filled here, from the entries as they stand *before*
    // [`cap_display`] runs — which is why the field exists on the struct rather
    // than as a helper the session calls: called after the cap it would quietly
    // under-count every transfer over `MAX_PLAN_PATHS`.
    let planned = planned_set(Some(&plan), &entries);
    PlanDecision {
        allowed: true,
        plan: Some(plan),
        reason: PlanReason::Ready,
        degraded_to_pointer_only: false,
        truncated: selected.truncated,
        entries,
        planned,
        bytes_at_stake,
    }
}

/// Convenience aliases so callers cannot invert the `pull` flag by accident.
pub fn decide_fetch_all_or_paths(gate: &Gate, gauges: &[PathGauge], scope: &Scope) -> PlanDecision {
    decide_fetch(gate, gauges, scope, false)
}

pub fn decide_pull(gate: &Gate, gauges: &[PathGauge], scope: &Scope) -> PlanDecision {
    decide_fetch(gate, gauges, scope, true)
}

/// Decide an *upload*. `remote` is the git remote name (git-lfs resolves the
/// LFS endpoint from it; endpoint resolution is adapter work).
pub fn decide_push(
    gate: &Gate,
    gauges: &[PathGauge],
    scope: &Scope,
    remote: String,
) -> PlanDecision {
    cap_display(decide_push_raw(gate, gauges, scope, remote))
}

fn decide_push_raw(
    gate: &Gate,
    gauges: &[PathGauge],
    scope: &Scope,
    remote: String,
) -> PlanDecision {
    if let Some(cause) = gate.blocked() {
        return PlanDecision {
            allowed: false,
            plan: None,
            reason: PlanReason::Blocked(cause),
            degraded_to_pointer_only: true,
            truncated: false,
            entries: Vec::new(),
            planned: Vec::new(),
            bytes_at_stake: 0,
        };
    }
    let selected = select(gauges, scope);
    let mut entries = Vec::new();
    let mut bytes_at_stake = 0u64;
    let mut needs = false;
    for g in &selected.all {
        let action = match g.kind {
            // Real content that is not cached yet must be uploaded (clean
            // filter turns it into a pointer on commit; by push time the
            // object exists). `Unknown` cache listings count as missing for
            // candidates: worst case git-lfs says "nothing to do" (measured
            // silent rc 0, `logs2/q21` push --dry-run nothing-to-do shape).
            WorktreeKind::Materialised => match g.object {
                ObjectLocation::NotCached | ObjectLocation::Unknown => {
                    needs = true;
                    EntryAction::NeedsTransfer
                }
                ObjectLocation::Cached => EntryAction::TransferNotNeeded,
            },
            // Pointer on disk: the object should already be in the cache
            // (it was, at commit time). Missing cache here is exactly the
            // measured rejected-push precondition (`logs/s96`).
            WorktreeKind::PointerFile => match g.object {
                ObjectLocation::NotCached => EntryAction::PushBlockedMissingCache,
                ObjectLocation::Cached | ObjectLocation::Unknown => {
                    needs = true;
                    EntryAction::NeedsTransfer
                }
            },
            WorktreeKind::Absent | WorktreeKind::NotLfsTracked => EntryAction::NotLfsTracked,
            WorktreeKind::MalformedPointer => EntryAction::BlockedMalformedPointer,
        };
        if action == EntryAction::NeedsTransfer {
            bytes_at_stake = bytes_at_stake
                .saturating_add(g.object_id.as_ref().and_then(|o| o.size).unwrap_or(0));
        }
        entries.push(plan_entry(g, action));
    }
    if !needs {
        let reason = match &selected.scope {
            Scope::Paths(p) if p.is_empty() => PlanReason::EmptyScope,
            _ => PlanReason::NothingToDo,
        };
        return PlanDecision {
            allowed: false,
            plan: None,
            reason,
            degraded_to_pointer_only: false,
            truncated: selected.truncated,
            entries,
            planned: Vec::new(),
            bytes_at_stake: 0,
        };
    }
    // A path-scoped push must name *those* objects. Falling back to `--all`
    // would upload every object the repository can reach — visible to everyone
    // the remote is shared with, and not something the user can take back — so
    // an unresolvable oid refuses instead of widening. `--all` stays the plan
    // for `Scope::All`, which is the scope where "everything" is what was asked.
    let plan = match &selected.scope {
        Scope::All => Some(LfsPlan::PushAll { remote }),
        Scope::Paths(_) => {
            // Two paths may point at the *same* object — measured, three files
            // in `.tmp/m33-lfsprobe/repo` share one oid — so the dedup below is
            // normal, not a sign of loss. The refusal condition is therefore
            // "some path that needs uploading has no oid at all", not
            // "distinct oids < paths".
            let needing: Vec<&PlanEntry> = entries
                .iter()
                .filter(|e| e.action == EntryAction::NeedsTransfer)
                .collect();
            let oids_known = needing.iter().filter(|e| e.object_id.is_some()).count();
            let mut oids: Vec<String> = needing
                .iter()
                .filter_map(|e| e.object_id.as_ref().map(|o| o.oid.clone()))
                .collect();
            oids.sort();
            oids.dedup();
            if oids_known == needing.len() && !needing.is_empty() {
                Some(LfsPlan::PushObjectIds { remote, oids })
            } else {
                None
            }
        }
    };
    let allowed = plan.is_some();
    let reason = if allowed {
        PlanReason::Ready
    } else {
        PlanReason::UnresolvedPushOids
    };
    let planned = planned_set(plan.as_ref(), &entries);
    PlanDecision {
        allowed,
        plan,
        reason,
        degraded_to_pointer_only: false,
        truncated: selected.truncated,
        entries,
        planned,
        // A refusal promises nothing: `bytes_at_stake` is the number the panel
        // shows next to "will transfer", and a refused plan transfers zero even
        // though the entries still describe files that would have moved.
        bytes_at_stake: if allowed { bytes_at_stake } else { 0 },
    }
}

struct Selected {
    all: Vec<PathGauge>,
    truncated: bool,
    scope: Scope,
}

fn select(gauges: &[PathGauge], scope: &Scope) -> Selected {
    let chosen: Vec<PathGauge> = match scope {
        Scope::All => gauges.to_vec(),
        Scope::Paths(list) => {
            let wanted: BTreeSet<&str> = list.iter().map(|p| p.as_str()).collect();
            gauges
                .iter()
                .filter(|g| wanted.contains(g.path.as_str()))
                .cloned()
                .collect()
        }
    };
    let mut chosen = chosen;
    chosen.sort_by(|a, b| a.path.as_str().cmp(b.path.as_str()));
    // The cap is recorded, never applied here. Every quantity a plan depends on
    // — whether anything needs transferring at all, the bytes quoted for it, the
    // push oid set — is computed from `all` by the callers, and a list cut before
    // those reductions turns "the last 50 of 150 selected files" into a decision
    // about files the user never selected. See [`cap_display`] for where the cap
    // does belong.
    let truncated = chosen.len() > MAX_PLAN_PATHS;
    let scope = match scope {
        // Carry the *deduped* path list into the plan so the spawned argv is
        // deterministic and free of repeats.
        Scope::Paths(list) => {
            let mut seen = BTreeSet::new();
            Scope::Paths(
                list.iter()
                    .filter(|p| seen.insert(p.as_str().to_string()))
                    .cloned()
                    .collect(),
            )
        }
        Scope::All => Scope::All,
    };
    Selected {
        all: chosen,
        truncated,
        scope,
    }
}

fn plan_entry(g: &PathGauge, action: EntryAction) -> PlanEntry {
    PlanEntry {
        path: g.path.clone(),
        kind: g.kind,
        object: g.object,
        object_id: g.object_id.clone(),
        action,
    }
}

// ---------------------------------------------------------------------------
// Run classification
// ---------------------------------------------------------------------------

/// Which git-lfs verb a captured run corresponds to. Only used to pick the
/// right anchor set; an unknown verb is fine (generic anchors still apply).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LfsVerb {
    Fetch,
    Pull,
    Push,
    Checkout,
    Other,
}

/// Classified result of one git-lfs run. `Complete` and `Partial` are
/// separate variants on purpose (module doc): there is no `bool`/`Option`
/// pair a caller could misread as "everything moved" when only some did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LfsRunOutcome {
    /// rc 0 **and** no failure/partial anchor matched. Even so, object
    /// delivery must be verified by re-listing [`LocalCache`] — `rc 0` alone
    /// is measured to coexist with zero objects moved (`logs/s119`).
    Complete,
    /// Some objects moved, at least one did not. Measured push shape
    /// (`logs2/q05`/`logs/s96`, rc 2): header line `Git LFS upload failed:`,
    /// indented `  (missing) <path> (<64-hex oid>)` lines, then progress
    /// `Uploading LFS objects:  75% (3/4), …`.
    Partial {
        missing: Vec<MissingObject>,
        transferred_hint: Option<ProgressHint>,
    },
    /// The child never reported an exit status (killed, cancelled, or the
    /// spawn layer lost it) and no output anchor matched. Distinct from
    /// `Failed`: there is no failure to explain, only an absent verdict —
    /// callers must not fold this into `Complete`.
    Cancelled,
    Failed(LfsFailure),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingObject {
    pub path: String,
    pub oid: String,
}

/// `(done, total)` lifted from a progress line; *hint* because progress lines
/// are ANSI-heavy terminal output and may be absent in captured runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgressHint {
    pub done: u64,
    pub total: u64,
}

/// The failure taxonomy (task brief). Every arm carries the message key and
/// traces directly to a measured log id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LfsFailure {
    /// `git: 'lfs' is not a git command.` — stderr, rc 1
    /// (`logs/e00.err`, `logs/e01.err`, `logs3/r63.err`). The companion
    /// shape — git *hooks* noticing the missing binary
    /// (`This repository is configured for Git LFS but 'git-lfs' was not
    /// found on your path`, `logs3/r61.err` rc 2) and the fresh-clone hook
    /// spawn error (`error: cannot spawn .git/hooks/post-checkout`,
    /// `logs/e03.err` rc 1) — are separate arms because the actionable
    /// advice differs (install vs install+`git lfs install`).
    BinaryMissing,
    HookSpawnFailed,
    /// "Git LFS is not installed" family on *stdout*, rc **0** (pull/checkout,
    /// `logs/s118.out`, `logs2/q20.out`). Actionable: `git lfs install
    /// --local`, success measured `logs/s05.out`.
    NotInitialised,
    VersionTooOld,
    /// Remote answered the batch API with `remote missing object` — stderr
    /// line `error transferring "<oid>": [0] remote missing object <oid>`
    /// plus the summary `Failed to fetch some objects from '<url>'`
    /// (`logs2/q19.err`, `logs2/q41.err`, `logs2/q53.err`, rc 2).
    RemoteMissingObject {
        oid: Option<String>,
    },
    /// Push side, local object vanished between plan and push: stderr line
    /// starting `Unable to stat local media path:` (`logs2/q07.err`,
    /// `logs3/r50.err`, rc 2).
    MissingLocalObject,
    /// Transport/batch plumbing failure with no object identity:
    /// `batch request: missing protocol: ""` + `Failed to fetch some objects
    /// from ''` on stderr, rc 2 (`logs/s58.err` — measured with the remote
    /// removed; also `logs/s59.err`). Real-network auth/TLS refusals were NOT
    /// producible in the offline probe and share this arm only when they
    /// print one of these anchors; otherwise they land in [`LfsFailure::Unknown`]
    /// — deliberately, so nobody mistakes an unclassified network error for a
    /// success or for missing objects.
    Transport,
    /// Plain `git checkout` (or clone checkout phase) where the LFS smudge
    /// filter failed: stderr anchors `Error downloading object: <path>
    /// (<short oid>):` / `fatal: <path>: smudge filter lfs failed`, rc 128
    /// (`logs/s54.err`), and the clone variant `warning: Clone succeeded, but
    /// checkout failed.` (`logs2/q30.err`, rc 128). The file is left absent —
    /// callers must not read the resulting `git status` `D` entry as a user
    /// deletion (measured `logs/s54` follow-up status output).
    SmudgeFailed {
        path: Option<String>,
    },
    /// Anything unclassified. `rc != 0` never becomes `Complete` through this
    /// arm; the caller must surface `raw` for diagnostics.
    Unknown {
        rc: Option<i32>,
        raw: String,
    },
}

impl LfsFailure {
    pub fn message_key(&self) -> &'static str {
        match self {
            LfsFailure::BinaryMissing => "lfs.binary_missing",
            LfsFailure::HookSpawnFailed => "lfs.hook_spawn_failed",
            LfsFailure::NotInitialised => "lfs.not_initialised",
            LfsFailure::VersionTooOld => "lfs.version_too_old",
            LfsFailure::RemoteMissingObject { .. } => "lfs.remote_missing_object",
            LfsFailure::MissingLocalObject => "lfs.missing_local_object",
            LfsFailure::Transport => "lfs.transport",
            LfsFailure::SmudgeFailed { .. } => "lfs.smudge_failed",
            LfsFailure::Unknown { .. } => "lfs.unknown_failure",
        }
    }
}

/// Classify one git-lfs (or git-with-LFS-filter) run from captured output.
/// Anchoring rule (AGENT-RULES): every test matches `lines().any(|l|
/// l.starts_with(ANCHOR))` — never a whole-blob `contains` — so repository
/// content echoed by a hook can never forge a verdict.
///
/// Priority (documented, and pinned by tests): anchors that *explain* outrank
/// generic summaries; a partial-upload header outranks its own progress line;
/// `rc 0` with a not-initialised anchor is `Failed(NotInitialised)` *even at
/// rc 0* (measured, `logs/s118`).
pub fn classify_run(verb: LfsVerb, rc: Option<i32>, stdout: &str, stderr: &str) -> LfsRunOutcome {
    let stdout_hit = |a: &str| stdout.lines().any(|l| l.starts_with(a));
    let stderr_hit = |a: &str| stderr.lines().any(|l| l.starts_with(a));

    // Binary absent (all verbs, rc 1 measured). Check first: every later
    // anchor would be absent anyway, but the shape is unambiguous.
    if stderr_hit("git: 'lfs' is not a git command.") {
        return LfsRunOutcome::Failed(LfsFailure::BinaryMissing);
    }
    if stderr_hit("error: cannot spawn .git/hooks/post-checkout")
        || stderr_hit("error: cannot spawn .git/hooks/post-merge")
    {
        return LfsRunOutcome::Failed(LfsFailure::HookSpawnFailed);
    }
    // Hook-level "configured for LFS but binary gone" warning (rc 2 measured
    // on checkout in logs3/r61) — same actionable advice as BinaryMissing.
    if stderr
        .lines()
        .any(|l| l.contains("'git-lfs' was not found on your path"))
    {
        return LfsRunOutcome::Failed(LfsFailure::BinaryMissing);
    }
    // Not initialised (stdout anchors, both measured at rc 0).
    if stdout_hit("Skipping object checkout, Git LFS is not installed")
        || stdout_hit("Cannot checkout LFS objects, Git LFS is not installed")
    {
        return LfsRunOutcome::Failed(LfsFailure::NotInitialised);
    }
    // Partial upload (push family). The header and the `(missing)` entries
    // live on stdout (`logs/s96`), the progress counter may be on either.
    if stdout_hit("Git LFS upload failed:") || stderr_hit("Git LFS upload failed:") {
        let missing = collect_missing_objects(stdout).unwrap_or_default();
        // An upload failure whose only cause is the local stat error and
        // which moved nothing is still Partial when the progress line shows
        // transfers (q05: 3/4 done); with zero transferred it is the local
        // failure the stat line explains (q07/r50 shape).
        if let Some(hint) = progress_hint(stdout).or_else(|| progress_hint(stderr)) {
            if hint.done > 0 || !missing.is_empty() {
                return LfsRunOutcome::Partial {
                    missing,
                    transferred_hint: Some(hint),
                };
            }
        }
        if !missing.is_empty() {
            return LfsRunOutcome::Partial {
                missing,
                transferred_hint: None,
            };
        }
        // fall through to stat/transport below
    }
    if stderr_hit("Unable to stat local media path:") {
        return LfsRunOutcome::Failed(LfsFailure::MissingLocalObject);
    }
    if stderr_hit("Error downloading object:")
        || (stderr_hit("fatal: ") && stderr_hit_smudge(stderr))
    {
        return LfsRunOutcome::Failed(LfsFailure::SmudgeFailed {
            path: smudge_path(stderr),
        });
    }
    if stderr_hit("error transferring \"") {
        return LfsRunOutcome::Failed(LfsFailure::RemoteMissingObject {
            oid: extract_quoted(stderr, "error transferring \"").filter(|s| is_hex_oid(s)),
        });
    }
    if stderr_hit("batch request: ") || stderr_hit("Failed to fetch some objects from ") {
        return LfsRunOutcome::Failed(LfsFailure::Transport);
    }
    if rc == Some(0) {
        // `verb` is unused for now but kept in the signature: classification
        // is anchor-driven today, verb-specific success *shapes* (e.g. a
        // future `pull` reporting counts) would branch here.
        let _ = verb;
        return LfsRunOutcome::Complete;
    }
    if rc.is_none() {
        // Killed / signalled / lost child process: no anchor matched, no
        // normal exit status. Must not read as Complete *or* as a specific
        // failure — the caller's cancel UI owns this shape.
        let _ = verb;
        return LfsRunOutcome::Cancelled;
    }
    LfsRunOutcome::Failed(LfsFailure::Unknown {
        rc,
        raw: pick_raw(stdout, stderr),
    })
}

fn stderr_hit_smudge(stderr: &str) -> bool {
    stderr
        .lines()
        .any(|l| l.starts_with("fatal: ") && l.ends_with(": smudge filter lfs failed"))
}

/// `Error downloading object: big.bin (e8bdbb1):` → `big.bin` (measured
/// `logs/s54.err`); fallback to `fatal: big.bin: smudge filter lfs failed`.
fn smudge_path(stderr: &str) -> Option<String> {
    for l in stderr.lines() {
        if let Some(rest) = l.strip_prefix("Error downloading object: ") {
            let name = rest.split(" (").next().unwrap_or(rest);
            return Some(name.to_string());
        }
    }
    for l in stderr.lines() {
        if let Some(rest) = l.strip_prefix("fatal: ") {
            if let Some(name) = rest.strip_suffix(": smudge filter lfs failed") {
                return Some(name.to_string());
            }
        }
    }
    None
}

/// Collect `  (missing) big.bin (<oid>)` entries following the upload-failure
/// header (`logs/s96.out` / `logs2/q05.out`, exactly two leading spaces).
fn collect_missing_objects(stdout: &str) -> Option<Vec<MissingObject>> {
    let mut out = Vec::new();
    let mut in_block = false;
    for l in stdout.lines() {
        if l.starts_with("Git LFS upload failed:") {
            in_block = true;
            continue;
        }
        if in_block {
            if let Some(rest) = l.strip_prefix("  (missing) ") {
                if let Some((path, oid)) = rest.rsplit_once(" (") {
                    let oid = oid.trim_end_matches(')');
                    if is_hex_oid(oid) {
                        out.push(MissingObject {
                            path: path.to_string(),
                            oid: oid.to_string(),
                        });
                        continue;
                    }
                }
            }
            // hint lines and everything after end the block
            if !l.starts_with("  (") {
                in_block = false;
            }
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// `Uploading LFS objects:  75% (3/4), 0 B | 0 B/s, done.` → `(3, 4)`.
fn progress_hint(text: &str) -> Option<ProgressHint> {
    let line = text.lines().find(|l| {
        let t = l.trim_start();
        t.starts_with("Uploading LFS objects:") || t.starts_with("Downloading LFS objects:")
    })?;
    let open = line.find('(')?;
    let inner = line[open + 1..].split(')').next()?;
    let (done, total) = inner.split_once('/')?;
    let (done, total) = (
        done.trim().parse::<u64>().ok()?,
        total.trim().parse::<u64>().ok()?,
    );
    Some(ProgressHint { done, total })
}

fn extract_quoted(text: &str, prefix: &str) -> Option<String> {
    let line = text.lines().find(|l| l.starts_with(prefix))?;
    let rest = &line[prefix.len()..];
    rest.split('"').next().map(str::to_string)
}

/// Prefer the first non-empty stderr line (git-lfs errors are stderr-first in
/// every measured shape), else stdout, for diagnostics.
fn pick_raw(stdout: &str, stderr: &str) -> String {
    stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .or_else(|| stdout.lines().map(str::trim).find(|l| !l.is_empty()))
        .unwrap_or_default()
        .to_string()
}

// ---------------------------------------------------------------------------
// Post-run delivery accounting
// ---------------------------------------------------------------------------

/// The objects the post-run check should look for, derived from the plan and the
/// **uncapped** entry list.
///
/// The three arms are three different claims, which is why they are one function
/// rather than a field the callers remember to fill:
/// * no plan ⇒ nothing spawns ⇒ nothing to look for;
/// * [`LfsPlan::PushAll`] ⇒ git-lfs selects the set from the remote's own state,
///   which this crate never contacts — an empty set is the honest answer, and
///   [`delivery_report`] turns it into `Unverifiable` rather than success;
/// * [`LfsPlan::PushObjectIds`] ⇒ argv carries exactly these oids, so the plan
///   *is* the answer, and reading them off argv's source beats re-deriving them;
/// * every download ⇒ the paths are what the user selected and the objects are
///   what the transfer moves, so the answer comes from the entries — the *whole*
///   entries, taken before [`cap_display`] shortens them for the dialog.
fn planned_set(plan: Option<&LfsPlan>, entries: &[PlanEntry]) -> Vec<String> {
    match plan {
        None | Some(LfsPlan::PushAll { .. }) => Vec::new(),
        Some(LfsPlan::PushObjectIds { oids, .. }) => oids.clone(),
        Some(_) => planned_oids(entries),
    }
}

/// The objects a decision intended to move.
///
/// Derived from the *decision's* entries rather than from the plan alone,
/// because the plan of a path-scoped download carries paths while the objects are
/// what the user asked about. `TransferNotNeeded` entries are excluded on
/// purpose: they name bytes the run was not expected to touch, and counting them
/// as "delivered" would let a run that did nothing at all report a full delivery.
///
/// Entries without a resolved oid are skipped rather than counted — a pointer
/// whose oid could not be read has nothing to look for in the cache, and
/// inventing a lookup key for it would turn "we do not know" into "missing".
///
/// [`EntryAction::PushBlockedMissingCache`] counts as planned: those bytes are
/// part of what the user asked to push and the run intends to carry them
/// (`decide_push` keeps the rest of the push alive), so excluding them would make
/// the post-run counts disagree with the `Partial` outcome the same run reports.
pub fn planned_oids(entries: &[PlanEntry]) -> Vec<String> {
    let wanted = |a: EntryAction| {
        matches!(
            a,
            EntryAction::NeedsTransfer | EntryAction::PushBlockedMissingCache
        )
    };
    let mut oids: Vec<String> = entries
        .iter()
        .filter(|e| wanted(e.action))
        .filter_map(|e| e.object_id.as_ref().map(|o| o.oid.clone()))
        .collect();
    oids.sort();
    oids.dedup();
    oids
}

/// Whether a run's objects are where the plan meant to put them.
///
/// Three states because the middle case is measured reality, not caution: rc 0
/// coexists with zero objects moved (`.tmp/laneC/lfs-probe/logs/s119`), and an
/// unreadable object cache proves nothing in either direction
/// ([`ObjectLocation::Unknown`]'s rule). Collapsing "could not check" into
/// "everything arrived" is the failure users cannot detect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryVerdict {
    /// Every planned object is in the local object cache **and** the direction
    /// makes that proof sufficient (download only — see [`DeliveryReport::verdict`]).
    AllPresent,
    /// At least one planned object is provably not where it should be.
    Incomplete,
    /// The check could not decide: the cache was unreadable, or the direction was
    /// an upload and every object is locally present — which is what a push
    /// *requires*, not what it *produces*.
    Unverifiable,
}

/// One delivery check: the verdict plus the numbers behind it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryReport {
    pub verdict: DeliveryVerdict,
    /// Planned objects the check looked for. `0` means the plan named none, which
    /// is *not* [`DeliveryVerdict::AllPresent`] — an empty set delivered is a
    /// question that was never asked, and reporting it as success would let the
    /// panel say "all objects transferred" about a run that had nothing to do.
    pub checked: usize,
    pub present: usize,
    pub missing: usize,
}

/// Which end of the wire a delivery check is about.
///
/// A separate type rather than a `bool` because the two directions have
/// *different proof obligations* — the whole content of [`delivery_report`] — and
/// a caller that inverted a `true` would silently turn "unverified" into
/// "delivered", which is exactly the claim a user cannot re-check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferDirection {
    /// Objects should now be in the local object cache.
    Download,
    /// Objects should now be on the remote, which this lane never contacts.
    Upload,
}

/// Check the local object cache against the objects a run was supposed to move.
///
/// `cache: None` is the unreadable cache ([`crate::ports::GitLfs::cache_object_paths`]
/// folding both `Err` and `truncated` into it) and yields
/// [`DeliveryVerdict::Unverifiable`] whatever the counts would say.
///
/// The direction asymmetry is the point of this function rather than a detail:
/// for a download the local cache *is* the destination, so "all planned oids are
/// here" is a complete answer. For an upload the destination is the remote, so a
/// full cache can at best fail to falsify the run, and claiming more would make
/// the panel say "uploaded" off a directory listing. Upload therefore reports
/// [`DeliveryVerdict::Incomplete`] only when an object is provably absent locally
/// — the measured `(missing)` rejection (`logs/s96`) — and
/// [`DeliveryVerdict::Unverifiable`] otherwise.
///
/// `planned` is the caller's honest answer to "which objects did this run intend
/// to move", and an empty `planned` is deliberately *not* `AllPresent`: a
/// `push --all` cannot be enumerated from a worktree scan at all, so inventing a
/// non-empty set for it would manufacture the very proof this function is meant
/// to demand.
pub fn delivery_report(
    direction: TransferDirection,
    planned: &[String],
    cache: Option<&LocalCache>,
) -> DeliveryReport {
    let Some(cache) = cache else {
        return DeliveryReport {
            verdict: DeliveryVerdict::Unverifiable,
            checked: planned.len(),
            present: 0,
            missing: 0,
        };
    };
    let present = planned.iter().filter(|o| cache.has(o)).count();
    let missing = planned.len() - present;
    let verdict = if missing > 0 {
        DeliveryVerdict::Incomplete
    } else if direction == TransferDirection::Upload || planned.is_empty() {
        DeliveryVerdict::Unverifiable
    } else {
        DeliveryVerdict::AllPresent
    };
    DeliveryReport {
        verdict,
        checked: planned.len(),
        present,
        missing,
    }
}

// ---------------------------------------------------------------------------
// Status page row budget
// ---------------------------------------------------------------------------

/// How many per-file LFS rows one status snapshot may carry.
///
/// The plan is always computed from the *full* row set; this bounds only the
/// rows shipped to the UI, and a snapshot that hits it sets
/// `LfsStatusDto::truncated` so the panel can say "showing the first N"
/// instead of implying the repository holds no more LFS files. Truncating
/// silently would be the same lie [`MAX_PLAN_PATHS`] was paired with
/// `truncated` to avoid.
///
/// **Derivation.** The message budget is 1 MiB = 1 048 576 bytes (DESIGN
/// 4.12.4; cited at `ports::GitStatusDto` and `ports::LfsTrackedEntry`). A
/// row costs its JSON width, not its Rust width:
///
/// ```text
/// {"path":"…","pointer":true,"needs_transfer":true,"present":true}
/// ```
///
/// is 68 ASCII bytes with a one-character path, and JSON escapes `\` and `"`
/// as two bytes each, so a row costs `52 + 1·(ASCII path bytes) + 1·(escapes)`.
/// A row is therefore *under* 128 bytes for any path shorter than 76
/// characters, and 128 bytes/row prices paths up to 10 000 characters while
/// keeping the arithmetic honest for ordinary paths.
///
/// 1 048 576 / 128 = 8 192 rows fills the budget exactly, which leaves
/// nothing for the rest of the status payload or for headroom. The budget is
/// read as a *whole-message* ceiling, so the snapshot's own payload gets half
/// of it — the other half is what the gate, the hook inventory, the
/// `LfsAvailability` probe readings and the envelope of the same IPC frame
/// already occupy in every other snapshot on this channel, and none of it is
/// LFS rows. That is the factor of two, not a safety margin chosen for effect.
///
/// 8 192 / 2 = 4 096, which is also [`LFS_HEAD_READ_CHUNK_MAX_PATHS`], so one
/// page is exactly one head-read chunk: the row cap never asks for a chunking
/// shape the reader has not already been measured against.
///
/// What it means in practice: the panel lists the first 4 096 LFS files in
/// path order. A repository beyond that still gets a correct plan and a
/// correct transfer, because both are computed upstream of this number.
pub const LFS_STATUS_PAGE_MAX_PATHS: usize = LFS_HEAD_READ_CHUNK_MAX_PATHS;

/// Whether a status snapshot's row set reached [`LFS_STATUS_PAGE_MAX_PATHS`].
///
/// Kept as a function rather than an inline `==` so the "a page is exactly
/// full" condition is named at both the producer and the test.
pub fn status_page_truncated(rows: usize) -> bool {
    rows >= LFS_STATUS_PAGE_MAX_PATHS
}

// ---------------------------------------------------------------------------
// Tests — every fixture below is byte-copied from a probe log under
// D:\item\ai-git\.tmp\laneC\lfs-probe\ (id cited per test).
// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;

    const OID_A: &str = "e8bdbb1f54e11d58e9ff49ce7f7e1b4b3874327609f7b858fe5817cdba4aaecf";
    const OID_B: &str = "aa744ec9b79bc1dfdcffd1aa72710e226039ede91eed8d701fa8d8bfd65f3a57";
    fn pointer_bytes(oid: &str, size: u64) -> String {
        format!(
            "version {}\noid sha256:{}\nsize {}\n",
            lfs::POINTER_VERSION_V1,
            oid,
            size
        )
    }
    fn repo_path(p: &str) -> RepoPath {
        RepoPath::new(p).expect("test path")
    }
    fn gate_ok() -> Gate {
        Gate {
            availability: LfsAvailability::Present(MEASURED_LFS_VERSION),
            initialised: Initialised::Yes,
        }
    }

    // ---- version parse (s117/e00) ----------------------------------------
    #[test]
    fn parses_measured_env_first_line() {
        // logs/s117.out line 1, verbatim.
        let v = LfsVersion::parse("git-lfs/3.8.0 (GitHub; windows amd64; go 1.27.0; git aece9221)")
            .expect("parses");
        assert_eq!(
            v,
            LfsVersion {
                major: 3,
                minor: 8,
                patch: 0
            }
        );
        assert!(v.at_least(MIN_LFS_VERSION));
    }
    #[test]
    fn version_rejects_the_missing_binary_stderr() {
        // logs/e00.err verbatim — the falsifier for "we treat any text as a
        // version blob".
        let e00 = "git: 'lfs' is not a git command. See 'git --help'.\n\nThe most similar command is\n\trefs\n";
        assert_eq!(LfsVersion::parse_output(e00), None);
        // A repo *file* mentioning git-lfs must not parse either.
        assert_eq!(LfsVersion::parse("see docs: git-lfs/9.9.9 is great"), None);
    }
    #[test]
    fn version_ordering_is_numeric_not_lexicographic() {
        let old = LfsVersion {
            major: 3,
            minor: 10,
            patch: 0,
        };
        let new = LfsVersion {
            major: 3,
            minor: 8,
            patch: 1,
        };
        assert!(old.at_least(new)); // "3.10" > "3.8" — lexicographic would flip
        assert!(!LfsVersion {
            major: 2,
            minor: 99,
            patch: 9
        }
        .at_least(MIN_LFS_VERSION));
    }

    // ---- env initialised (s20/s117) --------------------------------------
    #[test]
    fn env_detects_unconfigured_filters() {
        // logs/s117.out line 32 verbatim.
        let out = "git config filter.lfs.process = \"\"\n";
        assert_eq!(env_reports_initialised(out), Some(false));
    }
    #[test]
    fn env_detects_configured_filters() {
        // logs/s20.out line 32 verbatim.
        let out = "git config filter.lfs.process = \"git-lfs filter-process\"\n";
        assert_eq!(env_reports_initialised(out), Some(true));
    }
    #[test]
    fn env_without_the_line_is_unknown_not_false() {
        assert_eq!(
            env_reports_initialised("git-lfs/3.8.0 (GitHub)\nEndpoint=x"),
            None
        );
    }

    // ---- cache index (q46/q47 lesson) ------------------------------------
    #[test]
    fn cache_indexes_only_real_object_names() {
        let c = LocalCache::from_object_paths([
            format!(".git/lfs/objects/e8/bd/{OID_A}"),
            format!("D:\\repo\\.git\\lfs\\objects\\aa\\74\\{OID_B}"),
            ".git/lfs/incoming/part-abc".to_string(),
            ".git/lfs/objects/e8/bd/NOTANOID".to_string(),
        ]);
        assert_eq!(c.len(), 2);
        assert!(c.has(OID_A));
        assert!(c.has(OID_B));
        assert!(!c.has(&"0".repeat(64)));
    }
    #[test]
    fn gauge_trusts_cache_not_the_marker() {
        // The q46/q47 lesson: ls-files claimed `*` (downloaded) while the
        // object was deleted (see module doc). A gauge built from scan +
        // listing must report NotCached regardless.
        let bytes = pointer_bytes(OID_B, 300);
        let g = gauge_path(
            repo_path("sub/data.bin"),
            Some(bytes.as_bytes()),
            true,
            Some(OID_B),
            Some(&LocalCache::default()),
            FilterAttribution::Unknown,
        );
        assert_eq!(g.kind, WorktreeKind::PointerFile);
        assert_eq!(g.object, ObjectLocation::NotCached);
        assert_eq!(g.object_id.as_ref().unwrap().size, Some(300));
    }

    // ---- gauge (s130 lesson + q48) ----------------------------------------
    #[test]
    fn untracked_but_pointer_bytes_are_still_pointers() {
        // logs/s130 + logs/s133: ls-files omits blobs whose committed content
        // is not a pointer; worktree bytes must outrank the listing.
        let bytes = pointer_bytes(OID_A, 700);
        let g = gauge_path(
            repo_path("big.bin"),
            Some(bytes.as_bytes()),
            false,
            None,
            None,
            FilterAttribution::Unknown,
        );
        assert_eq!(g.kind, WorktreeKind::PointerFile);
        assert_eq!(g.object, ObjectLocation::Unknown);
    }
    #[test]
    fn materialised_tracked_and_plain_files_split() {
        let g1 = gauge_path(
            repo_path("big.bin"),
            Some(&[0u8; 2048][..]),
            true,
            Some(OID_A),
            None,
            FilterAttribution::Unknown,
        );
        assert_eq!(g1.kind, WorktreeKind::Materialised);
        let g2 = gauge_path(
            repo_path("src/main.rs"),
            Some(b"fn main() {}"),
            false,
            None,
            None,
            FilterAttribution::Unknown,
        );
        assert_eq!(g2.kind, WorktreeKind::NotLfsTracked);
        // truncated smudge leftovers: pointer header, missing tail fields
        let broken = "version https://git-lfs.github.com/spec/v1\noid sha256:zz\n";
        let g3 = gauge_path(
            repo_path("x.bin"),
            Some(broken.as_bytes()),
            true,
            None,
            None,
            FilterAttribution::Unknown,
        );
        assert_eq!(g3.kind, WorktreeKind::MalformedPointer);
    }
    #[test]
    fn absent_paths_keep_listing_oid() {
        let c = LocalCache::from_object_paths([format!(".git/lfs/objects/aa/74/{OID_B}")]);
        let g = gauge_path(
            repo_path("sub/data.bin"),
            None,
            true,
            Some(OID_B),
            Some(&c),
            FilterAttribution::Unknown,
        );
        assert_eq!(g.kind, WorktreeKind::Absent);
        assert_eq!(g.object, ObjectLocation::Cached);
    }

    // ---- decisions ---------------------------------------------------------
    #[test]
    fn blocked_gate_degrades_instead_of_erroring() {
        // DESIGN.md 2.10.4 falsifier: allowed=false but NOT an error shape; a
        // pointer-only session continues.
        let gate = Gate {
            availability: LfsAvailability::BinaryMissing,
            initialised: Initialised::No,
        };
        let gauges = vec![gauge_path(
            repo_path("big.bin"),
            Some(pointer_bytes(OID_A, 700).as_bytes()),
            true,
            Some(OID_A),
            None,
            FilterAttribution::Unknown,
        )];
        let d = decide_fetch_all_or_paths(&gate, &gauges, &Scope::All);
        assert!(!d.allowed);
        assert!(d.degraded_to_pointer_only);
        assert_eq!(d.reason, PlanReason::Blocked(BlockCause::BinaryMissing));
        assert_eq!(d.reason.message_key(), "lfs.binary_missing");
        assert_eq!(d.plan, None);
    }
    #[test]
    fn not_initialised_blocks_pull_and_fetch() {
        // measured s118/q20/s119: in this state the binary *exists*; only the
        // gate stops the silent no-op.
        let gate = Gate {
            availability: LfsAvailability::Present(MEASURED_LFS_VERSION),
            initialised: Initialised::No,
        };
        assert_eq!(
            gate.blocked(),
            Some(BlockCause::NotInitialised),
            "falsifier: a present binary with uninstalled filters must still block"
        );
    }
    #[test]
    fn pull_all_when_a_pointer_object_is_missing_locally() {
        let d = decide_pull(
            &gate_ok(),
            &[gauge_path(
                repo_path("big.bin"),
                Some(pointer_bytes(OID_A, 700).as_bytes()),
                true,
                Some(OID_A),
                Some(&LocalCache::default()),
                FilterAttribution::Unknown,
            )],
            &Scope::All,
        );
        assert!(d.allowed);
        assert_eq!(d.plan, Some(LfsPlan::PullAll));
        assert_eq!(d.bytes_at_stake, 700);
        assert_eq!(d.entries[0].action, EntryAction::NeedsTransfer);
    }
    #[test]
    fn path_scope_is_deduped_sorted_and_empty_scope_refuses() {
        let g = |p: &str| {
            gauge_path(
                repo_path(p),
                Some(pointer_bytes(OID_A, 10).as_bytes()),
                true,
                Some(OID_A),
                Some(&LocalCache::default()),
                FilterAttribution::Unknown,
            )
        };
        let gauges = vec![g("z.bin"), g("a.bin")];
        let d = decide_pull(
            &gate_ok(),
            &gauges,
            &Scope::Paths(vec![
                repo_path("z.bin"),
                repo_path("a.bin"),
                repo_path("z.bin"),
            ]),
        );
        match d.plan {
            Some(LfsPlan::PullPaths(p)) => {
                assert_eq!(p, vec![repo_path("z.bin"), repo_path("a.bin")]); // deduped, input order kept
            }
            other => panic!("expected PullPaths, got {other:?}"),
        }
        let empty = decide_pull(&gate_ok(), &gauges, &Scope::Paths(Vec::new()));
        assert!(!empty.allowed);
        assert_eq!(empty.reason, PlanReason::EmptyScope);
    }
    #[test]
    fn truncation_caps_the_list_but_not_the_plan() {
        let gauges: Vec<PathGauge> = (0..MAX_PLAN_PATHS + 50)
            .map(|i| {
                gauge_path(
                    repo_path(&format!("d/f{i:05}.bin")),
                    Some(pointer_bytes(OID_A, 1).as_bytes()),
                    true,
                    Some(OID_A),
                    Some(&LocalCache::default()),
                    FilterAttribution::Unknown,
                )
            })
            .collect();
        let d = decide_fetch_all_or_paths(&gate_ok(), &gauges, &Scope::All);
        assert!(d.truncated);
        assert_eq!(d.entries.len(), MAX_PLAN_PATHS);
        assert_eq!(d.plan, Some(LfsPlan::FetchAll)); // plan still covers everything
    }
    #[test]
    fn a_selection_bigger_than_the_list_cap_is_still_decided_in_full() {
        // The regression this guards: the list cap used to be applied inside
        // `select`, so a 150-path scope had its last 50 files invisible to the
        // reductions below it. Two shapes broke — a selection whose only
        // pointer-past-the-cut would have been dropped as `NothingToDo`, and a
        // push whose oid set silently omitted the past-the-cut objects.
        let mut gauges: Vec<PathGauge> = (0..MAX_PLAN_PATHS)
            .map(|i| {
                gauge_path(
                    repo_path(&format!("d/f{i:05}.bin")),
                    Some(b"plain content, not a pointer".as_slice()),
                    false,
                    None,
                    Some(&LocalCache::default()),
                    FilterAttribution::Unknown,
                )
            })
            .collect();
        // The 151st selection entry sorts last and is the *only* one needing a
        // transfer, so a display cut applied before the reduction reports
        // `NothingToDo` for a scope that has work to do.
        let last = repo_path("d/zzz-last.bin");
        gauges.push(gauge_path(
            last.clone(),
            Some(pointer_bytes(OID_B, 7).as_bytes()),
            true,
            Some(OID_B),
            Some(&LocalCache::default()),
            FilterAttribution::Unknown,
        ));
        let scope = Scope::Paths(gauges.iter().map(|g| g.path.clone()).collect());
        let d = decide_pull(&gate_ok(), &gauges, &scope);
        assert!(d.truncated, "151 selected paths must report truncation");
        assert_eq!(
            d.entries.len(),
            MAX_PLAN_PATHS,
            "the list stays capped for the dialog"
        );
        assert!(d.allowed, "a past-the-cut transfer must not vanish");
        assert_eq!(
            d.plan,
            Some(LfsPlan::PullPaths(
                gauges.iter().map(|g| g.path.clone()).collect()
            )),
            "the plan keeps the caller's whole scope, not the display head"
        );
        assert_eq!(d.bytes_at_stake, 7, "quoted bytes come from all entries");
        assert_eq!(
            d.planned,
            vec![OID_B.to_string()],
            "the objects a run must deliver are read past the display cut — the \
             one needing a transfer is entry 151, absent from `entries`"
        );

        // Same shape in the push direction: a materialised path past the display
        // cut must still be in the oid set, because `--include` of a partial oid
        // list uploads a partial commit.
        let push_gauges: Vec<PathGauge> = (0..MAX_PLAN_PATHS)
            .map(|i| {
                gauge_path(
                    repo_path(&format!("d/f{i:05}.bin")),
                    Some(b"plain content, not a pointer".as_slice()),
                    true,
                    Some(OID_A),
                    Some(&LocalCache::default()),
                    FilterAttribution::Unknown,
                )
            })
            .chain(std::iter::once(gauge_path(
                repo_path("d/zzz-last.bin"),
                Some(b"plain content, not a pointer".as_slice()),
                true,
                Some(OID_B),
                Some(&LocalCache::default()),
                FilterAttribution::Unknown,
            )))
            .collect();
        let scope = Scope::Paths(push_gauges.iter().map(|g| g.path.clone()).collect());
        let p = decide_push(&gate_ok(), &push_gauges, &scope, "origin".to_string());
        assert!(p.allowed);
        match p.plan {
            Some(LfsPlan::PushObjectIds { mut oids, remote }) => {
                assert_eq!(remote, "origin");
                oids.sort();
                assert_eq!(oids.len(), 2, "both objects must be named");
                assert!(oids.binary_search(&OID_B.to_string()).is_ok());
            }
            other => panic!("expected a path-scoped push, got {other:?}"),
        }
        assert!(p.truncated);
        assert_eq!(p.entries.len(), MAX_PLAN_PATHS);
    }
    #[test]
    fn unquotably_large_declared_sizes_do_not_panic_the_preview() {
        // Pointer sizes are repository bytes, so a hand-edited `size:` field is
        // reachable input. The preview must quote a bounded number rather than
        // panic in a decision the user is only looking at.
        let gauges: Vec<PathGauge> = (0..2)
            .map(|i| {
                gauge_path(
                    repo_path(&format!("big/{i}.bin")),
                    Some(
                        format!(
                            "version https://git-lfs.github.com/spec/v1\noid sha256:{OID_A}\nsize 18446744073709551615\n"
                        )
                        .as_bytes(),
                    ),
                    true,
                    Some(OID_A),
                    None,
                    FilterAttribution::Unknown,
                )
            })
            .collect();
        let d = decide_pull(&gate_ok(), &gauges, &Scope::All);
        assert!(d.allowed);
        assert_eq!(d.bytes_at_stake, u64::MAX);
    }

    #[test]
    fn rc_zero_download_is_only_reported_delivered_when_cache_proves_it() {
        // The whole reason `delivery_report` exists: `git lfs fetch` exits 0 with
        // zero objects moved (`.tmp/laneC/lfs-probe/logs/s119`), so the panel's
        // "done" must rest on the object listing rather than on the exit code.
        let entries = vec![PlanEntry {
            path: repo_path("a.bin"),
            kind: WorktreeKind::PointerFile,
            object: ObjectLocation::NotCached,
            object_id: Some(ObjectRef {
                oid: OID_A.to_string(),
                size: Some(7),
            }),
            action: EntryAction::NeedsTransfer,
        }];
        let plan = LfsPlan::FetchAll;
        let planned = planned_oids(&entries);
        assert_eq!(planned.len(), 1, "{plan:?} moves one object");
        let cold = LocalCache::default();
        let r = delivery_report(TransferDirection::Download, &planned, Some(&cold));
        assert_eq!(r.verdict, DeliveryVerdict::Incomplete);
        assert_eq!((r.checked, r.present, r.missing), (1, 0, 1));

        let warm = LocalCache::from_object_paths([format!(".git/lfs/objects/e8/bd/{OID_A}")]);
        let r = delivery_report(TransferDirection::Download, &planned, Some(&warm));
        assert_eq!(r.verdict, DeliveryVerdict::AllPresent);
        assert_eq!((r.checked, r.present, r.missing), (1, 1, 0));

        // Unreadable cache: no claim in either direction.
        let r = delivery_report(TransferDirection::Download, &planned, None);
        assert_eq!(r.verdict, DeliveryVerdict::Unverifiable);
        assert_eq!(r.checked, 1, "the check still says what it tried to count");
    }

    #[test]
    fn an_upload_is_never_reported_delivered_from_a_local_listing() {
        // The remote is the destination for a push and this lane never contacts
        // it, so a full cache fails to falsify the run at best.
        let entries = vec![PlanEntry {
            path: repo_path("a.bin"),
            kind: WorktreeKind::Materialised,
            object: ObjectLocation::Cached,
            object_id: Some(ObjectRef {
                oid: OID_A.to_string(),
                size: Some(7),
            }),
            action: EntryAction::NeedsTransfer,
        }];
        let warm = LocalCache::from_object_paths([format!(".git/lfs/objects/e8/bd/{OID_A}")]);
        let push_all = LfsPlan::PushAll {
            remote: "origin".to_string(),
        };

        // An enumerated push knows its oid set, but the local cache is not the
        // destination, so a complete listing still proves nothing.
        let planned = planned_oids(&entries);
        assert_eq!(
            delivery_report(TransferDirection::Upload, &planned, Some(&warm)).verdict,
            DeliveryVerdict::Unverifiable
        );

        // A locally absent object *is* proof of an incomplete push (measured
        // `(missing)` rejection, `logs/s96`), so `Incomplete` survives — expressed
        // the only way it can be, as an oid the re-read cache does not list.
        let cold = LocalCache::from_object_paths([format!(".git/lfs/objects/aa/74/{OID_B}")]);
        let r = delivery_report(
            TransferDirection::Upload,
            &[OID_A.to_string(), OID_B.to_string()],
            Some(&cold),
        );
        assert_eq!(r.verdict, DeliveryVerdict::Incomplete);
        assert_eq!((r.checked, r.present, r.missing), (2, 1, 1));

        // `push --all` is the honest empty case: the worktree scan cannot answer
        // "which objects does the remote lack", so no count is claimed at all.
        assert_eq!(planned.len(), 1);
        let r = delivery_report(TransferDirection::Upload, &[], Some(&warm));
        assert_eq!(r.checked, 0);
        assert_eq!(
            r.verdict,
            DeliveryVerdict::Unverifiable,
            "{push_all:?} must not borrow a worktree listing as delivery proof"
        );
    }

    #[test]
    fn nothing_planned_is_not_reported_as_everything_delivered() {
        let entries = vec![PlanEntry {
            path: repo_path("a.bin"),
            kind: WorktreeKind::PointerFile,
            object: ObjectLocation::Cached,
            object_id: Some(ObjectRef {
                oid: OID_A.to_string(),
                size: Some(7),
            }),
            action: EntryAction::TransferNotNeeded,
        }];
        let warm = LocalCache::from_object_paths([format!(".git/lfs/objects/e8/bd/{OID_A}")]);
        let r = delivery_report(
            TransferDirection::Download,
            &planned_oids(&entries),
            Some(&warm),
        );
        assert_eq!(r.checked, 0);
        assert_eq!(
            r.verdict,
            DeliveryVerdict::Unverifiable,
            "an empty plan must not let the panel claim a completed transfer"
        );
    }

    #[test]
    fn planned_tracks_the_plan_shape_not_just_the_entries() {
        // `planned` is the set the post-run check counts, so its three shapes are
        // three different claims and each needs pinning.
        let gauges = vec![
            gauge_path(
                repo_path("a.bin"),
                Some(pointer_bytes(OID_A, 7).as_bytes()),
                true,
                Some(OID_A),
                Some(&LocalCache::default()),
                FilterAttribution::Unknown,
            ),
            gauge_path(
                repo_path("b.bin"),
                Some(b"plain content, not a pointer".as_slice()),
                true,
                Some(OID_B),
                Some(&LocalCache::default()),
                FilterAttribution::Unknown,
            ),
        ];
        let scope_all = Scope::All;
        let scope_paths = Scope::Paths(gauges.iter().map(|g| g.path.clone()).collect());

        // A path-scoped push: argv names these oids, so the plan is the answer.
        let p = decide_push(&gate_ok(), &gauges, &scope_paths, "origin".to_string());
        match &p.plan {
            Some(LfsPlan::PushObjectIds { oids, .. }) => assert_eq!(&p.planned, oids),
            other => panic!("expected a path-scoped push, got {other:?}"),
        }

        // `push --all`: git-lfs picks the set from the remote's state, which this
        // crate never contacts, so claiming a set here would be a guess.
        let all = decide_push(&gate_ok(), &gauges, &scope_all, "origin".to_string());
        assert!(matches!(all.plan, Some(LfsPlan::PushAll { .. })));
        assert!(
            all.planned.is_empty(),
            "push --all must not borrow a worktree listing as its object set"
        );

        // A refused decision spawns nothing, so it plans nothing.
        let blocked = decide_push(
            &Gate {
                availability: LfsAvailability::BinaryMissing,
                initialised: Initialised::Yes,
            },
            &gauges,
            &scope_all,
            "origin".to_string(),
        );
        assert!(!blocked.allowed);
        assert!(blocked.planned.is_empty());
    }

    #[test]
    fn planned_oids_deduplicates_shared_objects() {
        // Measured: three files in `.tmp/m33-lfsprobe/repo` point at one oid, so
        // the dedup is normal rather than a sign of loss.
        let mk = |p: &str| PlanEntry {
            path: repo_path(p),
            kind: WorktreeKind::PointerFile,
            object: ObjectLocation::NotCached,
            object_id: Some(ObjectRef {
                oid: OID_A.to_string(),
                size: Some(1),
            }),
            action: EntryAction::NeedsTransfer,
        };
        let oids = planned_oids(&[mk("a.bin"), mk("b.bin"), mk("c.bin")]);
        assert_eq!(oids, vec![OID_A.to_string()]);
    }

    #[test]
    fn all_cached_means_nothing_to_do_not_an_error() {
        let c = LocalCache::from_object_paths([format!(".git/lfs/objects/e8/bd/{OID_A}")]);
        let d = decide_pull(
            &gate_ok(),
            &[gauge_path(
                repo_path("big.bin"),
                Some(pointer_bytes(OID_A, 700).as_bytes()),
                true,
                Some(OID_A),
                Some(&c),
                FilterAttribution::Unknown,
            )],
            &Scope::All,
        );
        assert!(!d.allowed);
        assert_eq!(d.reason, PlanReason::NothingToDo);
        assert!(!d.degraded_to_pointer_only);
        assert_eq!(d.entries[0].action, EntryAction::TransferNotNeeded);
    }
    #[test]
    fn push_flags_missing_cache_before_the_measured_rejection() {
        // Pre-empt logs/s96: `push --all` rc 2 `Git LFS upload failed:
        // (missing)`. The plan must mark the culprit instead of promising a
        // clean push.
        let d = decide_push(
            &gate_ok(),
            &[gauge_path(
                repo_path("big.bin"),
                Some(pointer_bytes(OID_A, 700).as_bytes()),
                true,
                Some(OID_A),
                Some(&LocalCache::default()),
                FilterAttribution::Unknown,
            )],
            &Scope::All,
            "origin".to_string(),
        );
        // Only path needs transfer? No: it is a pointer with *missing* cache.
        assert_eq!(d.entries[0].action, EntryAction::PushBlockedMissingCache);
        assert!(
            !d.allowed,
            "falsifier: pushing a known-missing object must not plan as Ready"
        );
        assert_eq!(d.reason, PlanReason::NothingToDo);
    }
    #[test]
    fn push_plans_uploads_for_materialised_content() {
        let d = decide_push(
            &gate_ok(),
            &[gauge_path(
                repo_path("big.bin"),
                Some(&[7u8; 4096][..]),
                true,
                Some(OID_A),
                Some(&LocalCache::default()),
                FilterAttribution::Unknown,
            )],
            &Scope::All,
            "origin".to_string(),
        );
        assert!(d.allowed);
        assert_eq!(
            d.plan,
            Some(LfsPlan::PushAll {
                remote: "origin".into()
            })
        );
        assert_eq!(d.entries[0].action, EntryAction::NeedsTransfer);
    }

    // ---- classification (fixtures verbatim from logs) ----------------------
    #[test]
    fn classifies_binary_missing() {
        let e00 = "git: 'lfs' is not a git command. See 'git --help'.\n\nThe most similar command is\n\trefs\n";
        assert_eq!(
            classify_run(LfsVerb::Push, Some(1), "", e00),
            LfsRunOutcome::Failed(LfsFailure::BinaryMissing)
        );
    }
    #[test]
    fn classifies_not_initialised_even_at_rc_zero() {
        // logs/s118.out verbatim; rc recorded 0 in logs/rc.log.
        let s118 = "Skipping object checkout, Git LFS is not installed for this repository.\nConsider installing it with 'git lfs install'.\n";
        assert_eq!(
            classify_run(LfsVerb::Pull, Some(0), s118, ""),
            LfsRunOutcome::Failed(LfsFailure::NotInitialised),
            "falsifier: rc-0 silence must never reach Complete when the skip line is there"
        );
        // logs2/q20.out verbatim
        let q20 = "Cannot checkout LFS objects, Git LFS is not installed.\n";
        assert_eq!(
            classify_run(LfsVerb::Checkout, Some(0), q20, ""),
            LfsRunOutcome::Failed(LfsFailure::NotInitialised)
        );
    }
    #[test]
    fn partial_push_is_never_complete() {
        // logs2/q05.out verbatim, rc 2 per logs2/rc.log.
        let q05 = "Git LFS upload failed:\n  (missing) big.bin (e8bdbb1f54e11d58e9ff49ce7f7e1b4b3874327609f7b858fe5817cdba4aaecf)\nhint: Your push was rejected due to missing or corrupt local objects.\nhint: You can disable this check with: `git config lfs.allowincompletepush true`\nUploading LFS objects:  75% (3/4), 0 B | 0 B/s, done.\n";
        let o = classify_run(LfsVerb::Push, Some(2), q05, "");
        // The caller-visible invariant: Partial != Complete, and there is no
        // way to render it as success without matching on the variant.
        assert_ne!(o, LfsRunOutcome::Complete);
        match o {
            LfsRunOutcome::Partial {
                ref missing,
                transferred_hint,
            } => {
                assert_eq!(missing.len(), 1);
                assert_eq!(missing[0].path, "big.bin");
                assert_eq!(missing[0].oid, OID_A);
                assert_eq!(transferred_hint, Some(ProgressHint { done: 3, total: 4 }));
            }
            other => panic!("expected Partial, got {other:?}"),
        }
    }
    #[test]
    fn classifies_remote_missing_object() {
        // logs2/q19.err verbatim, rc 2.
        let q19 = "error transferring \"e8bdbb1f54e11d58e9ff49ce7f7e1b4b3874327609f7b858fe5817cdba4aaecf\": [0] remote missing object e8bdbb1f54e11d58e9ff49ce7f7e1b4b3874327609f7b858fe5817cdba4aaecf\nFailed to fetch some objects from 'file:///D:/item/ai-git/.tmp/laneC/lfs-probe/E'\n";
        assert_eq!(
            classify_run(LfsVerb::Fetch, Some(2), "", q19),
            LfsRunOutcome::Failed(LfsFailure::RemoteMissingObject {
                oid: Some(OID_A.to_string())
            })
        );
    }
    #[test]
    fn classifies_transport_without_object_identity() {
        // logs/s58.err verbatim (no remote configured), rc 2.
        let s58 = "batch request: missing protocol: \"\"\nFailed to fetch some objects from ''\n";
        assert_eq!(
            classify_run(LfsVerb::Fetch, Some(2), "", s58),
            LfsRunOutcome::Failed(LfsFailure::Transport)
        );
    }
    #[test]
    fn classifies_remote_missing_object_from_a_file_remote() {
        // m9-dry.txt verbatim (`git lfs pull --include=b2.bin` against a
        // file:// remote that has never received the object), rc 2. This is the
        // fixture the `lfs.remote_missing_object` copy always needed and
        // previously lacked: a *reachable but empty* remote reproduces the real
        // "server does not have this object" answer offline, so the sentence is
        // no longer a guess at an unreachable-auth shape.
        let m9 = "error transferring \"e102cc048a84ab60402d04294d30bfd8a7d02fbec6dee1288d7025751975286b\": [0] remote missing object e102cc048a84ab60402d04294d30bfd8a7d02fbec6dee1288d7025751975286b\nFailed to fetch some objects from 'file:///D:/item/ai-git/.tmp/m33-lfsprobe/up.git'\n";
        let got = classify_run(LfsVerb::Pull, Some(2), "", m9);
        assert_eq!(
            got,
            LfsRunOutcome::Failed(LfsFailure::RemoteMissingObject {
                oid: Some(
                    "e102cc048a84ab60402d04294d30bfd8a7d02fbec6dee1288d7025751975286b".to_string()
                ),
            }),
            "the `error transferring` anchor must outrank the trailing `Failed to \
             fetch some objects from`, or every server-side miss reads as transport"
        );
    }
    #[test]
    fn classifies_missing_local_object() {
        // logs3/r50.err verbatim, rc 2. Also the shape a `push --object-id` of an
        // uncached oid produces (`m9-push.txt`, rc 2) — same advice either way.
        let r50 = "Unable to stat local media path: GetFileAttributesEx D:\\item\\ai-git\\.tmp\\laneC\\lfs-probe\\H3\\.git\\lfs\\objects\\00\\00\\0000000000000000000000000000000000000000000000000000000000000000: The system cannot find the file specified.\n";
        assert_eq!(
            classify_run(LfsVerb::Push, Some(2), "", r50),
            LfsRunOutcome::Failed(LfsFailure::MissingLocalObject)
        );
    }
    #[test]
    fn classifies_smudge_failure_and_recovers_path() {
        // logs/s54.err verbatim, rc 128.
        let s54 = "Downloading big.bin (700 B)\nError downloading object: big.bin (e8bdbb1): Smudge error: Error downloading big.bin (e8bdbb1f54e11d58e9ff49ce7f7e1b4b3874327609f7b858fe5817cdba4aaecf): batch request: missing protocol: \"\"\n\nErrors logged to 'D:\\item\\ai-git\\.tmp\\laneC\\lfs-probe\\A\\.git\\lfs\\logs\\20261210T183116.9182131.log'.\nUse `git lfs logs last` to view the log.\nerror: external filter 'git-lfs filter-process' failed\nfatal: big.bin: smudge filter lfs failed\n";
        // Note "Downloading big.bin (700 B)" is an unrelated anchor; the
        // smudge anchors must still win over the batch-request line inside
        // the wrapped message (priority = explained before generic).
        match classify_run(LfsVerb::Checkout, Some(128), "", s54) {
            LfsRunOutcome::Failed(LfsFailure::SmudgeFailed { path }) => {
                assert_eq!(path.as_deref(), Some("big.bin"));
            }
            other => panic!("expected SmudgeFailed, got {other:?}"),
        }
    }
    #[test]
    fn classifies_hook_spawn_failure() {
        // logs/e03.err verbatim, rc 1.
        let e03 = "error: cannot spawn .git/hooks/post-checkout: No such file or directory\n";
        assert_eq!(
            classify_run(LfsVerb::Checkout, Some(1), "", e03),
            LfsRunOutcome::Failed(LfsFailure::HookSpawnFailed)
        );
    }
    #[test]
    fn measured_success_shapes_classify_complete_but_verify_cache_rule() {
        // logs/s119: fetch rc 0, stderr only the ref line. Complete *textually*
        // — the module doc's cache re-list rule is the object-level proof.
        assert_eq!(
            classify_run(
                LfsVerb::Fetch,
                Some(0),
                "",
                "Fetching reference refs/heads/main\n"
            ),
            LfsRunOutcome::Complete
        );
        // logs3/r42: pull success, both streams empty, rc 0.
        assert_eq!(
            classify_run(LfsVerb::Pull, Some(0), "", ""),
            LfsRunOutcome::Complete
        );
        // logs/s118 with rc *recorded 0* is NOT Complete — pinned above in
        // classifies_not_initialised_even_at_rc_zero.
    }
    #[test]
    fn unknown_failure_catches_unclassified_nonzero_rc() {
        let o = classify_run(LfsVerb::Other, Some(3), "", "some future git-lfs error\n");
        match o {
            LfsRunOutcome::Failed(LfsFailure::Unknown { rc, raw }) => {
                assert_eq!(rc, Some(3));
                assert_eq!(raw, "some future git-lfs error");
            }
            other => panic!("expected Unknown, got {other:?}"),
        }
        // rc 0 with no anchors is Complete (universal rule; no measured
        // success fixture contradicts it — see LfsPlan::PushObjectIds note).
        assert_eq!(
            classify_run(LfsVerb::Push, Some(0), "", ""),
            LfsRunOutcome::Complete
        );
    }
    #[test]
    fn anchored_parsers_ignore_repo_content_echoes() {
        // AGENT-RULES anchoring falsifier: a hook printing the anchors as
        // *indented data* (e.g. a cat of a log file) must not flip verdicts.
        let fake_stdout = "hook said:\n  Git LFS upload failed:\n    (missing) x.bin (deadbeef)\n";
        assert_eq!(
            classify_run(LfsVerb::Push, Some(0), fake_stdout, ""),
            LfsRunOutcome::Complete,
            "indented look-alikes are not line-start anchors"
        );
    }
    #[test]
    fn missing_exit_status_is_cancelled_not_complete_or_unknown() {
        // Falsifier for the spawn layer: `rc: None` (child killed before it
        // reported) must never fold into Complete, and must not masquerade as
        // an explainable failure either. No measured git-lfs log produces
        // this — it is the killed-child shape the *runner* synthesises.
        assert_eq!(
            classify_run(LfsVerb::Fetch, None, "", ""),
            LfsRunOutcome::Cancelled
        );
        assert_eq!(
            classify_run(
                LfsVerb::Push,
                None,
                "",
                "Uploading LFS objects: 100% (1/1)\n"
            ),
            LfsRunOutcome::Cancelled,
            "a stray progress line is not an anchor; no exit status => Cancelled"
        );
        // Anchors still outrank the missing status: a captured kill *with* an
        // upload-failure header stays Partial (verdict beats process fate).
        let o = classify_run(
            LfsVerb::Push,
            None,
            "Git LFS upload failed:\n  (missing) a.bin (aa744ec9b79bc1dfdcffd1aa72710e226039ede91eed8d701fa8d8bfd65f3a57)\n",
            "",
        );
        assert!(matches!(o, LfsRunOutcome::Partial { .. }), "got {o:?}");
    }

    // ---- include-list addressability (m33-lfsprobe p2/p3, m9, m13) --------
    #[test]
    fn include_refuses_the_four_measured_ambiguities() {
        // m9-include.txt: `-I 'c,ma/a,b.bin'` printed 0 rows while both
        // `c,ma/` children printed one row each — the comma is the separator.
        assert!(!include_addressable(&repo_path("c,ma/a,b.bin")));
        // m13-glob.txt: `--include=a[b].bin` matched the file `ab.bin` — a
        // bracket pair is a character class, so it selects a *different* path.
        assert!(!include_addressable(&repo_path("only[open/a.txt")));
        // m13-glob.txt: the tracked path `axq.bin` was matched by
        // `--include=a?q.bin`. Measured through plumbing, because neither the
        // filesystem nor git's index on Windows will hold a literal `?`.
        assert!(!include_addressable(&repo_path("qmark?.txt")));
        // m13b-literal.txt: the tracked name `a*b.bin` was matched by
        // `--include=a*b.bin` *and* by `ab.bin` and `a]b.bin`, rc 0. A star
        // over-selects and crosses `/` (m9: `only*` reached `only[open/a.txt`).
        assert!(!include_addressable(&repo_path("a*b.bin")));
        // Every other character the probe repos could produce matched itself,
        // so refusing it would be pure invention (and would exclude CJK names,
        // the single most likely kind of real LFS file name).
        for ok in [
            "sp dir/中 文 'q'.bin", // space + CJK + quote
            "br]k/y{1}.bin",        // `]`, `{`, `}` are literals here
            "!bang.bin",            // no negation in an include list
            "b2.bin",
        ] {
            assert!(
                include_addressable(&repo_path(ok)),
                "{ok} must be addressable"
            );
        }
        // `\` is the one meaning-changing character that is *not* refused:
        // m13c-escape.txt shows no spelling reaches `back\slash.bin`, so a
        // refusal could not name a rename that works. Pinned here so the
        // exclusion stays a decision rather than an oversight.
        assert!(
            include_addressable(&repo_path("back\\slash.bin")),
            "backslash is excluded from the deny list on purpose"
        );
        // `c,ma/plain.bin` is deliberately absent from the list above: it is a
        // real file whose *directory* carries the comma, and it is refused too.
        // Refusal is per-path but the whole scope goes down with it, because the
        // comma splits the joined value and the rest of the selection then
        // transfers without it (see [`include_addressable`]).
        assert!(!include_addressable(&repo_path("c,ma/plain.bin")));
        // The deny list is exactly the measured set — an extra character would
        // silently shrink what users can select, a missing one a silent misfire.
        assert_eq!(LFS_INCLUDE_UNADDRESSABLE_CHARS, ['[', '?', '*', ',']);
        assert_eq!(LFS_INCLUDE_SEPARATOR, ',');
    }
    #[test]
    fn first_unaddressable_names_the_offender_not_just_a_flag() {
        let paths = [
            repo_path("a.bin"),
            repo_path("b,2.bin"),
            repo_path("c?.bin"),
        ];
        let bad = first_unaddressable_path(&paths).expect("one offender");
        assert_eq!(
            bad.as_str(),
            "b,2.bin",
            "first offender, so the panel can name it"
        );
        assert_eq!(first_unaddressable_path(&paths[..1]), None);
        assert_eq!(first_unaddressable_path(&[]), None);
        // A star offender reaches the same path, so the panel's sentence names
        // the file rather than the character class.
        let starred = [repo_path("a.bin"), repo_path("im*g[1].bin")];
        assert_eq!(
            first_unaddressable_path(&starred).map(|p| p.as_str()),
            Some("im*g[1].bin")
        );
    }
    #[test]
    fn include_join_is_one_argument_value() {
        // p3-B: a single `-I 'b2.bin,tiny.bin'` printed both rows; p3-A's two
        // `-I` flags printed only the last, so joining is the only spelling.
        let joined = join_include_list(&[repo_path("b2.bin"), repo_path("tiny.bin")]);
        assert_eq!(joined, "b2.bin,tiny.bin");
        // No trailing separator: git-lfs would read `b2.bin,` as a second,
        // empty pattern (`p2-single` printed the single row with no comma).
        assert_eq!(join_include_list(&[repo_path("b2.bin")]), "b2.bin");
        assert_eq!(join_include_list(&[]), "");
    }

    // ---- argv (m33-lfsprobe p4/p5/p7) ------------------------------------
    #[test]
    fn argv_fetch_all_matches_the_measured_dry_run_shape() {
        // m9-dry.txt: `git lfs fetch --dry-run --all` rc 0, stdout
        // `3 objects found, done.` — so fetch DOES have a preview, unlike pull.
        let argv = lfs_argv(&LfsPlan::FetchAll, true).expect("spawnable");
        assert_eq!(argv, ["fetch", "--dry-run", "--all"]);
        assert_eq!(
            lfs_argv(&LfsPlan::FetchAll, false).expect("spawnable"),
            ["fetch", "--all"]
        );
    }
    #[test]
    fn argv_fetch_paths_uses_a_single_include_argument() {
        let plan = LfsPlan::FetchPaths(vec![repo_path("b2.bin"), repo_path("tiny.bin")]);
        let argv = lfs_argv(&plan, true).expect("spawnable");
        assert_eq!(argv, ["fetch", "--dry-run", "--include=b2.bin,tiny.bin"]);
        // The `=` form is required, not stylistic. Measured (`m9-include-sep.txt`):
        // `--include b2.bin tiny.bin` treats the second path as a *revision* —
        // `Could not scan for Git LFS tree: error in \`git ls-tree\`: … Not a valid
        // object name tiny.bin`, rc 2. One joined argument cannot be re-split that
        // way, and cannot be pulled apart by a later `args.insert` either.
        assert_eq!(argv.len(), 3);
    }
    #[test]
    fn argv_pull_has_no_dry_run_and_no_all_flag() {
        // m9-dry.txt: `pull --dry-run` rc 127, `Error: unknown flag: --dry-run`.
        // Inventing the
        // flag "for symmetry" with fetch would fail at spawn time; here it
        // fails before argv exists.
        assert_eq!(
            lfs_argv(&LfsPlan::PullAll, true),
            Err(SpawnError::NoDryRun {
                verb: LfsVerb::Pull
            })
        );
        assert_eq!(
            lfs_argv(&LfsPlan::PullAll, false).expect("spawnable"),
            ["pull"]
        );
        assert_eq!(
            lfs_argv(&LfsPlan::PullPaths(vec![repo_path("b2.bin")]), false).expect("spawnable"),
            ["pull", "--include=b2.bin"]
        );
        assert_eq!(
            lfs_argv(&LfsPlan::PullPaths(vec![repo_path("b2.bin")]), true),
            Err(SpawnError::NoDryRun {
                verb: LfsVerb::Pull
            })
        );
    }
    #[test]
    fn argv_push_all_is_the_measured_flag_then_remote_order() {
        // m9-push.txt: `git lfs push --dry-run --all origin` rc 0.
        let plan = LfsPlan::PushAll {
            remote: "origin".to_string(),
        };
        assert_eq!(
            lfs_argv(&plan, true).expect("spawnable"),
            ["push", "--dry-run", "--all", "origin"]
        );
        assert_eq!(
            lfs_argv(&plan, false).expect("spawnable"),
            ["push", "--all", "origin"]
        );
    }
    #[test]
    fn argv_push_object_ids_is_remote_then_oids() {
        // m9-push.txt: `git lfs push --dry-run --object-id origin <cached-oid>`
        // rc 0. An *uncached* oid on the same argv is rc 2 `Unable to stat local
        // media path:` — which is why decide_push only ever puts a cache-cleared or
        // Unknown object on the list, never a locally-absent one.
        let plan = LfsPlan::PushObjectIds {
            remote: "origin".to_string(),
            oids: vec![OID_A.to_string(), OID_B.to_string()],
        };
        assert_eq!(
            lfs_argv(&plan, false).expect("spawnable"),
            ["push", "--object-id", "origin", OID_A, OID_B]
        );
    }
    #[test]
    fn argv_refuses_an_empty_oid_list_and_a_blank_remote() {
        // Measured (`m9-push.txt`): `--object-id origin` with no oid is rc 1
        // `At least one object ID must be supplied with --object-id`, and
        // "upload these objects" naming none is never what a caller meant.
        let empty = LfsPlan::PushObjectIds {
            remote: "origin".to_string(),
            oids: Vec::new(),
        };
        assert_eq!(lfs_argv(&empty, false), Err(SpawnError::EmptyOidList));
        // git-lfs resolves an omitted/blank positional *as a path* — the hazard
        // `validate_remote` exists for, so it must not reach argv either.
        for remote in ["", "   "] {
            let plan = LfsPlan::PushAll {
                remote: remote.to_string(),
            };
            assert_eq!(lfs_argv(&plan, false), Err(SpawnError::MissingRemote));
        }
    }
    #[test]
    fn argv_refuses_unaddressable_paths_even_when_the_gate_was_skipped() {
        // The decision layer refuses first, but a caller that builds a plan by
        // hand must not be able to smuggle a comma or glob into argv: the run
        // would exit 0 (`p2-comma`) and classify as Complete.
        let plan = LfsPlan::FetchPaths(vec![repo_path("b2.bin"), repo_path("c,ma/a,b.bin")]);
        let err = lfs_argv(&plan, false).expect_err("must refuse");
        assert_eq!(
            err,
            SpawnError::UnaddressablePath {
                path: "c,ma/a,b.bin".to_string()
            }
        );
        assert_eq!(
            err.value(),
            Some("c,ma/a,b.bin"),
            "the panel names the file"
        );
        let glob = LfsPlan::PullPaths(vec![repo_path("qmark?.txt")]);
        assert_eq!(
            lfs_argv(&glob, false),
            Err(SpawnError::UnaddressablePath {
                path: "qmark?.txt".to_string()
            })
        );
    }
    #[test]
    fn spawn_error_keys_are_declared_and_all_are_invalid_args() {
        // Falsifier for the copy audit: every key below must exist in
        // engineMessages (check-i18n scans Rust match arms).
        assert_eq!(
            SpawnError::NoDryRun {
                verb: LfsVerb::Pull
            }
            .message_key(),
            "lfs.spawn.no_dry_run"
        );
        assert_eq!(
            SpawnError::EmptyOidList.message_key(),
            "lfs.spawn.empty_oid_list"
        );
        assert_eq!(
            SpawnError::UnaddressablePath {
                path: "a".to_string()
            }
            .message_key(),
            "lfs.plan.unaddressable_scope"
        );
        assert_eq!(
            SpawnError::MissingRemote.message_key(),
            "lfs.spawn.missing_remote"
        );
        // None of these is a repository/network fault: blaming the remote or
        // the network would send the user to fix the wrong thing.
        for err in [
            SpawnError::NoDryRun {
                verb: LfsVerb::Pull,
            },
            SpawnError::EmptyOidList,
            SpawnError::UnaddressablePath {
                path: "a".to_string(),
            },
            SpawnError::MissingRemote,
        ] {
            assert_eq!(err.code(), crate::ports::E_INVALID_ARGS, "{err:?}");
        }
        assert_eq!(
            PlanReason::UnaddressableScope {
                path: "a,b.bin".to_string()
            }
            .message_key(),
            "lfs.plan.unaddressable_scope"
        );
        assert_eq!(
            PlanReason::UnresolvedPushOids.message_key(),
            "lfs.plan.push_oids_unresolved"
        );
    }

    // ---- scope-level refusals --------------------------------------------
    #[test]
    fn scoped_fetch_refuses_instead_of_broadening_or_guessing() {
        // b2.bin genuinely needs the object, so the decision *would* transfer;
        // the comma-path elsewhere in the selection is what makes the argv
        // wrong, and the refusal keeps the honest answer "nothing was moved".
        let gauges = vec![gauge_path(
            repo_path("b2.bin"),
            Some(pointer_bytes(OID_A, 700).as_bytes()),
            true,
            Some(OID_A),
            Some(&LocalCache::default()),
            FilterAttribution::Unknown,
        )];
        let scope = Scope::Paths(vec![repo_path("b2.bin"), repo_path("c,ma/a,b.bin")]);
        let d = decide_fetch(&gate_ok(), &gauges, &scope, false);
        assert!(!d.allowed);
        assert_eq!(d.plan, None);
        assert_eq!(
            d.reason,
            PlanReason::UnaddressableScope {
                path: "c,ma/a,b.bin".to_string()
            },
            "the refusal names the file the user has to deselect"
        );
        assert!(
            !d.degraded_to_pointer_only,
            "this is not the DESIGN :453 LFS-unusable degrade; LFS works fine"
        );
        assert_eq!(
            d.entries.len(),
            1,
            "the panel still shows what the user picked"
        );
        assert_eq!(
            d.bytes_at_stake, 0,
            "a refusal quotes no bytes — the transfer control would otherwise \
             promise 700 bytes that never move"
        );
        assert_eq!(d.reason.message_key(), "lfs.plan.unaddressable_scope");
    }
    #[test]
    fn scoped_fetch_is_refused_for_pull_too_and_scope_all_is_unaffected() {
        let gauges = vec![gauge_path(
            repo_path("b2.bin"),
            Some(pointer_bytes(OID_A, 700).as_bytes()),
            true,
            Some(OID_A),
            Some(&LocalCache::default()),
            FilterAttribution::Unknown,
        )];
        let scope = Scope::Paths(vec![repo_path("b2.bin"), repo_path("only[open/a.txt")]);
        let d = decide_pull(&gate_ok(), &gauges, &scope);
        assert_eq!(
            d.reason,
            PlanReason::UnaddressableScope {
                path: "only[open/a.txt".to_string()
            }
        );
        // The same repository, asked for everything, has no comma problem:
        // `--all` carries no path list, so the refusal must not leak into it.
        let all = decide_fetch(&gate_ok(), &gauges, &Scope::All, false);
        assert!(all.allowed);
        assert_eq!(all.plan, Some(LfsPlan::FetchAll));
        // And an addressable selection of the same files still plans normally.
        let clean = decide_fetch(
            &gate_ok(),
            &gauges,
            &Scope::Paths(vec![repo_path("b2.bin"), repo_path("br]k/y{1}.bin")]),
            false,
        );
        assert!(clean.allowed, "the deny list is not a general gloom");
        assert_eq!(
            clean.plan,
            Some(LfsPlan::FetchPaths(vec![
                repo_path("b2.bin"),
                repo_path("br]k/y{1}.bin")
            ]))
        );
    }
    #[test]
    fn scoped_push_names_objects_rather_than_uploading_everything() {
        // Falsifier for the old behaviour: a one-file push that returned
        // `--all` would push every reachable object to a shared remote —
        // visible to everyone the remote is shared with, and not retractable.
        let gauges = vec![
            gauge_path(
                repo_path("b2.bin"),
                Some(&[7u8; 4096][..]),
                true,
                Some(OID_A),
                Some(&LocalCache::default()),
                FilterAttribution::Unknown,
            ),
            gauge_path(
                repo_path("tiny.bin"),
                Some(&[9u8; 4096][..]),
                true,
                Some(OID_B),
                Some(&LocalCache::default()),
                FilterAttribution::Unknown,
            ),
        ];
        let d = decide_push(
            &gate_ok(),
            &gauges,
            &Scope::Paths(vec![repo_path("b2.bin"), repo_path("tiny.bin")]),
            "origin".to_string(),
        );
        assert!(d.allowed);
        let plan = d.plan.clone().expect("a plan");
        match &plan {
            LfsPlan::PushObjectIds { remote, oids } => {
                assert_eq!(remote, "origin");
                // Sorted, so the argv is deterministic for the audit record.
                assert_eq!(oids, &[OID_B.to_string(), OID_A.to_string()]);
            }
            other => panic!("expected an oid-scoped push, got {other:?}"),
        }
        // The plan is exactly spawnable — no adapter-side invention needed.
        assert_eq!(
            lfs_argv(&plan, true).expect("spawnable"),
            ["push", "--dry-run", "--object-id", "origin", OID_B, OID_A]
        );
    }
    #[test]
    fn scoped_push_dedups_a_shared_oid_without_calling_it_loss() {
        // Measured in the probe repo: three files share one oid, so a distinct-
        // oid count below the path count is the *normal* case, not a refusal.
        let gauge = |name: &str| {
            gauge_path(
                repo_path(name),
                Some(&[7u8; 4096][..]),
                true,
                Some(OID_A),
                Some(&LocalCache::default()),
                FilterAttribution::Unknown,
            )
        };
        let d = decide_push(
            &gate_ok(),
            &[gauge("a.bin"), gauge("b.bin"), gauge("c.bin")],
            &Scope::Paths(vec![
                repo_path("a.bin"),
                repo_path("b.bin"),
                repo_path("c.bin"),
            ]),
            "origin".to_string(),
        );
        assert_eq!(
            d.plan,
            Some(LfsPlan::PushObjectIds {
                remote: "origin".to_string(),
                oids: vec![OID_A.to_string()],
            })
        );
        assert_eq!(d.entries.len(), 3, "one entry per path the user selected");
    }
    #[test]
    fn scoped_push_refuses_when_an_object_id_is_unknown() {
        // Widening to `--all` here would be the worst available answer: it
        // "succeeds" by uploading other people's history.
        let needing = gauge_path(
            repo_path("big.bin"),
            Some(&[7u8; 4096][..]),
            true,
            None, // tracked, real bytes, but no listing oid ⇒ oid unknown
            Some(&LocalCache::default()),
            FilterAttribution::Unknown,
        );
        assert_eq!(needing.object_id, None, "fixture precondition");
        let known = gauge_path(
            repo_path("b2.bin"),
            Some(&[7u8; 4096][..]),
            true,
            Some(OID_A),
            Some(&LocalCache::default()),
            FilterAttribution::Unknown,
        );
        let d = decide_push(
            &gate_ok(),
            &[needing, known],
            &Scope::Paths(vec![repo_path("big.bin"), repo_path("b2.bin")]),
            "origin".to_string(),
        );
        assert!(!d.allowed);
        assert_eq!(d.plan, None);
        assert_eq!(d.reason, PlanReason::UnresolvedPushOids);
        assert_eq!(d.bytes_at_stake, 0, "nothing is promised for nothing");
        assert_eq!(d.entries.len(), 2, "the panel still shows both selections");
    }
    #[test]
    fn scoped_push_ignores_non_lfs_paths_when_resolving_oids() {
        // An ordinary file in the selection has no oid by definition; it must
        // not veto the push of the LFS file sitting next to it.
        let lfs_file = gauge_path(
            repo_path("b2.bin"),
            Some(&[7u8; 4096][..]),
            true,
            Some(OID_A),
            Some(&LocalCache::default()),
            FilterAttribution::Unknown,
        );
        let plain = gauge_path(
            repo_path("README.md"),
            Some(b"# hi".as_slice()),
            false,
            None,
            Some(&LocalCache::default()),
            FilterAttribution::Unknown,
        );
        let d = decide_push(
            &gate_ok(),
            &[lfs_file, plain],
            &Scope::Paths(vec![repo_path("b2.bin"), repo_path("README.md")]),
            "origin".to_string(),
        );
        assert!(d.allowed);
        assert_eq!(
            d.plan,
            Some(LfsPlan::PushObjectIds {
                remote: "origin".to_string(),
                oids: vec![OID_A.to_string()],
            })
        );
        assert_eq!(
            d.entries
                .iter()
                .find(|e| e.path.as_str() == "README.md")
                .expect("both selected paths are listed")
                .action,
            EntryAction::NotLfsTracked,
            "looked up by path: `entries` is sorted, so an index here would \
             silently track sort order rather than the intent"
        );
    }
    #[test]
    fn unscoped_push_still_uses_all() {
        // `Scope::All` is the scope where "everything reachable" *is* the ask,
        // so the oid precision above must not apply there.
        let d = decide_push(
            &gate_ok(),
            &[gauge_path(
                repo_path("big.bin"),
                Some(&[7u8; 4096][..]),
                true,
                None,
                Some(&LocalCache::default()),
                FilterAttribution::Unknown,
            )],
            &Scope::All,
            "origin".to_string(),
        );
        assert_eq!(
            d.plan,
            Some(LfsPlan::PushAll {
                remote: "origin".to_string()
            })
        );
    }

    // ---- status page row budget -------------------------------------------
    #[test]
    fn the_status_page_budget_is_the_arithmetic_it_claims() {
        // The constant's doc is a derivation, so the arithmetic in it is
        // asserted here: a page must fit in half of the 1 MiB message budget
        // at the 128-byte worst-case row width it prices, and it must be one
        // head-read chunk so the cap never invents a second chunking shape.
        const MESSAGE_BUDGET_BYTES: usize = 1_048_576;
        const WORST_ROW_BYTES: usize = 128;
        assert_eq!(
            LFS_STATUS_PAGE_MAX_PATHS,
            MESSAGE_BUDGET_BYTES / WORST_ROW_BYTES / 2
        );
        assert_eq!(LFS_STATUS_PAGE_MAX_PATHS, LFS_HEAD_READ_CHUNK_MAX_PATHS);
        assert_eq!(
            LFS_STATUS_PAGE_MAX_PATHS * WORST_ROW_BYTES,
            MESSAGE_BUDGET_BYTES / 2
        );
    }

    #[test]
    fn a_full_status_page_is_marked_truncated() {
        assert!(!status_page_truncated(LFS_STATUS_PAGE_MAX_PATHS - 1));
        assert!(status_page_truncated(LFS_STATUS_PAGE_MAX_PATHS));
        assert!(status_page_truncated(LFS_STATUS_PAGE_MAX_PATHS + 1));
    }

    #[test]
    fn an_upper_case_pointer_oid_finds_the_lower_case_cache_entry() {
        // The reachable shape for a re-spelled oid is one that round-tripped
        // through the wire (`PushObjectIds` oids, then the delivery check), not a
        // scanned pointer — `domain::lfs` refuses an upper-case pointer as
        // malformed. The storage layout git-lfs writes is lower-case, so that is
        // what the index holds and what a miss must be re-spelled against.
        let cache = LocalCache::from_object_paths([format!(".git/lfs/objects/e8/bd/{OID_A}")]);
        assert!(cache.has(&OID_A.to_ascii_uppercase()));
        assert_eq!(cache.len(), 1); // the index itself stays single-spelled
        assert!(!cache.has(&OID_B.to_ascii_uppercase()));
    }

    // ---- attribution (probe .tmp/laneA-attr-1213) --------------------------
    #[test]
    fn filter_values_classify_onto_the_measured_answer_set() {
        // The four values are the verbatim answers captured in
        // `.tmp/laneA-attr-1213/out2.bin` (`lfs`/`unset`/`unspecified`/`set`);
        // `true`/`false` are what literal `filter=<bool>` rules echo back;
        // anything else — a future git value — must NOT be folded toward a
        // known tag.
        assert_eq!(classify_filter_value("lfs"), FilterAttribution::Lfs);
        assert_eq!(classify_filter_value("unset"), FilterAttribution::Unset);
        assert_eq!(
            classify_filter_value("unspecified"),
            FilterAttribution::Unspecified
        );
        assert_eq!(classify_filter_value("set"), FilterAttribution::NotLfs);
        assert_eq!(classify_filter_value("true"), FilterAttribution::NotLfs);
        assert_eq!(classify_filter_value("false"), FilterAttribution::NotLfs);
        // Case is part of the answer: git matches attribute values exactly,
        // and an answer this lane does not recognise says "unknown", not
        // "probably lfs".
        assert_eq!(classify_filter_value("LFS"), FilterAttribution::Unknown);
        assert_eq!(classify_filter_value(""), FilterAttribution::Unknown);
        assert_eq!(
            classify_filter_value("git-lfs"),
            FilterAttribution::Unknown,
            "a driver *named* git-lfs is not the `filter=lfs` value git-lfs \
             itself writes — this lane refuses to infer the intent"
        );
    }

    #[test]
    fn tracked_by_lfs_joins_rule_and_bytes_and_refuses_lies() {
        let bytes_pointer = pointer_bytes(OID_A, 700);
        let plain = b"fn main() {}";
        let g = |worktree: Option<&[u8]>, tracked: bool, attribution| {
            gauge_path(
                repo_path("x.bin"),
                worktree,
                tracked,
                Some(OID_A),
                None,
                attribution,
            )
        };
        // Rule yes + corroborating/neutral bytes ⇒ yes.
        assert_eq!(
            tracked_by_lfs(&g(
                Some(bytes_pointer.as_bytes()),
                true,
                FilterAttribution::Lfs
            )),
            Some(true),
            "pointer bytes under an lfs rule are the rule working"
        );
        assert_eq!(
            tracked_by_lfs(&g(Some(&[0u8; 2048][..]), true, FilterAttribution::Lfs)),
            Some(true),
            "a materialised file under an lfs rule is its smudged form"
        );
        assert_eq!(
            tracked_by_lfs(&g(None, true, FilterAttribution::Lfs)),
            Some(true),
            "a tracked-deleted lfs path is still an lfs path"
        );
        // Rule yes + the listing's silent-omission kind word ⇒ contradiction,
        // not a yes (logs/s130+s133 asymmetry: ls-files omitted the path even
        // though the rule matches, so `NotLfsTracked` here is evidence too).
        assert_eq!(
            tracked_by_lfs(&g(Some(plain.as_slice()), false, FilterAttribution::Lfs)),
            None,
            "rule says lfs, kind says not-tracked — show the contradiction"
        );
        // Rule no + kind no ⇒ the only licensed no.
        for denied in [
            FilterAttribution::Unspecified,
            FilterAttribution::Unset,
            FilterAttribution::NotLfs,
        ] {
            assert_eq!(
                tracked_by_lfs(&g(Some(plain.as_slice()), false, denied)),
                Some(false),
                "both sources deny for {denied:?}"
            );
        }
        // Rule no + bytes/claim yes ⇒ refuse in BOTH directions.
        assert_eq!(
            tracked_by_lfs(&g(
                Some(bytes_pointer.as_bytes()),
                false,
                FilterAttribution::Unspecified
            )),
            None,
            "pointer bytes under no rule are MalformedPointer's contradiction"
        );
        assert_eq!(
            tracked_by_lfs(&g(
                Some(&[0u8; 2048][..]),
                true,
                FilterAttribution::Unspecified
            )),
            None,
            "Materialised embeds the tracked-set claim; a no-rule must not veto it away"
        );
        assert_eq!(
            tracked_by_lfs(&g(None, true, FilterAttribution::Unset)),
            None,
            "Absent conflates tracked-deleted with never-known — no veto"
        );
        // Unavailable attribution never becomes a verdict.
        assert_eq!(
            tracked_by_lfs(&g(
                Some(plain.as_slice()),
                false,
                FilterAttribution::Unknown
            )),
            None,
            "\"could not ask\" is never \"no\""
        );
    }

    #[test]
    fn attribution_rides_the_gauge_without_touching_kind() {
        // The attribute lane is a word alongside, never a rewrite: the same
        // bytes+listing must gauge to the same kind/object under every
        // attribution, or this lane would be re-introducing rule-over-bytes
        // ordering the ledger forbids.
        let bytes = pointer_bytes(OID_A, 700);
        let base = gauge_path(
            repo_path("x.bin"),
            Some(bytes.as_bytes()),
            false,
            None,
            None,
            FilterAttribution::Unspecified,
        );
        for other in [
            FilterAttribution::Lfs,
            FilterAttribution::NotLfs,
            FilterAttribution::Unset,
            FilterAttribution::Unknown,
        ] {
            let with = gauge_path(
                repo_path("x.bin"),
                Some(bytes.as_bytes()),
                false,
                None,
                None,
                other,
            );
            assert_eq!(with.attribution, other);
            assert_eq!(with.kind, base.kind);
            assert_eq!(with.object, base.object);
        }
    }
}
