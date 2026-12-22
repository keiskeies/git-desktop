use super::ids::RepoPath;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One (path, stage) row in the Commit panel. A file modified in both index and
/// worktree legitimately produces two rows (DESIGN.md M1 Step 5 / 2.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Staged,
    Unstaged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    TypeChanged,
    /// Untracked file: shown under the Unversioned Files node.
    Untracked,
    /// Index stage 1/2/3 present (UU / AA / DU ...).
    Conflict,
}

impl ChangeKind {
    /// IDEA status column: M / A / D / R / T / U / !.
    pub const fn badge(self) -> &'static str {
        match self {
            Self::Added => "A",
            Self::Modified => "M",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::TypeChanged => "T",
            Self::Untracked => "U",
            Self::Conflict => "!",
        }
    }

    /// Tracked changes can be committed; untracked files need `git add` first.
    pub const fn needs_add(self) -> bool {
        matches!(self, Self::Untracked)
    }

    pub const fn blocks_commit(self) -> bool {
        matches!(self, Self::Conflict)
    }

    pub const fn is_added(self) -> bool {
        matches!(self, Self::Added)
    }
}

/// Per-file line counts attached to a status row. `None` means "git refuses to
/// tell us", never "zero lines": a binary file prints `-\t-\t<path>` in numstat
/// output (`.tmp/probe72.log` §Q2), and an untracked path appears in no numstat
/// variant at all (probe72 §Q3), so it honestly has no number. The UI must
/// render nothing rather than `+0 -0` — a fake zero reads as "this file does
/// not change", which the standing rule 绿色不许撒谎 / D44③ forbids.
///
/// Provenance of the whole scheme is `.tmp/probe72.log` (row formats and
/// stage attribution), `.tmp/probe81.log` §A + `.tmp/probe84.log` (conflict
/// rows and the cost of detecting them) and `.tmp/probe74.log` (unborn HEAD).
/// See `parse_numstat_z` and `GitRead::change_counts` for the measured details.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Change {
    pub path: RepoPath,
    pub kind: ChangeKind,
    pub stage: Stage,
    /// Added lines vs the side this row's stage compares against; `None` = no
    /// honest number (binary, or counts unavailable from this lane).
    pub additions: Option<u64>,
    /// Deleted lines; `None` under the same conditions as `additions`.
    pub deletions: Option<u64>,
    /// For [`ChangeKind::Renamed`] on the staged side, the path the file was moved
    /// *from*; `None` for every other row.
    ///
    /// A rename is one change but two index entries, and this row is keyed by the
    /// destination only. Without the source the commit lane cannot tell "the file
    /// is now called `b`" from "`b` is new and `a` is untouched", so a path-scoped
    /// commit writes `b` and leaves `a` in the new tree — a file the user just
    /// renamed reappears one commit later. Measured as
    /// `ls-tree = new.txt old.txt other.txt seed.txt` after a subset revert of a
    /// rename (`.tmp/r41-diag.log`).
    ///
    /// `None` is honest, not assumed: the worktree side has no rename status at all
    /// (a plain `mv` is a deletion plus an untracked file until something stages the
    /// pair), and an unstaged edit of a staged rename is `M` on the new path.
    /// `.tmp/r41-rnprobe/probe.sh` §C1/C2/C4 against git 2.56.0.windows.2.
    pub old_path: Option<RepoPath>,
    /// Which of the seven unmerged states a [`ChangeKind::Conflict`] row is in;
    /// `None` for every non-conflict row, and for a conflict row whose producer
    /// could not name the state.
    ///
    /// Placed after `old_path` on purpose: `Change`'s derived `Ord` is the
    /// lexicographic order of the fields in declaration order, and both lanes sort
    /// the resulting vector (`gix.rs` sorts the whole row, `git2.rs` sorts path then
    /// kind). Appending keeps the `(path, kind, stage)` prefix — the order the Commit
    /// panel is specified on — untouched, so this field cannot reshuffle the tree.
    ///
    /// `None` is a real state, not a placeholder: it is what a lane that reports
    /// conflicts as a bare path set still has to return, and the UI downgrades to the
    /// plain conflict badge rather than inventing a qualifier.
    pub conflict: Option<ConflictState>,
    /// This row is a gitlink — a submodule mount — rather than a blob.
    ///
    /// The fact exists in exactly two places, one per lane that can emit such a row:
    /// the `sub` column of a porcelain v2 `1`/`2` record, `N...` for an ordinary entry
    /// and starting with `S` for a submodule (measured on git 2.56 against the blob in
    /// the same output — `1 .M N... 100644 … blob.txt` next to `1 .M SCM. 160000 …
    /// mods`, plus `S.MU` / `S..U` for a mount with its own dirty or unmerged state and
    /// `1 M. S... 160000 …` for a *staged* bump; `.tmp/checkoutprobe-1213/matrix15.log`
    /// P4/P5, `matrix16.log` Q3, `matrix13.log` M3), and the index entry mode `160000`
    /// the libgit2 staged lane reads. Nothing else in the row survives to say it: the
    /// model keeps no mode field, and `XY` reads identically for the two.
    ///
    /// It is kept because the two behave oppositely where it matters. A mount is never
    /// work a superproject switch destroys — measured rc=0 for a dirty mount whose
    /// gitlink the target also bumps, unstaged (`matrix15.log` P3, `matrix14.log` N2,
    /// `matrix12.log` L3) *and* staged (`matrix16.log` Q1, where the switch silently
    /// drops the staged bump) — while the dirty blob beside it is what git names in its
    /// refusal (`matrix15.log` P1 rc=1 「would be overwritten」). Even a mount that is no
    /// longer a checkout, `.git` deleted with work left inside, still switches (N2).
    /// Without this flag the checkout pre-check cannot tell them apart and would offer
    /// to stash, discard or rename a submodule checkout, which the recovery dialog must
    /// never do (DESIGN.md 2.10.4).
    ///
    /// Appended after `conflict` for the reason documented there: derived `Ord` is
    /// field order, both lanes sort the vector, and appending keeps the
    /// `(path, kind, stage)` prefix the Commit panel is specified on.
    pub submodule: bool,
}

impl Change {
    /// Counts start as `None`; the session attaches them in its scan methods
    /// (`RepoSession::snapshot` / `RepoSession::refresh_paths`) via one numstat call
    /// per stage (2 spawns total per scan, never a per-file loop — the measured costs
    /// in [`crate::ports::GitRead::change_counts`] are per *stage*, so a loop over
    /// files would multiply them). Attaching happens before the rows are published,
    /// not inside `build_snapshot`, so a snapshot replayed from the change cache
    /// carries the same prices as the one the scan emitted.
    pub fn new(path: RepoPath, kind: ChangeKind, stage: Stage) -> Self {
        Self {
            path,
            kind,
            stage,
            additions: None,
            deletions: None,
            old_path: None,
            conflict: None,
            submodule: false,
        }
    }

    /// Attach the unmerged state. Same builder reasoning as
    /// [`Change::with_old_path`]: only a producer that reads the stage set or git's
    /// code has the value, and every other call site would pass `None`.
    pub fn with_conflict(mut self, conflict: ConflictState) -> Self {
        self.conflict = Some(conflict);
        self
    }

    /// Attach the rename source. Kept as a builder instead of a fourth `new`
    /// parameter because only the two lanes that can *see* a rename have the value
    /// (`GitWrite::staged_changes`, porcelain v2 `2` records); every other row
    /// producer would pass `None` at the call site.
    pub fn with_old_path(mut self, old_path: RepoPath) -> Self {
        self.old_path = Some(old_path);
        self
    }

    /// The rename source, when this row is a rename. Callers that must keep the
    /// pair together use this rather than matching on `kind`, so a row that lost
    /// its source (an older lane, a hand-built test row) degrades to the plain
    /// single-path behaviour instead of removing the wrong file.
    pub fn rename_pair(&self) -> Option<(&RepoPath, &RepoPath)> {
        match (self.kind, self.old_path.as_ref()) {
            (ChangeKind::Renamed, Some(old)) => Some((old, &self.path)),
            _ => None,
        }
    }

    /// Mark the row a gitlink. Only a producer that reads the `sub` column of a
    /// porcelain v2 record, or an index entry mode, has the value — see
    /// [`Change::submodule`] for the measured column.
    pub fn with_submodule(mut self) -> Self {
        self.submodule = true;
        self
    }

    pub fn key(&self) -> ChangeKey {
        ChangeKey {
            path: self.path.clone(),
            stage: self.stage,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ChangeKey {
    pub path: RepoPath,
    pub stage: Stage,
}

impl ChangeKey {
    pub fn new(path: RepoPath, stage: Stage) -> Self {
        Self { path, stage }
    }
}

/// Parse one `git diff [--cached] --numstat -z` payload (raw stdout bytes, not
/// text — see `CliGit::change_counts` for why the bytes must skip the locale
/// decode). `-z` framing means records are NUL-terminated with paths printed
/// raw, so neither the octal `core.quotePath` quoting nor the brace-collapse
/// rename form `dir/{a.rs => b.rs}` can mangle attribution (`.tmp/probe72.log`
/// §Q1/§Q2, both verified against git 2.56.0.windows.2).
///
/// Row layouts (measured, probe72 §Q2):
/// - normal:      `12\t3\tpath/to/file\0`
/// - binary:      `-\t-\tpath\0` — git refuses to count; maps to `(None, None)`
/// - rename:      `0\t0\t\0old/path\0new/path\0` — the counts token ends with
///   an empty path field and is followed by old then new; the NEW path wins,
///   matching the porcelain-v2 convention that a rename row is keyed by its
///   destination (`CliGit::push_xy`).
/// - conflict:    mid-merge, the worktree call prints the conflicted path twice
///   (`0\t0` for stage1→stage2, then the stage2→worktree delta; `.tmp/probe81.log`
///   §A prints `0\t0\tbase.txt` + `4\t0\tbase.txt`) and the staged call prints it
///   once as `0\t0`. A repeated path therefore collapses to its **last** row — a
///   totality rule, not a semantic choice: [`CliGit::unmerged_paths`] removes
///   conflicted paths from both sides before they reach a caller, because with
///   three index stages there is no committable delta for the number to describe.
///
/// One numstat answer for one `(path, stage)` pair: the added and deleted line
/// counts, each `None` when git refuses to guess it rather than when the answer
/// is zero (a binary file and an untracked path — see
/// [`crate::ports::GitRead::change_counts`] for the measurements).
///
/// This is the shape [`parse_numstat_z`] produces, what the read port returns,
/// and what lands on [`Change::additions`] / [`Change::deletions`]; naming it
/// keeps the four-slot tuple from being re-spelled at each hop, where a swap of
/// the two `Option<u64>`s would compile silently and read as an inverted diff.
pub type ChangeCountRow = (RepoPath, Stage, Option<u64>, Option<u64>);

/// Invalid UTF-8 paths are skipped: status rows built from porcelain v2 carry
/// the engine-decoded path, and a byte-for-byte mismatch must fall through to
/// "no number" rather than attach counts to the wrong row.
pub fn parse_numstat_z(bytes: &[u8], stage: Stage) -> Vec<ChangeCountRow> {
    let mut rows: BTreeMap<&str, (Option<u64>, Option<u64>)> = BTreeMap::new();
    let mut tokens = bytes.split(|b| *b == b'\0');
    while let Some(token) = tokens.next() {
        if token.is_empty() {
            continue; // trailing terminator, or a rename record's empty path slot
        }
        let mut fields = token.splitn(3, |b| *b == b'\t');
        let (Some(adds), Some(dels), Some(path)) = (fields.next(), fields.next(), fields.next())
        else {
            continue; // not `adds \t dels \t path` — cannot be trusted, skip
        };
        let (adds, dels) = (parse_count(adds), parse_count(dels));
        // A rename prints `adds\tdels\t\0` with an empty path slot; the two
        // following tokens are old and new path (probe72 §Q2 layout above).
        let path: &[u8] = if path.is_empty() {
            let old = tokens.next();
            let new = tokens.next();
            let _ = old; // attribution uses the new path; old is only skipped over
            match new {
                Some(new) if !new.is_empty() => new,
                _ => return finalize(rows, stage), // truncated frame: stop, keep what parsed
            }
        } else {
            path
        };
        let Ok(path) = std::str::from_utf8(path) else {
            continue;
        };
        rows.insert(path, (adds, dels));
    }
    finalize(rows, stage)
}

fn finalize(rows: BTreeMap<&str, (Option<u64>, Option<u64>)>, stage: Stage) -> Vec<ChangeCountRow> {
    rows.into_iter()
        .map(|(path, (adds, dels))| (RepoPath::from_git_output(path), stage, adds, dels))
        .collect()
}

/// numstat prints `-` where it will not guess (binary files, probe72 §Q2).
fn parse_count(field: &[u8]) -> Option<u64> {
    if field == b"-" {
        return None;
    }
    std::str::from_utf8(field).ok()?.parse().ok()
}

/// Parse `git ls-files -u -z` into the set of unmerged paths.
///
/// Row shape is `mode SP oid SP stage TAB path`, NUL-terminated, with one row
/// per stage of each conflicted path (`.tmp/probe81.log` §A) — so the set
/// collapses duplicates. Only the first tab is a separator: the stage field is
/// what precedes it, and everything after is the path verbatim (`-z` disables
/// quoting), which keeps a path containing tabs intact.
///
/// The set is used to *remove* counts, never to add them: an unmerged path has
/// no committable line total (git compares stage1→2 and stage2→worktree, not
/// the working file against either parent), so a number beside it would be a
/// statement about a diff that is not the one the user resolves.
pub fn parse_ls_files_u(bytes: &[u8]) -> std::collections::BTreeSet<RepoPath> {
    let mut paths = std::collections::BTreeSet::new();
    for row in bytes.split(|b| *b == b'\0') {
        // A bytes-predicate `split_once` is unstable on the pinned toolchain,
        // so the separator position is found explicitly.
        let Some(tab) = row.iter().position(|b| *b == b'\t') else {
            continue; // no stage/path separator: not an unmerged row
        };
        let path = &row[tab + 1..];
        if path.is_empty() {
            continue;
        }
        let Ok(path) = std::str::from_utf8(path) else {
            continue; // undecodable path: keep the counts rather than mis-key them
        };
        paths.insert(RepoPath::from_git_output(path));
    }
    paths
}

impl std::fmt::Display for ChangeKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let stage = match self.stage {
            Stage::Staged => "staged",
            Stage::Unstaged => "unstaged",
        };
        write!(f, "{stage}:{}", self.path)
    }
}

/// Status bar / tab summary counts. `total` intentionally counts rows while the
/// per-kind counters count distinct files (a MM file counts once per kind).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusSummary {
    pub added: usize,
    pub modified: usize,
    pub deleted: usize,
    pub renamed: usize,
    pub untracked: usize,
    pub conflicted: usize,
    pub total: usize,
}

impl StatusSummary {
    pub fn from_changes(changes: &[Change]) -> Self {
        let mut summary = Self {
            total: changes.len(),
            ..Self::default()
        };
        for change in changes {
            match change.kind {
                ChangeKind::Added => summary.added += 1,
                ChangeKind::Modified => summary.modified += 1,
                ChangeKind::Deleted => summary.deleted += 1,
                ChangeKind::Renamed => summary.renamed += 1,
                ChangeKind::TypeChanged => summary.modified += 1,
                ChangeKind::Untracked => summary.untracked += 1,
                ChangeKind::Conflict => summary.conflicted += 1,
            }
        }
        summary
    }

    pub fn is_clean(&self) -> bool {
        self.total == 0
    }
}

/// The unmerged-index state of a conflicted path — what git prints as a two-letter
/// code and, in its own words, as one of seven phrases.
///
/// **The state is a pure function of which index stages exist**, not of the
/// worktree. Measured on git 2.56.0.windows.2 by injecting every one of the seven
/// reachable stage subsets with `git update-index --add --index-info` and reading
/// both `status --porcelain=v2 -z` (the `u <XY>` record) and `ls-files -u`
/// (`.tmp/cstate-1212/measured.log`): stage set → code is 1→`DD`, 2→`AU`, 3→`UA`,
/// 12→`UD`, 13→`DU`, 23→`AA`, 123→`UU`, and each case was measured twice, once
/// with the file present in the worktree and once without, with identical codes
/// both times (`.tmp/cstate-1212/words.log` prints git's matching phrase per case).
/// That measurement is what lets the two read lanes agree by construction: the CLI
/// lane reads git's code directly, the gix lane sees only stage presence
/// ([`ConflictState::from_stages`]), and both arrive at the same variant because
/// there is nothing else for the code to depend on. The real merges in the same log
/// (`modify/modify`→`UU`, `add/add`→`AA`, `delete/modify`→`UD`,
/// `modify/delete`→`DU`) confirm the injected states are the ones a merge produces.
///
/// Variant names come from git's own phrases (measured: `both deleted`, `added by
/// us`, …) rather than from the letters, for the reason 2.10.4 gives: the wire
/// carries meaning, and the UI catalogue words it. [`Self::code`] still hands back
/// the letters for the places that legitimately want git's notation.
///
/// There is deliberately no "unknown" variant. The seven are exhaustive over the
/// stage subsets that git can put in an index — the empty set is not a conflict, and
/// a lane that cannot decide says so with `None` on [`Change::conflict`], which is
/// the same posture [`Change::additions`] takes for a count git refuses to give.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictState {
    /// Stages 1 only: the base exists and both sides removed the file (`DD`).
    BothDeleted,
    /// Stages 2 only: new on our side, absent from the base and theirs (`AU`).
    AddedByUs,
    /// Stages 3 only: the mirror of [`Self::AddedByUs`] (`UA`).
    AddedByThem,
    /// Stages 1+2: we kept and modified it, they deleted it (`UD`).
    DeletedByThem,
    /// Stages 1+3: they kept and modified it, we deleted it (`DU`).
    DeletedByUs,
    /// Stages 2+3: new on both sides with different content (`AA`).
    BothAdded,
    /// Stages 1+2+3: the base exists and both sides changed it (`UU`).
    BothModified,
}

impl ConflictState {
    /// All seven states, in the order of the measured stage table.
    ///
    /// Exhaustiveness lives here rather than in each caller's `match` so that a
    /// surface which must have a word for every state — the status column's label
    /// table above all — can iterate and prove coverage instead of trusting that its
    /// map happens to be complete. A missing entry there is a row silently rendered
    /// without a qualifier, which is exactly the failure this enum exists to remove.
    pub const ALL: [Self; 7] = [
        Self::BothDeleted,
        Self::AddedByUs,
        Self::AddedByThem,
        Self::DeletedByThem,
        Self::DeletedByUs,
        Self::BothAdded,
        Self::BothModified,
    ];

    /// The state named by an index stage set, where the three flags are "stage 1
    /// (base) / stage 2 (ours) / stage 3 (theirs) has an entry".
    ///
    /// `None` for the all-false case, which is not a conflict at all; the four
    /// single-stage and three two-stage subsets and the full set are the seven of
    /// the table above. Both read lanes reach a state through here or through
    /// [`Self::from_code`], and the `code_round_trips_the_measured_stage_table` test
    /// pins that the two functions describe one table rather than two.
    pub const fn from_stages(ancestor: bool, ours: bool, theirs: bool) -> Option<Self> {
        match (ancestor, ours, theirs) {
            (true, false, false) => Some(Self::BothDeleted),
            (false, true, false) => Some(Self::AddedByUs),
            (false, false, true) => Some(Self::AddedByThem),
            (true, true, false) => Some(Self::DeletedByThem),
            (true, false, true) => Some(Self::DeletedByUs),
            (false, true, true) => Some(Self::BothAdded),
            (true, true, true) => Some(Self::BothModified),
            // No stage entry means the path is simply not unmerged.
            (false, false, false) => None,
        }
    }

    /// The state named by git's two-letter code, as it appears in the `u` record of
    /// `status --porcelain=v2` and in the `XY` column of the v1 format (measured to
    /// print the same code for every case, `.tmp/cstate-1212/measured.log`).
    ///
    /// Case-sensitive on purpose: the codes are uppercase in both porcelain formats,
    /// and lowercasing would accept a token git does not emit. An unrecognised code
    /// is `None` — a row whose state cannot be named still renders as a conflict
    /// with no state qualifier, which is honest, rather than being guessed at from
    /// the letters that do overlap.
    pub const fn from_code(code: &str) -> Option<Self> {
        match code.as_bytes() {
            b"DD" => Some(Self::BothDeleted),
            b"AU" => Some(Self::AddedByUs),
            b"UA" => Some(Self::AddedByThem),
            b"UD" => Some(Self::DeletedByThem),
            b"DU" => Some(Self::DeletedByUs),
            b"AA" => Some(Self::BothAdded),
            b"UU" => Some(Self::BothModified),
            _ => None,
        }
    }

    /// git's notation for this state — the exact letters porcelain prints.
    ///
    /// Not for display (2.10.4): a user reading `DU` has to know that the first
    /// column is the index and the second the worktree, which is a fact about git's
    /// output format rather than about their repository. It belongs in diagnostics
    /// and in the log, where a report has to be matchable against git's own output.
    pub const fn code(self) -> &'static str {
        match self {
            Self::BothDeleted => "DD",
            Self::AddedByUs => "AU",
            Self::AddedByThem => "UA",
            Self::DeletedByThem => "UD",
            Self::DeletedByUs => "DU",
            Self::BothAdded => "AA",
            Self::BothModified => "UU",
        }
    }

    /// Whether the *ours* side of this state is a deletion.
    ///
    /// The rule is the one the measured table implies, and it is why these two
    /// predicates exist instead of a "take our side / take their side" switch: a side
    /// **deleted** the file when the base exists (stage 1 present) and that side's own
    /// stage does not. Absence without a base is *not* a deletion — that is `AU`/`UA`,
    /// git's "added by us/them", where the file never existed on the other side at
    /// all. Collapsing the two makes an add read as the other side's deletion, and a
    /// resolution that copies a blob in response silently reverses an intentional
    /// `git rm` — the class of damage DESIGN 2.10.5 forbids for batch auto-resolution.
    ///
    /// Two orthogonal facts rather than one three-way enum because the vocabulary of a
    /// *choice between sides* already exists ([`super::conflict::Side`], mirrored as
    /// `ConflictSideDto`) and means something narrower: a decision to take one side.
    /// The question here is which sides are missing, and `DD` answers "both" — not a
    /// choice anyone can make.
    pub const fn deletes_ours(self) -> bool {
        matches!(self, Self::BothDeleted | Self::DeletedByUs)
    }

    /// Whether the *theirs* side is a deletion — [`Self::deletes_ours`] mirrored.
    pub const fn deletes_theirs(self) -> bool {
        matches!(self, Self::BothDeleted | Self::DeletedByThem)
    }

    /// What resolving this path **by removal** — "the answer to this conflict
    /// is that the file is gone" — means for this state: a measured answer, or
    /// a refusal that says why.
    ///
    /// The affirmative half rests on exactly two states.
    /// `.tmp/resolveremove-1212/out.log` ITEM 2 probed four removal candidates
    /// (`git rm`, `git rm --cached`, `git rm -f`,
    /// `git update-index --force-remove`) against each delete arm in a fresh
    /// repo per pair, and the two arms that a real merge puts in the tree with
    /// the surviving version left on disk are exactly the two that
    /// `git rm <path>` resolves cleanly: the probe's `USERS_DEL` arm — stages
    /// 1+3, [`Self::DeletedByUs`] — and `THEIRS_DEL` — stages 1+2,
    /// [`Self::DeletedByThem`]. Both measured `rc=0`, then `ls-files -u`
    /// empty, `worktree file exists right after cmd -> False`, and an empty
    /// `ls-tree` for the path in the follow-up commit: the resolution stuck in
    /// the removal direction. Rename/delete (the ITEM 1 all-arms merge) lands
    /// in the same two states — `renamed.txt` at stages 1+2, `renamed2.txt`
    /// at stages 1+3 — so it inherits the same answer, together with the
    /// entry-name caveat documented on
    /// [`RemoveAction::RemovesWithWorktreeDelete`].
    ///
    /// The five refusals are not interchangeable, and each arm below names its
    /// own reason, because the measurements support different claims:
    /// [`Self::BothDeleted`] never appears as a conflict at all (defensive-only
    /// arm), [`Self::BothAdded`] and [`Self::BothModified`] are measured on the
    /// *content* lane rather than this one, and [`Self::AddedByUs`] /
    /// [`Self::AddedByThem`] are index states this probe round never merged or
    /// removed. See [`RemoveAction::NotByRemoval`] for the citations.
    pub const fn removal_policy(self) -> RemoveAction {
        match self {
            // Measured `USERS_DEL` arm: stages 1+3, merge message
            // "del_mod.txt deleted in HEAD and modified in side. Version side
            // of del_mod.txt left in tree" — their edit survived on disk and
            // the user's removal confirms our delete.
            Self::DeletedByUs => RemoveAction::RemovesWithWorktreeDelete,
            // Measured `THEIRS_DEL` arm: stages 1+2, "mod_del.txt deleted in
            // side and modified in HEAD. Version HEAD of mod_del.txt left in
            // tree" — our edit survived and the removal confirms theirs.
            Self::DeletedByThem => RemoveAction::RemovesWithWorktreeDelete,
            // Unreachable through every measured merge operation — ITEM 1,
            // ITEM 2 (`rc=0`, `conflict-paths=[]`), FOLLOW-UP5b and both
            // FOLLOW-UP4/FOLLOW-UP5 retries in out.log, plus `p2_DD_merge`
            // and `p2_DD_pick` in out2.log all auto-resolved with `ls-files
            // -u` empty — so this arm fires only for a hand-built index
            // reached via [`Self::from_stages`], and `git rm` on a
            // stage-1-only row was never run. Refusing is the honest default
            // for a defensive arm; do not read it as a measured prohibition.
            Self::BothDeleted => RemoveAction::NotByRemoval,
            // ITEM 4 scoped the AA arm to content resolution: write the
            // chosen text, `git add`, measured stage 0 with the worktree file
            // present (the seeded `p2_AA` in out2.log resolves the same way).
            // No removal candidate was ever run on a real AA row, so offering
            // one here would extrapolate the `git rm` result off the only
            // two states it actually measured.
            Self::BothAdded => RemoveAction::NotByRemoval,
            // The shipped take-a-side lane is what UU is measured with;
            // ITEM 2's header scopes removal probing to the delete arms
            // ("removal candidates x deletion arms") and UU never appears
            // in it. Same extrapolation ban as AA.
            Self::BothModified => RemoveAction::NotByRemoval,
            // Reachable in an index (injected in the earlier `.tmp/cstate-1212`
            // round) but produced by no merge, revert, cherry-pick or rebase
            // measured in `.tmp/resolveremove-1212`, and touched by no removal
            // candidate. Note [`Self::deletes_ours`] refuses to call this
            // absence a deletion for the same stage-set reason.
            Self::AddedByUs | Self::AddedByThem => RemoveAction::NotByRemoval,
        }
    }
}

/// The answer [`ConflictState::removal_policy`] gives: whether a path in one
/// unmerged state can be resolved by removing it, and with what obligation
/// attached.
///
/// Deliberately not `Serialize`: the wire carries the *state* (the UI mirrors
/// the [`ConflictState`] snake_case names), while this is engine-side policy
/// derived from it. A UI that needs the arm asks the engine rather than
/// duplicating the table — one definition of "can this be removed", same
/// reasoning as [`ConflictState::deletes_ours`] existing over a DTO flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoveAction {
    /// The path resolves when the index stages are cleared **and the worktree
    /// file is gone**. The file obligation lives in the arm's name, not in a
    /// flag a caller can ignore, because the most dangerous thing the probe
    /// round measured (`.tmp/resolveremove-1212/out2.log`) is what happens
    /// when it is: git leaves the surviving side's version on disk (every
    /// probed arm opens with "Version … left in tree" and `pre: worktree
    /// exists … -> True`), and the existing mark lane — `mark_resolved`'s
    /// `git add -A -- <path>` — clears the stages around that file, re-stages
    /// the surviving blob and commits in the *keep* direction while reporting
    /// success. On the `DU` arm (`p2_addA_del_mod`) the post-add status is
    /// `1 A. N...` against the their-side blob and the commit records
    /// `del_mod.txt | 1 +` with `ls-tree` naming that blob; on the `UD` arm
    /// (`p2_addA_mod_del`) the add leaves no staged diff at all and
    /// `ls-tree` shows the HEAD version `30ccbf9…`. Stages gone, rc 0, wrong
    /// answer — exactly the failure a boolean could hide and this name
    /// cannot.
    ///
    /// The one measured move that satisfies both halves is a single
    /// `git rm <path>`: it clears every stage entry *and* deletes the file,
    /// and it holds up under the worktree being dirty (the `p2_dirtytrap`
    /// repo: plain `git rm` on a conflicted file edited in the worktree is
    /// `rc=0`, so the `-f` form is not needed **on this arm's inputs**). It is
    /// not "identical anyway": off this arm — a path that is not conflicted
    /// but has unstaged edits — plain `rm` refuses `rc=1` and leaves the file
    /// present while `-f` deletes it, which is precisely why the write lane
    /// spawns the plain form (DESIGN.md D120 ③, `.tmp/rmlane-1212/out6.log`).
    /// The two index-only candidates prove the obligation is real rather
    /// than rhetorical: `git rm --cached` and `git update-index
    /// --force-remove` both clear the stages yet leave the file as untracked
    /// residue (`?? del_mod.txt` in the final status), and every one of
    /// those runs ends with `worktree file exists at END -> True`.
    ///
    /// Rename/delete is a naming hazard on this arm, and the only fact about
    /// it the domain layer may state without seeing the row: the index entry
    /// is keyed by the **surviving (renamed) name** — ITEM 1's merge lists
    /// `renamed.txt` (stages 1+2) and `renamed2.txt` (stages 1+3) in
    /// `ls-files -u` — while git's `CONFLICT (rename/delete)` message names
    /// the dead original (`old.txt`, `old2.txt`), which is no longer a path
    /// the index offers; FOLLOW-UP4 shows the failure signature of aiming at
    /// a name that is not in the index, `fatal: pathspec '…' did not match
    /// any files`. Which of a `DU`/`UD` row is actually rename/delete is
    /// invisible to the stage set — the modify/delete and rename/delete arms
    /// produced the same codes and stage subsets — so the rule this arm can
    /// carry is: remove the path the unmerged index row itself carries,
    /// never a name recovered from a merge message.
    RemovesWithWorktreeDelete,
    /// Resolving by removal is not the measured answer for this state. What
    /// the refusal means differs per state, and the arm of
    /// [`ConflictState::removal_policy`] says which:
    ///
    /// - [`ConflictState::BothDeleted`] is *unreachable* through every merge
    ///   operation measured here: the ITEM 1 all-arms merge deleted `dd.txt`
    ///   on both sides and printed no `CONFLICT` for it (`ls-files -u` has no
    ///   row); ITEM 2's DD probe merges `rc=0` ("Merge made by the 'ort'
    ///   strategy") and runs with `conflict-paths=[]`; FOLLOW-UP5b forced
    ///   divergent edit-then-delete on both sides and still got `rc=0` with
    ///   empty `ls-files -u` (FOLLOW-UP5 itself is invalid — its `git rm` was
    ///   refused `rc=1` by staged edits, so it measured a `UU` merge);
    ///   `p2_DD_merge` records `MERGE_HEAD exists after merge: False`; and
    ///   cherry-picking a delete of an already-deleted file (`p2_DD_pick`)
    ///   leaves no unmerged stages either. The arm is therefore
    ///   defensive-only — it exists for exhaustive matches over
    ///   [`ConflictState::ALL`] and for hand-built indexes — and its answer
    ///   is a refusal because `git rm` on a stage-1-only row was never
    ///   measured, not because a measurement forbid it.
    /// - [`ConflictState::BothAdded`] and [`ConflictState::BothModified`] are
    ///   measured on the content lane: ITEM 4 resolved AA (including the
    ///   empty-side row) by writing content and `git add` to stage 0, and the
    ///   shipped take-a-side lane resolves UU. Removal candidates were probed
    ///   only "x deletion arms" (ITEM 2's own header), so a removal answer
    ///   for these states would be unmeasured invention.
    /// - [`ConflictState::AddedByUs`] and [`ConflictState::AddedByThem`]
    ///   exist in an index — the `.tmp/cstate-1212` injection round gave them
    ///   their codes — but no operation in `.tmp/resolveremove-1212` produced
    ///   them and no removal candidate touched them.
    ///
    /// `NotByRemoval` is therefore a statement about *this measured lane*: no
    /// measurement licenses resolving the state by removal. It is not a claim
    /// that a state could never end up deleted; treating it as one would
    /// invent a prohibition as bare as the magic values it would replace.
    NotByRemoval,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(path: &str, kind: ChangeKind, stage: Stage) -> Change {
        Change::new(RepoPath::new(path).unwrap(), kind, stage)
    }

    /// The measured stage set behind a state, recovered by asking the constructor
    /// rather than by restating the table. `from_stages` is injective over the seven
    /// (pinned by [`code_round_trips_the_measured_stage_table`]), so exactly one of the
    /// eight sets names each state. Recovering it this way means the predicate tests
    /// compare two independent derivations of the same rule instead of checking a
    /// table against itself — the failure a hand-copied second table would hide.
    fn stages_of(state: ConflictState) -> (bool, bool, bool) {
        for base in [false, true] {
            for ours in [false, true] {
                for theirs in [false, true] {
                    if ConflictState::from_stages(base, ours, theirs) == Some(state) {
                        return (base, ours, theirs);
                    }
                }
            }
        }
        unreachable!("every state is reachable from a stage set")
    }

    #[test]
    fn badges_follow_idea_status_column() {
        assert_eq!(ChangeKind::Modified.badge(), "M");
        assert_eq!(ChangeKind::Conflict.badge(), "!");
        assert_eq!(ChangeKind::Untracked.badge(), "U");
        assert_eq!(ChangeKind::TypeChanged.badge(), "T");
    }

    /// The table measured in `.tmp/cstate-1212/measured.log` (git
    /// 2.56.0.windows.2): each row is (stage 1, stage 2, stage 3) as injected with
    /// `git update-index --add --index-info`, then the code git printed in the `u`
    /// record of `status --porcelain=v2` — identical in `--porcelain` v1, and
    /// identical whether or not the file existed in the worktree. Written as data
    /// rather than seven separate asserts so the last row is visibly the only one
    /// with no entry in the table.
    #[test]
    fn stage_set_names_the_measured_conflict_state() {
        const MEASURED: [((bool, bool, bool), &str); 8] = [
            ((true, false, false), "DD"),
            ((false, true, false), "AU"),
            ((false, false, true), "UA"),
            ((true, true, false), "UD"),
            ((true, false, true), "DU"),
            ((false, true, true), "AA"),
            ((true, true, true), "UU"),
            ((false, false, false), ""),
        ];
        for &(stages, code) in MEASURED.iter() {
            let state = ConflictState::from_stages(stages.0, stages.1, stages.2);
            if code.is_empty() {
                // An index with no stage entry is not a conflict; there is no
                // variant to name it with, and inventing one would make every
                // caller handle a state git cannot produce.
                assert_eq!(state, None, "no stages must not be a conflict: {stages:?}");
            } else {
                assert_eq!(
                    state.map(ConflictState::code),
                    Some(code),
                    "stage set {stages:?} was measured as {code}"
                );
                assert!(
                    ConflictState::ALL.iter().any(|&s| s.code() == code),
                    "{code} is not one of the seven states this enum declares"
                );
            }
        }
    }

    /// The CLI lane reads git's letters and the gix lane reads stage presence; they
    /// are only interchangeable if the two constructors describe one table. Asserting
    /// agreement over all eight stage sets is stronger than spot-checking a few, and
    /// it is cheap enough to run on every `cargo test`.
    #[test]
    fn code_round_trips_the_measured_stage_table() {
        for ancestor in [false, true] {
            for ours in [false, true] {
                for theirs in [false, true] {
                    let by_stages = ConflictState::from_stages(ancestor, ours, theirs);
                    let Some(state) = by_stages else {
                        assert!(
                            ConflictState::from_code("").is_none(),
                            "the state-less stage set must have no code either"
                        );
                        continue;
                    };
                    assert_eq!(
                        ConflictState::from_code(state.code()),
                        Some(state),
                        "{} names a state the stage set disagrees with",
                        state.code()
                    );
                }
            }
        }
    }

    /// An unrecognised code stays unrecognised. Lowercase and `XX` are what a future
    /// git or a truncated record would actually produce; mapping either onto the
    /// variant whose letters partially overlap would put a confident wrong word next
    /// to the user's file.
    #[test]
    fn unknown_conflict_codes_are_refused() {
        for code in ["", "X", "uu", "xx", "DDU", " dd", "D ", "AU "] {
            assert_eq!(
                ConflictState::from_code(code),
                None,
                "{code:?} is not one of git's seven codes"
            );
        }
    }

    /// Three of the seven states have a side that deleted the file, and the resolve
    /// lane branches on exactly those. Asserted as the full seven-row truth table:
    /// a new variant that silently answers `false` twice would read as "neither side
    /// deleted anything" and offer a content-taking resolution for a deletion.
    #[test]
    fn deletion_predicates_hold_the_stage_rule() {
        // (state, ours-deleted, theirs-deleted) for all seven measured states.
        const DELETIONS: [((ConflictState, bool, bool), &str); 7] = [
            // base present on both sides: two deletions, not two adds
            ((ConflictState::BothDeleted, true, true), "DD"),
            // absence without a base is an add, not the other side's deletion
            ((ConflictState::AddedByUs, false, false), "AU"),
            ((ConflictState::AddedByThem, false, false), "UA"),
            ((ConflictState::DeletedByThem, false, true), "UD"),
            ((ConflictState::DeletedByUs, true, false), "DU"),
            ((ConflictState::BothAdded, false, false), "AA"),
            ((ConflictState::BothModified, false, false), "UU"),
        ];
        for &((state, ours, theirs), code) in DELETIONS.iter() {
            assert_eq!(
                (state.deletes_ours(), state.deletes_theirs()),
                (ours, theirs),
                "{code} breaks the deletion rule"
            );
            // The predicates are the stage rule restated, so re-derive it from the
            // measured stage sets instead of trusting the table twice: a side is a
            // deletion exactly when the base exists and that side's own stage does not.
            let (base, our_stage, their_stage) = stages_of(state);
            assert_eq!(
                state.deletes_ours(),
                base && !our_stage,
                "{code}: ours deletes only under a base"
            );
            assert_eq!(
                state.deletes_theirs(),
                base && !their_stage,
                "{code}: theirs deletes only under a base"
            );
            // A deletion implies a base; a base does **not** imply a deletion. `UU` is
            // the counter-example to the converse (base present, both sides modified),
            // and it is written here because "base exists ⟹ somebody removed the file"
            // is the single plausible simplification of these two predicates — an
            // `if has_base { offer_restore }` branch built on it would offer to restore
            // content for every ordinary modify/modify conflict.
            if ours || theirs {
                assert!(base, "{code}: a deletion cannot exist without a base");
            }
        }
        // The converse fails on exactly one state, pinned so that a future change
        // cannot quietly start treating "has a base" as "is a deletion".
        let base_without_deletion: Vec<&str> = ConflictState::ALL
            .iter()
            .filter(|&&s| stages_of(s).0 && !(s.deletes_ours() || s.deletes_theirs()))
            .map(|&s| s.code())
            .collect();
        assert_eq!(
            base_without_deletion,
            vec!["UU"],
            "modify/modify is the state where a base does not mean a deletion"
        );
        // The table above must cover every state, or a new variant escapes the rule.
        for state in ConflictState::ALL {
            assert!(
                DELETIONS.iter().any(|&((s, _, _), _)| s == state),
                "{:?} has no row in the deletion truth table",
                state
            );
        }
    }

    /// The removal lane's policy must agree with the stage table, not just with
    /// itself: the expected answer is recomputed from the stage set recovered
    /// through [`stages_of`], the same two-derivations pattern
    /// [`deletion_predicates_hold_the_stage_rule`] uses for the deletion flags.
    /// The structural rule it pins is the one `.tmp/resolveremove-1212/out.log`
    /// ITEM 2 scoped by its own header — "removal candidates x deletion arms":
    /// removal was probed exactly where a base exists and **one** side deleted
    /// (its absence under a base is the other stage flag, so "exactly one" is
    /// `base && ours != theirs` over the recovered set), and exactly there did
    /// `git rm <path>` measure clean on both arms: USERS_DEL (`rc=0`, stages
    /// cleared, `worktree … -> False`, empty `ls-tree`) and THEIRS_DEL (same
    /// lines for `mod_del.txt`). AA, UU and the DD probe rows fail the rule,
    /// matching the probes that found nothing to remove there.
    #[test]
    fn removal_policy_follows_the_one_side_deleted_stage_rule() {
        for state in ConflictState::ALL {
            let (base, ours, theirs) = stages_of(state);
            let exactly_one_side_deleted = base && (ours != theirs);
            assert_eq!(
                state.removal_policy() == RemoveAction::RemovesWithWorktreeDelete,
                exactly_one_side_deleted,
                "{} breaks the removal rule derived from its measured stage set",
                state.code()
            );
        }
        // Coverage over all seven is visible as the exact removable set: the
        // two codes ITEM 2 probed to a clean finish. ITEM 1's rename/delete
        // rows (see [`rename_delete_is_a_deletion_state_at_the_surviving_name`])
        // land inside it; DD, AU, UA, AA and UU stay outside it.
        let removable: Vec<&str> = ConflictState::ALL
            .iter()
            .filter(|s| s.removal_policy() == RemoveAction::RemovesWithWorktreeDelete)
            .map(|s| s.code())
            .collect();
        assert_eq!(
            removable,
            vec!["UD", "DU"],
            "ITEM 2 measured git rm clean on THEIRS_DEL (UD) and USERS_DEL (DU) and nowhere else"
        );
    }

    /// The worktree precondition is data, not prose: the only affirmative
    /// answer the policy can hand out is named for deleting the file, so a
    /// caller that destructures the answer consumes the obligation with the
    /// permission and cannot receive one without the other. This is forced by
    /// the trap measured in `.tmp/resolveremove-1212/out2.log`: a merge leaves
    /// the surviving version on disk ("Version … left in tree"; every ITEM 2
    /// arm opens `pre: worktree exists … -> True`), and the engine's
    /// `add -A`-based `mark_resolved` then clears the stages around that file
    /// and commits the **keep** direction with rc 0 — `p2_addA_del_mod` (DU)
    /// shows the post-add `1 A. N...` staged against blob `42c9f1a5` (their
    /// edit) and a commit of `del_mod.txt | 1 +`, and `p2_addA_mod_del` (UD)
    /// ends with `ls-tree` naming HEAD's `30ccbf9…`. The domain cannot see the
    /// worktree, so it never promises the file is absent; it makes the caller
    /// establish that.
    #[test]
    fn a_removal_answer_always_arrives_with_the_worktree_obligation() {
        // Stand-in for the engine command: the only way it can learn whether
        // the file must go is by matching the policy answer, so matching the
        // removal arm is what carries the obligation into the command.
        const fn worktree_delete_required(action: RemoveAction) -> bool {
            match action {
                RemoveAction::RemovesWithWorktreeDelete => true,
                RemoveAction::NotByRemoval => false,
            }
        }
        // The index-only candidates prove the obligation is real rather than
        // rhetorical: `git rm --cached` and `git update-index --force-remove`
        // clear the stages on both arms (ITEM 2 `_c`/`_ui` repos) yet each
        // ends `worktree file exists at END -> True` with the file as `??`
        // residue — a conflict "resolved" that leaves the file behind.
        for state in [ConflictState::DeletedByUs, ConflictState::DeletedByThem] {
            let policy = state.removal_policy();
            assert!(
                worktree_delete_required(policy),
                "{} is removable but the answer hides the file obligation",
                state.code()
            );
        }
        // And no state is removable without it — there is no bare `Removes`
        // arm to pattern-match instead, which is the whole point of the name.
        for state in ConflictState::ALL {
            if state.removal_policy() == RemoveAction::RemovesWithWorktreeDelete {
                assert!(worktree_delete_required(state.removal_policy()));
            }
        }
    }

    /// `DD` never appeared as a conflict in any measured operation: ITEM 1's
    /// all-arms merge printed no `CONFLICT` line for `dd.txt` and its
    /// `ls-files -u` has no row for it; ITEM 2's DD probe merges `rc=0`
    /// ("Merge made by the 'ort' strategy") and runs with `conflict-paths=[]`;
    /// FOLLOW-UP5b forced **divergent** edits before each side's delete and
    /// still auto-merged with empty `ls-files -u` (out.log's closing CORRECTION
    /// also voids FOLLOW-UP5, whose `git rm` was refused `rc=1` by staged
    /// edits, so it measured a `UU` merge); `p2_DD_merge` (out2.log) prints
    /// `MERGE_HEAD exists after merge: False`; and cherry-picking a delete of
    /// an already-deleted file (`p2_DD_pick`) leaves no unmerged stages
    /// either. The variant therefore stays — [`ConflictState::from_stages`]
    /// names it and exhaustive matches over [`ConflictState::ALL`] must answer
    /// for it — but this arm is defensive-only, and its `NotByRemoval` records
    /// that `git rm` on a stage-1-only row was **never measured** (FOLLOW-UP4
    /// could not even reach one: `fatal: pathspec 'dd.txt' did not match any
    /// files`), not that a measurement forbade it.
    #[test]
    fn both_deleted_answers_defensively_and_is_reachable_only_by_stages() {
        assert_eq!(
            ConflictState::BothDeleted.removal_policy(),
            RemoveAction::NotByRemoval,
            "unmeasured lane must not claim a measured removal for DD"
        );
        // Unreachable from a real merge in the probes, but a genuine index
        // state: this is why the variant stays and the arm answers instead of
        // panicking.
        assert_eq!(
            ConflictState::from_stages(true, false, false),
            Some(ConflictState::BothDeleted),
            "the stage-set constructor still names DD"
        );
    }

    /// ITEM 1 (one merge with every arm at once) shows rename/delete is not a
    /// third state: `old.txt` renamed to `renamed.txt` in HEAD and deleted in
    /// side enters `ls-files -u` as stages 1+2 **at the renamed name** (`UD`),
    /// and the mirrored polarity enters as stages 1+3 at `renamed2.txt`
    /// (`DU`). Both polarities are therefore removable by the state rule, but
    /// only if the caller removes the name the index row carries — git's
    /// `CONFLICT (rename/delete)` message names the dead original (`old.txt`,
    /// `old2.txt`), which `git rm` refuses with `did not match any files`.
    /// The stage set cannot tell a rename row from a plain modify/delete row
    /// (identical codes and stage subsets in the same merge), so that
    /// distinction stays out of this enum; the row's own path is the only
    /// name the domain layer can bless.
    #[test]
    fn rename_delete_is_a_deletion_state_at_the_surviving_name() {
        // RENDEL_WE_RENAME measured as `renamed.txt 1 2` in ITEM 1:
        let we_renamed = ConflictState::from_stages(true, true, false).unwrap();
        // RENDEL_WE_DELETE measured as `renamed2.txt 1 3`:
        let they_renamed = ConflictState::from_stages(true, false, true).unwrap();
        for state in [we_renamed, they_renamed] {
            assert_eq!(
                state.removal_policy(),
                RemoveAction::RemovesWithWorktreeDelete,
                "{} is the state ITEM 1's rename/delete rows resolve to",
                state.code()
            );
        }
    }

    /// The wire strings are what `ui/src/api/types.ts` mirrors, so they are contract,
    /// not implementation detail.
    #[test]
    fn conflict_states_serialize_as_snake_case_names() {
        let encoded: Vec<String> = [
            ConflictState::BothDeleted,
            ConflictState::BothAdded,
            ConflictState::BothModified,
        ]
        .iter()
        .map(|s| serde_json::to_string(s).unwrap())
        .collect();
        assert_eq!(
            encoded,
            vec!["\"both_deleted\"", "\"both_added\"", "\"both_modified\""]
        );
        let back: ConflictState = serde_json::from_str("\"deleted_by_them\"").unwrap();
        assert_eq!(back, ConflictState::DeletedByThem);
        assert!(serde_json::from_str::<ConflictState>("\"both_swapped\"").is_err());
    }

    /// Adding a field to `Change` must not move a row in the Commit panel: the tree
    /// order is specified on (path, kind, stage) — the same triple that keys
    /// [`ChangeKey`] and therefore the only triple that is unique per row — and both
    /// lanes sort the derived `Ord`. Declaring `conflict` last is what guarantees the
    /// prefix still decides, and this test keeps the guarantee from being undone by a
    /// field inserted mid-struct.
    #[test]
    fn conflict_field_cannot_reshuffle_the_row_order() {
        // Two rows sharing a path but separated by `kind`, plus both extremes of the
        // state order: whichever way `conflict` is compared against `kind`, one of the
        // 49 assignments below inverts the panel order if the field leads.
        let base = vec![
            change("a", ChangeKind::Conflict, Stage::Unstaged),
            change("a", ChangeKind::Modified, Stage::Staged),
        ];
        let mut unqualified = base.clone();
        unqualified.sort();
        let plain_order = row_order(&unqualified);

        for ours in ConflictState::ALL {
            for theirs in ConflictState::ALL {
                let mut sorted = base.clone();
                sorted[0] = sorted[0].clone().with_conflict(ours);
                sorted[1] = sorted[1].clone().with_conflict(theirs);
                sorted.sort();
                assert_eq!(
                    row_order(&sorted),
                    plain_order,
                    "states {}/{} moved a row",
                    ours.code(),
                    theirs.code()
                );
            }
        }
    }

    fn row_order(rows: &[Change]) -> Vec<(String, ChangeKind, Stage)> {
        rows.iter()
            .map(|row| (row.path.as_str().to_string(), row.kind, row.stage))
            .collect()
    }

    #[test]
    fn summary_counts_rows_and_kinds() {
        let changes = vec![
            change("a", ChangeKind::Modified, Stage::Staged),
            change("a", ChangeKind::Modified, Stage::Unstaged),
            change("b", ChangeKind::Untracked, Stage::Unstaged),
            change("c", ChangeKind::Conflict, Stage::Unstaged),
        ];
        let summary = StatusSummary::from_changes(&changes);
        assert_eq!(summary.total, 4);
        assert_eq!(summary.modified, 2);
        assert_eq!(summary.untracked, 1);
        assert_eq!(summary.conflicted, 1);
        assert!(!summary.is_clean());
        assert!(StatusSummary::default().is_clean());
    }

    /// Row layouts below are byte-for-byte what git 2.56.0.windows.2 printed
    /// in `.tmp/probe72.log` §Q1/§Q2 (`od -c` verified); the conflict double
    /// row is from `.tmp/probe81.log` §A.
    fn z(rows: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for row in rows {
            out.extend_from_slice(row.as_bytes());
            out.push(0);
        }
        out
    }

    #[test]
    fn numstat_parses_plain_and_binary_rows() {
        // Probe72 §Q1: `1\t0\tstaged.txt\03\t2\tsrc\main.rs\0-\t-\tbin.dat\0`.
        let parsed = parse_numstat_z(
            &z(&["1\t0\tstaged.txt", "3\t2\tsrc/main.rs", "-\t-\tbin.dat"]),
            Stage::Unstaged,
        );
        assert_eq!(
            parsed,
            vec![
                (
                    RepoPath::new("bin.dat").unwrap(),
                    Stage::Unstaged,
                    None,
                    None
                ),
                (
                    RepoPath::new("src/main.rs").unwrap(),
                    Stage::Unstaged,
                    Some(3),
                    Some(2)
                ),
                (
                    RepoPath::new("staged.txt").unwrap(),
                    Stage::Unstaged,
                    Some(1),
                    Some(0)
                ),
            ]
        );
    }

    #[test]
    fn numstat_rename_row_attributes_to_new_path() {
        // Probe72 §Q2: `0\t0\t\0dir/a.rs\0dir/b.rs\0` — empty path slot, then
        // old, then new. The new path is what porcelain v2 keys the row by, so
        // counts must land there or they never match a status row.
        let parsed = parse_numstat_z(&z(&["0\t0\t", "dir/a.rs", "dir/b.rs"]), Stage::Staged);
        assert_eq!(
            parsed,
            vec![(
                RepoPath::new("dir/b.rs").unwrap(),
                Stage::Staged,
                Some(0),
                Some(0)
            )]
        );
    }

    #[test]
    fn numstat_empty_output_yields_no_rows() {
        assert!(parse_numstat_z(b"", Stage::Unstaged).is_empty());
        assert!(parse_numstat_z(&z(&[]), Stage::Staged).is_empty());
        // Clean repo prints zero rows even though the call exits 0 with no
        // output at all (`.tmp/probe90.log`: rc=0, 0 bytes on both sides).
    }

    #[test]
    fn numstat_z_paths_are_never_octal_quoted() {
        // Without -z git wraps non-ASCII paths in quotes with octal escapes
        // (probe72 §Q1 quotepath test); with -z the raw UTF-8 bytes appear
        // between NULs, so the parser must pass them through untouched.
        let parsed = parse_numstat_z(&z(&["2\t1\t中文/文件.txt"]), Stage::Unstaged);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].0.as_str(), "中文/文件.txt");
        assert_eq!((parsed[0].2, parsed[0].3), (Some(2), Some(1)));
    }

    #[test]
    fn numstat_repeated_path_collapses_to_the_last_row() {
        // Parser totality, not the conflict rule: mid-merge, `diff --numstat -z`
        // prints the conflicted path twice (`0\t0` for stage1→2, then `4\t0` for
        // stage2→worktree, probe81 §A), and the adapter *drops* such paths
        // before they reach here (`CliGit::unmerged_paths`) because neither half
        // describes a committable change. What this pins is that a stream with a
        // repeated path still yields exactly one row per path — otherwise a
        // future caller that forgets the filter would render the same file twice.
        let parsed = parse_numstat_z(
            &z(&["0\t0\tconflict.txt", "4\t0\tconflict.txt"]),
            Stage::Unstaged,
        );
        assert_eq!(
            parsed,
            vec![(
                RepoPath::new("conflict.txt").unwrap(),
                Stage::Unstaged,
                Some(4),
                Some(0)
            )]
        );
    }

    /// Byte-exact `git ls-files -u -z` from `.tmp/probe81.log` §A (one conflicted
    /// path, stages 1/2/3). The unmerged set is what removes conflict rows from
    /// the counts, so a mis-parse here would put invented numbers next to a file
    /// the user is mid-resolution on.
    #[test]
    fn ls_files_u_collects_each_stage_once() {
        let bytes = z(&[
            "100644 de980441c3ab03a8c07dda1ad27b8a11f39deb1e 1\tbase.txt",
            "100644 80650656a1217e06665ff3c5148c8ec97d3dfdac 2\tbase.txt",
            "100644 7be73ce3c1b1cdaea86e8168dfee8575175953bf 3\tbase.txt",
        ]);
        let set = parse_ls_files_u(&bytes);
        assert_eq!(set.len(), 1);
        assert!(set.contains(&RepoPath::new("base.txt").unwrap()));
    }

    #[test]
    fn ls_files_u_keeps_multiple_paths_and_raw_names() {
        // `-z` prints paths raw, so the rename-style `=>` and spaces survive
        // untouched; only the FIRST tab separates stage from path, so a path may
        // contain tabs (reachable on non-Windows repositories we still read).
        let set = parse_ls_files_u(&z(&[
            "100644 aaa 2\tsrc/a b.txt",
            "100644 bbb 3\tsrc/a b.txt",
            "100644 ccc 1\tdir/=>.rs",
            "100644 ddd 2\ts\ta\tb.rs",
        ]));
        let got: Vec<&str> = set.iter().map(RepoPath::as_str).collect();
        assert_eq!(got, ["dir/=>.rs", "s\ta\tb.rs", "src/a b.txt"]);
    }

    #[test]
    fn ls_files_u_ignores_a_clean_index_and_malformed_rows() {
        assert!(parse_ls_files_u(b"").is_empty());
        assert!(parse_ls_files_u(&z(&[])).is_empty());
        // A row without the stage/path tab is not evidence of a conflict.
        assert!(parse_ls_files_u(&z(&["100644 abc 0"])).is_empty());
        assert!(parse_ls_files_u(&z(&["\t"])).is_empty());
    }

    #[test]
    fn numstat_two_calls_attribute_two_stage_rows() {
        // Requirement from the task book: a file both staged and modified
        // (status `MM`) appears in BOTH calls with different numbers
        // (probe72 §Q4), and one merged call against HEAD is rejected because
        // it folds them into a single row and invents spurious rows.
        let staged = parse_numstat_z(&z(&["5\t1\tboth.txt"]), Stage::Staged);
        let unstaged = parse_numstat_z(&z(&["2\t0\tboth.txt"]), Stage::Unstaged);
        assert_eq!(staged[0].1, Stage::Staged);
        assert_eq!((staged[0].2, staged[0].3), (Some(5), Some(1)));
        assert_eq!(unstaged[0].1, Stage::Unstaged);
        assert_eq!((unstaged[0].2, unstaged[0].3), (Some(2), Some(0)));
        // Rows from the two sides coexist under the same path, keyed by stage.
        let mut map: BTreeMap<(RepoPath, Stage), (Option<u64>, Option<u64>)> = BTreeMap::new();
        for (path, stage, a, d) in staged.into_iter().chain(unstaged) {
            map.insert((path, stage), (a, d));
        }
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn numstat_truncated_rename_frame_keeps_completed_rows() {
        let mut bytes = z(&["1\t1\tok.txt"]);
        bytes.extend_from_slice(b"2\t2\t\0old.txt"); // new path token never arrives
        let parsed = parse_numstat_z(&bytes, Stage::Unstaged);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].0.as_str(), "ok.txt");
    }

    #[test]
    fn numstat_garbage_tokens_are_skipped() {
        let parsed = parse_numstat_z(&z(&["not numbers\tx", "1\t2\tgood.txt"]), Stage::Unstaged);
        // `not numbers\tx` has no third tab field → skipped outright.
        assert_eq!(parsed.len(), 1);
    }
}
