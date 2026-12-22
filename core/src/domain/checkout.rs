//! Checkout blocking analysis (DESIGN.md 2.10.4 `local changes ... overwritten`,
//! 2.9.2 Smart Checkout, 2.11.1).
//!
//! git refuses a checkout when switching branches would destroy work, and reports
//! the refusal as a wall of stderr. This module turns that refusal into data before
//! any command is sent, which is what DESIGN.md 2.10.4 requires (a failed
//! pre-check sends no command) and what lets the UI name the affected files and
//! offer the two real exits: stash them, or discard them.

use crate::domain::change::{Change, ChangeKind, Stage};
use crate::domain::ids::RepoPath;
use std::collections::BTreeSet;

/// How many list rows a person can tell apart at a glance in one dialog.
///
/// Basis: the recovery dialog is 420 px tall (DESIGN.md 5.3) and a change row is
/// 28 px (DESIGN.md 5.2), so about 15 rows are legible at once. The number is
/// named rather than recomputed per call site because two separate decisions are
/// pinned to the same measurement — how much of a blocked-path list to send
/// ([`MAX_BLOCKED_PATHS`]) and how many sibling name variants of one file a user
/// can still locate in a file manager — and a second copy of the arithmetic would
/// silently drift the moment either dialog's geometry changed.
pub const MAX_LEGIBLE_ROWS: usize = 15;

/// Ceiling on how many blocked paths travel to the UI.
///
/// Basis: 100 rows is [`MAX_LEGIBLE_ROWS`] screens of scrolling, well past the
/// point where reading the list beats acting on the count. It also bounds the
/// payload carried inside an error frame, so a pathological repository cannot turn
/// a routine refusal into a large IPC message. Above the cap `truncated` stays
/// honest: the full count is reported next to the shortened list, exactly as the
/// ignored-file listing does (D34).
pub const MAX_BLOCKED_PATHS: usize = 100;

/// Why one path stops the checkout. The cases need different words and have different
/// fixes: one is work the user made, one is work the user never told git about, and one
/// is a decision the user already recorded in the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BlockReason {
    /// Tracked and locally modified: git says `Your local changes to the following
    /// files would be overwritten by checkout`.
    LocalChanges,
    /// Untracked here, present on the target: git says `The following untracked
    /// working tree files would be overwritten by checkout`, or the directory form
    /// `Updating the following directories would lose untracked files in them`.
    /// Nothing on disk is kept in this case, because the target version replaces it.
    Untracked,
    /// The index stopped tracking the name (`git rm --cached`, or the 「停止跟踪」 action)
    /// while the target stores its own object there. git blames local changes, but no
    /// exit that touches the worktree can clear it: the block is the difference between
    /// HEAD and the index, and the only command that reaches it is
    /// [`crate::ports::GitWrite::reset_paths`], which restores the index entry and never
    /// rewrites a file. The name's content is therefore never at risk — measured to
    /// survive in `.tmp/checkoutprobe-1213/matrix26.log` CC1 (blob) and CC4 (submodule
    /// mount, child checkout still on disk afterwards).
    StagedRemoval,
}

impl BlockReason {
    /// Every reason, in the `Ord` order the variants are declared in.
    ///
    /// Exists because a per-reason total has to be reported for *each* reason, including
    /// the ones a given plan does not hit: an absent number would mean "zero" on the wire
    /// and "the shell did not ask" at the same time, and the three exits are chosen from
    /// exactly those zeros (no `Untracked` total is what licenses the discard button —
    /// D123 forbids offering deletion when a file the user never staged is in the way).
    /// Enumerating from the type means a fourth reason cannot join `BlockReason` without
    /// being counted.
    pub const ALL: [Self; 3] = [Self::LocalChanges, Self::Untracked, Self::StagedRemoval];

    pub fn message_key(self) -> &'static str {
        match self {
            Self::LocalChanges => "checkout.block.local_changes",
            Self::Untracked => "checkout.block.untracked",
            Self::StagedRemoval => "checkout.block.staged_removal",
        }
    }

    /// Which claim on one name the dialog gets to act on.
    ///
    /// A name can carry two claims at once, and the weaker one is not merely redundant —
    /// it points at an exit that measurably fails.
    ///
    /// [`Self::StagedRemoval`] over [`Self::Untracked`]: `git rm --cached f` prints *two*
    /// rows for one name (`1 D. N... 100644 000000 000000 <oid> 000… f` and `? f`,
    /// `matrix25.log` BB1) because the bytes stay on disk once the index stops tracking
    /// them. Reading that pair as an untracked collision offers 「改名」, and renaming is
    /// measured *not* to clear it: with the file moved to `f.ai-git-conflict` the switch is
    /// still refused with rc=1 (`matrix25.log` BB2 for a blob, BB7 for a mount). Reading it
    /// as a staged removal offers the one command that does clear it (CC1, CC4, DD6, EE1b,
    /// GG1). The untracked half is real but secondary: it is what git protects, not what
    /// the user has to do.
    ///
    /// [`Self::Untracked`] over [`Self::LocalChanges`]: measured in `.tmp/checkoutprobe-1213/measure.log`
    /// D2, where a folder replaced the tracked file `sub`: git prints 「Updating the
    /// following directories would lose untracked files」 and nothing else. 「暂存并切换」
    /// cannot park that folder (it is untracked, so there is nothing to park) and 「放弃」
    /// would delete untracked files the pre-check attributed to a different reason, so the
    /// row has to be read as the untracked half. Stash-and-switch refuses on any untracked
    /// row, which is also what the measurement says happens if it does not.
    fn rank(self) -> u8 {
        match self {
            Self::LocalChanges => 0,
            Self::Untracked => 1,
            Self::StagedRemoval => 2,
        }
    }
}

/// Records why a name blocks, keeping the reason the recovery dialog can act on.
fn note(
    reasons: &mut std::collections::BTreeMap<RepoPath, BlockReason>,
    path: RepoPath,
    reason: BlockReason,
) {
    match reasons.get(&path) {
        Some(known) if known.rank() >= reason.rank() => {}
        _ => {
            reasons.insert(path, reason);
        }
    }
}

/// What the target's own difference does to one name.
///
/// This is the question rule 5 asks, and a [`ChangeKind`] cannot answer it: `Renamed` names
/// two different things depending on which side of the rename the name is on (the source is
/// removed, the destination gets an object), and every other letter keeps its own meaning on
/// both sides of the pair. So the caller resolves the letter per name — the same resolution
/// [`RepoSession::checkout_plan_uncapped`] already performs to collect the source of a rename
/// — and this type says the answer instead of leaving each clause to re-derive it.
///
/// The two variants are the whole of what the rule reads today, and they are deliberately not
/// a mirror of the diff format: a clause that later needs the target's *object* at the name
/// — the follow-up [`stage_empties_entry`] names — grows a third variant here rather than
/// turning the map back into a letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetName {
    /// After the switch the name holds an object: the target added, modified or typechanged
    /// it, or it is the destination of a rename.
    Fills,
    /// After the switch the name is gone: the target deleted it, or it is the source of a
    /// rename.
    Vacates,
}

/// Does this row's **staged** half record that the index no longer holds HEAD's object at
/// that name?
///
/// This is the one deletion rule 1 cannot carry across a switch and the occupancy probe
/// cannot see: the user recorded an index decision (`git rm --cached`, 「停止跟踪此文件」)
/// and what stands at the name may be the very bytes or the very child checkout that row
/// stopped tracking. Rule 1 reads a `Deleted` row as "nothing to write back" and skips it
/// (`matrix.log` wt=D three times), which is right for a worktree deletion and wrong here
/// (`matrix27.log` DD3 rc=1 with the name empty).
///
/// [`ChangeKind::TypeChanged`] is deliberately absent, and not for lack of a blocking cell:
/// a staged gitlink typechange (`1 TD S…`) refuses against a target that deletes the name
/// and against one that renames it away (`matrix34.log` JJ1, JJ2, both rc=1) yet switches
/// against a target whose entry is the *same* gitlink (JJ3, rc=0). The predicate that
/// decides those three is entry identity — index entry versus target tree entry — which no
/// reading of [`TargetName`] can express: keying on `Fills` would false-block JJ3 and keying
/// on `Vacates` would false-pass JJ1/JJ2. An equally wrong pair in the other direction, for
/// a plain blob: with `core.fileMode=false` a staged mode change is not even reported as a
/// typechange (it prints `1 M.`, which rule 1 owns) and it then blocks against a deleting
/// target as well (`matrix33.log` II1, II3). So a staged typechange keeps its current
/// behaviour — git answers with its own refusal and the error lane classifies that sentence —
/// and the follow-up that would close it is a read of the target's tree entries for the
/// staged candidate names, not another label. Such a row is also rare by construction: HEAD
/// has to store a blob at a name that later holds a nested repository the user staged over it.
fn stage_empties_entry(change: &Change) -> bool {
    change.stage == Stage::Staged && change.kind == ChangeKind::Deleted
}

/// The path plus every strict ancestor, shallowest first.
fn ancestors(path: &RepoPath) -> Vec<RepoPath> {
    let parts: Vec<&str> = path.components().collect();
    let mut built = String::new();
    let mut chain = Vec::with_capacity(parts.len());
    for part in &parts {
        if !built.is_empty() {
            built.push('/');
        }
        built.push_str(part);
        chain.push(RepoPath::from_git_output(built.as_str()));
    }
    chain
}

/// Every strict ancestor, shallowest first — the names a refusal can name while the
/// readings name only something below them.
fn strict_ancestors_of(path: &RepoPath) -> Vec<RepoPath> {
    ancestors(path).into_iter().rev().skip(1).rev().collect()
}

/// The set of strict ancestors shared by `paths`. Membership, not a chain per
/// path, because the scan asks "is *this* name above some untracked work" once per
/// status row.
fn strict_ancestors<'a, I>(paths: I) -> BTreeSet<RepoPath>
where
    I: IntoIterator<Item = &'a RepoPath>,
{
    let mut set = BTreeSet::new();
    for path in paths {
        for ancestor in strict_ancestors_of(path) {
            set.insert(ancestor);
        }
    }
    set
}

/// [`analyse`](CheckoutPlan::analyse)'s occupancy question, memoised per name.
///
/// Caching is the reason this is a type and not a closure call: a repository with a
/// thousand untracked files under `src/` asks about `src` a thousand times, and the
/// answer comes from one `symlink_metadata` either way. The count is not an
/// optimisation for its own sake — it bounds what one pre-check costs the watcher
/// loop that shares the session lock.
struct Probe<F: Fn(&RepoPath) -> Option<bool>> {
    inner: F,
    answers: std::collections::HashMap<String, Option<bool>>,
}

impl<F: Fn(&RepoPath) -> Option<bool>> Probe<F> {
    fn new(inner: F) -> Self {
        Self {
            inner,
            answers: std::collections::HashMap::new(),
        }
    }

    fn occupation(&mut self, path: &RepoPath) -> Option<bool> {
        if let Some(known) = self.answers.get(path.as_str()) {
            return *known;
        }
        let answer = (self.inner)(path);
        self.answers.insert(path.as_str().to_string(), answer);
        answer
    }

    /// Something is there and it is a directory.
    fn is_dir(&mut self, path: &RepoPath) -> bool {
        self.occupation(path) == Some(true)
    }

    /// Something is there and it is not a directory.
    fn is_file(&mut self, path: &RepoPath) -> bool {
        self.occupation(path) == Some(false)
    }
}

/// Prefix of the stash entry Smart Checkout creates (DESIGN.md 2.10.4).
///
/// git has no operation id for stash entries, so the message is the only way to tell
/// our own entry apart from one the user (or a tool) pushed seconds earlier - and a
/// measured `git stash push` on a clean tree creates no entry at all, so a blind pop
/// would consume that unrelated entry. The session therefore matches the full message
/// it built here, never the newest entry. Kept ASCII: stash messages travel through a
/// shell on the system-git lane.
pub const SMART_STASH_PREFIX: &str = "ai-git: smart checkout to ";
/// Suffix naming the branch the entry was parked away from.
pub const SMART_STASH_FROM: &str = " (from ";
/// Closes the branch name opened by SMART_STASH_FROM.
pub const SMART_STASH_CLOSE: &str = ")";

/// Message for the Smart Checkout stash entry: prefix + target branch + origin.
pub fn smart_stash_message(target: &str, origin: &str) -> String {
    format!("{SMART_STASH_PREFIX}{target}{SMART_STASH_FROM}{origin}{SMART_STASH_CLOSE}")
}

/// Does this stash entry belong to a Smart Checkout? git decorates the message it
/// is handed: both `stash push -m` and libgit2's `stash_save` store the subject
/// behind a branch prefix (measured: passing
/// "ai-git: smart checkout to feature (from main)" yields
/// "On main: ai-git: smart checkout to feature (from main)"), so an equality test
/// against our own string can never match and the parked work would silently stay
/// in the stash. Matching the suffix identifies the entry without restating git's
/// decoration format, which is undocumented and differs for a detached HEAD.
pub fn is_smart_stash_message(message: &str, marker: &str) -> bool {
    message.ends_with(marker)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockedPath {
    pub path: RepoPath,
    pub reason: BlockReason,
}

/// How many blocking paths each [`BlockReason`] accounts for, counted **before the
/// cap**.
///
/// The window cannot answer this, and the difference is not cosmetic. [`cap`] sorts the
/// mixed reasons by path and cuts at [`MAX_BLOCKED_PATHS`], so a hundred locally
/// modified paths under `a/` crowd out an untracked file at `z.txt` — and every decision
/// keyed on "is there a row of reason X in `blocked`" then reads the plan as a plain
/// local-changes refusal. Three decisions are keyed that way, and two of them are
/// load-bearing for data safety: [`crate::app::RepoSession::checkout_branch_stashing`]
/// must refuse when an untracked file is in the way (parking the tracked half gets
/// refused again; parking it too is measured to blend it into the target version and drop
/// the entry — `.tmp/checkoutprobe-1213/matrix32.log` FF1/FF2), and the shell may not
/// offer a delete for an untracked row (D123). A count taken off the window would let a
/// 101-blocker repository into exactly the failure those guards exist to prevent.
///
/// So the tally happens here, on the full list, and the cap is a step after it — the same
/// shape [`RepoSession::checkout_plan_uncapped`] documents for the 「改名」 exit ("a
/// refusal on the capped list would then offer to rename 0 files about to rename five").
/// Kept as one struct rather than three loose counters on [`CheckoutPlan`] because the
/// three are one reading of one list: splitting them invites a caller to update two of
/// the three.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct BlockCounts {
    pub local_changes: usize,
    pub untracked: usize,
    pub staged_removal: usize,
}

impl BlockCounts {
    fn tally(blocked: &[BlockedPath]) -> Self {
        let mut counts = Self::default();
        for row in blocked {
            match row.reason {
                BlockReason::LocalChanges => counts.local_changes += 1,
                BlockReason::Untracked => counts.untracked += 1,
                BlockReason::StagedRemoval => counts.staged_removal += 1,
            }
        }
        counts
    }

    /// The total for one reason. A method rather than three field reads at the call sites
    /// because the callers ask the question "can this exit serve this plan", which is
    /// about a reason rather than about which field it happens to live in.
    pub fn of(&self, reason: BlockReason) -> usize {
        match reason {
            BlockReason::LocalChanges => self.local_changes,
            BlockReason::Untracked => self.untracked,
            BlockReason::StagedRemoval => self.staged_removal,
        }
    }

    pub fn has(&self, reason: BlockReason) -> bool {
        self.of(reason) > 0
    }
}

/// Pre-flight result for a checkout.
///
/// Like `IgnoredListing` (D34) the cap is an owned transformation, so no caller can
/// drop it and none can report a shortened list as if it were the whole story.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct CheckoutPlan {
    pub blocked: Vec<BlockedPath>,
    /// Total before the cap, so the dialog can say `and 812 more`.
    pub blocked_count: usize,
    /// Per-reason totals before the cap — see [`BlockCounts`] for why the window cannot
    /// stand in for them.
    pub by_reason: BlockCounts,
    pub truncated: bool,
}

impl CheckoutPlan {
    pub fn is_blocked(&self) -> bool {
        self.blocked_count > 0
    }

    /// The paths of one reason **inside the display window**.
    ///
    /// Deliberately narrow, and the reason every production caller reads
    /// [`CheckoutPlan::by_reason`] or [`crate::app::RepoSession::checkout_plan_uncapped`]
    /// instead: on a truncated plan this misses rows, which is fine for naming a handful
    /// of paths to a user and wrong for deciding whether an exit may run. Test-only at the
    /// moment; kept because a test that asserts *which* paths the dialog shows is asserting
    /// something the counts cannot express.
    pub fn paths_with(&self, reason: BlockReason) -> Vec<RepoPath> {
        self.blocked
            .iter()
            .filter(|entry| entry.reason == reason)
            .map(|entry| entry.path.clone())
            .collect()
    }

    /// Builds the plan from the worktree state, the target's own difference, and one
    /// on-disk answer per candidate path.
    ///
    /// `target` maps every name the target's difference touches to what that difference
    /// does to the name once the switch is done — see
    /// [`CheckoutPlan::analyse_uncapped`] for why that answer and not just the name, and
    /// for why the third argument is part of the rule rather than an optimisation.
    pub fn analyse<F>(
        changes: &[Change],
        target: &std::collections::BTreeMap<RepoPath, TargetName>,
        probe: F,
    ) -> Self
    where
        F: Fn(&RepoPath) -> Option<bool>,
    {
        Self::cap(Self::analyse_uncapped(changes, target, probe))
    }

    /// [`analyse`](Self::analyse) without the cut: the same rule, every path.
    ///
    /// This is the half the 「改名」 exit needs and `analyse` cannot give it. The cap
    /// sorts the *mixed* reasons together, so a window of a hundred locally modified
    /// paths can crowd out every untracked row while five untracked files are still
    /// in the way — a count taken off `blocked` would then read "0 files to rename"
    /// about to rename five. Only the pre-cap list can answer "how many untracked
    /// paths block this switch", and having the exit re-derive the rule from
    /// `changes` a second time is the drift D123 warns about (one number, two places,
    /// two derivations). So the rule lives here once and the cut is a step after it.
    ///
    /// # The rule
    ///
    /// Every clause is measured on git 2.56 under `.tmp/checkoutprobe-1213/` — the
    /// exit codes are in `matrix.log` (worktree state × target intent), `matrix2.log`
    /// and `matrix3.log` (staged half, empty-directory shapes), `matrix4.log` (a
    /// directory replacing a tracked directory), `matrix5.log`/`matrix6.log` (ignored
    /// squatters), `matrix7.log` and `matrix10.log` (the shapes narrower rules got
    /// wrong, plus their controls), `matrix9.log` (submodules), `matrix11.log` (what
    /// 「改名」 actually clears). Each clause below is quoted with the row that forced
    /// it, because each one exists precisely because a narrower rule got it wrong.
    ///
    /// **1. A name the target touches that is dirty here.** The target stores a
    /// version differing from HEAD (so the checkout will touch it) and the worktree is
    /// dirty for it (so touching it destroys something). Measured: with `a.txt`
    /// modified locally and changed on the target, and `b.txt` modified locally but
    /// identical on the target, git blocks on `a.txt` alone and carries `b.txt`
    /// across untouched — a plain `git diff --name-only <target>` would over-report
    /// by naming `b.txt` too (`matrix.log` wt=M tg=E rc=0).
    ///
    /// A *deletion* is not in that set unless something stands where the blob was, and
    /// the two cases are the same reading read two ways. `matrix.log` wt=D tg=E/M/D is
    /// rc=0 three times: git carries a plain deletion across a switch and does not need
    /// the file back, so a locally deleted path the target also rewrites is not work at
    /// risk. But the very same `.D` row refuses once the name is occupied
    /// (`matrix3.log` Y1/Y2 empty directory, `matrix10.log` K6 target deletes and K7
    /// target renames away, all rc=1): git has to resolve the name, and whatever stands
    /// there is bytes the user never staged. The probe tells the two apart — `.D` plus
    /// a name that is a directory is the occupied case, reported as 「改名」 work by
    /// clause 4; `.D` plus a name that is genuinely absent is the free case, skipped.
    /// (A `.D` whose name is a *file* cannot happen: git reports that row as `M`, since
    /// both sides are non-directories.)
    ///
    /// **2. A name that means two different things on the two sides.** The clause the
    /// first version of this module lacked. `git diff` prints one row per *blob* path
    /// and never mentions a directory, and `git status` collapses a wholly untracked
    /// directory to one row — and collapses further still when a directory replaces a
    /// tracked path, printing only the `.D` row and no `?` row at all (`matrix.log`
    /// wt=T). Neither reading can say whether a name is a file or a folder, while
    /// git's refusal turns on exactly that. The measured shapes:
    ///
    /// | Shape | status row | diff row | git |
    /// | --- | --- | --- | --- |
    /// | untracked **file** `sub`, target adds `sub/deep.txt` | `? sub` | `A sub/deep.txt` | rc=1 「untracked working tree files」 (`matrix6.log` H2) |
    /// | untracked **dir** `sub/` with a file in it, target adds a **file** `sub` | `? sub/mine.txt` | `A sub` + `D sub/x.txt` | rc=1 「lose untracked files」 (`matrix7.log` K4) |
    /// | untracked **dir** `sub/` with a file in it, target only **adds deeper** under `sub` | `? sub/mine.txt` | `A sub/deep.txt` | rc=0 (`matrix10.log` K8) |
    /// | **file** `sub` where a tracked blob `sub/deep.txt` is dirty, target rewrites it | `1 .D … sub/deep.txt` (+ `! sub` if ignored) | `M sub/deep.txt` | rc=1 even when ignored (`matrix7.log` K3, `matrix5.log` G1) |
    ///
    /// So `probe` answers 「is this name occupied, and is it a directory?」 — the same
    /// three-valued question as [`crate::domain::stash::Occupation`] (`None` = nothing
    /// there or unknowable), asked the same way and for the same reason: an unfollowed
    /// `symlink_metadata`, and a missing or unreadable answer means *no block*, because
    /// a false block refuses an operation outright on a guess while a false pass lets
    /// git answer with its own sentence. It is called at most once per candidate path,
    /// only for paths that share a name prefix with the target difference, so a clean
    /// checkout of an ordinary repository probes nothing.
    ///
    /// Two halves of that question are load-bearing, and the two rc=0 rows above pin
    /// them. Occupancy of a name the target touches blocks whatever the target means to
    /// do there (K6/K7 refuse on a delete and a rename-away), but occupancy of a name
    /// that is only a *path prefix* of the target's paths does not: git happily builds a
    /// directory through an untracked folder (K8/K9 rc=0, S6, Y3), which is why the
    /// directory-in-the-way half needs the target to want a **file at that very name**
    /// (an add/delete row naming it, measured by rule 1's untracked branch or by the
    /// ancestor walk) and not merely something underneath. The file-in-the-way half is
    /// the mirror image: a file on a name is fatal only when git must *open a directory
    /// through* that name, and then it is fatal even for an ignored file (K3 rc=1)
    /// because nothing is being overwritten — git simply cannot build there.
    ///
    /// **3. Ignored squatters need no clause, and must not get one.** A path matched by
    /// `.gitignore` never appears in the change model at all (the read is
    /// `status --porcelain=v2 --untracked-files=normal`, and `!` rows are a separate
    /// read), so rules 1 and 2 cannot fire on one — which is exactly right for the class
    /// where git is lenient (`matrix6.log` H1 file / H3 directory, both rc=0 where the
    /// unignored controls H2/H4 both rc=1). It is equally right that the *tracked* half
    /// stays fatal for an ignored squatter (G1, K3): that refusal is driven by the `.D`
    /// row, which ignore rules do not suppress. A clause that tried to special-case
    /// ignored paths would get one of those two families wrong.
    ///
    /// **4. The occupancy shapes are 「改名」 work, not local changes.** Where the name
    /// on disk is occupied by something the user never staged, the tracked-work recovery
    /// cannot help — an untracked file or folder is nothing for 「暂存并切换」 to park —
    /// and 「放弃」 would delete bytes the change model attributes to a different
    /// operation. Renaming the name the rule *prints* aside clears all of them: measured
    /// rc=0 with the bytes intact under the new name for the ignored file (`matrix11.log`
    /// R1), the plain file (R2, R4), and the directory with untracked work inside (R3),
    /// plus the empty-directory forms in `matrix8.log`. Those rows therefore carry
    /// [`BlockReason::Untracked`] even when the status also reports a deletion at the
    /// same path — the blob is "deleted" only because something else stands where it was.
    ///
    /// **5. A staged removal whose name the target still fills is index work.** A deletion
    /// that exists only in the index (`git rm --cached f`, 「停止跟踪此文件」) is the one
    /// deletion rule 1 cannot carry across a switch, and rule 1's probe cannot see it
    /// either: what stands at the name may be the very bytes the index just stopped
    /// tracking. What decides is whether the target's own difference still **fills** the
    /// name once the switch is done, which is why the caller hands over a
    /// [`TargetName`] per name instead of a set of names:
    ///
    /// | Local row | Target's row for that name | git |
    /// | --- | --- | --- |
    /// | `1 D. N… 000000` + `? f` (companion on disk) | `M f` | rc=1 「local changes」 (`matrix25.log` BB1, `matrix27.log` DD1) |
    /// | `1 D. N… 000000`, name empty | `M f` | rc=1 「local changes」 (`matrix27.log` DD3) |
    /// | `1 D. N… 000000` | `T f` (typechange) | rc=1 「local changes」 (`matrix30.log` GG1) |
    /// | `1 D. S… 000000` (mount, checkout present or gone) | `M mods` | rc=1 「local changes」 (`matrix24.log` AA1, `matrix29.log` EE1) |
    /// | `1 D. N… 000000` + `? f` | `D f` | rc=1 but 「untracked working tree **would be removed**」 (`matrix27.log` DD2) |
    /// | `1 D. N… 000000` + `? f` | `R f → g` | rc=1, same untracked sentence (`matrix27.log` DD5) |
    /// | `1 D. N… 000000`, name empty | `D f` / `R f → g` | rc=0 (`matrix27.log` DD4, DD9) |
    /// | `1 D. S… 000000` + `? mods/` | `D mods` / move | rc=0 (`matrix24.log` AA2, AA3) |
    ///
    /// So the row is reported when the target ends the switch holding an object at the name
    /// ([`TargetName::Fills`]) and left alone when the target vacates it
    /// ([`TargetName::Vacates`]), which is rc=0 in every cell where nothing occupies the
    /// name. Where the companion is still on disk and the target
    /// vacates the name, git refuses for the *untracked* reason; `rank` keeps this reason on
    /// the name because the untracked half is what 「改名」 can clear and this half is what
    /// 「取消暂存」 clears, and the two are the same one click for the user: the untracked
    /// row is the shadow the staged removal itself cast.
    ///
    /// The row is reported under its own reason rather than as
    /// [`BlockReason::LocalChanges`] because the three exits this dialog offers are not
    /// equally true here, which is the whole contract of the dialog (DESIGN.md 2.10.4):
    ///
    /// - **An index-only `git reset -- <path>` clears it every time and touches no
    ///   bytes** — `matrix26.log` CC1 (blob), CC4 (mount, child checkout still on disk),
    ///   `matrix27.log` DD6, `matrix29.log` EE1b, `matrix30.log` GG1. That is
    ///   「取消暂存并切换」, and it is the reason this row gets a reason of its own: the
    ///   dialog would otherwise lead with an exit that either destroys bytes the user
    ///   never risked losing or silently drops the intent they staged.
    /// - **The discard lane clears it too, and honestly.** This is the force-checkout
    ///   exit the engine really runs — [`crate::ports::GitWrite::rollback_paths`], which
    ///   force-checkouts HEAD restricted to the paths and then resets those index entries
    ///   (`adapters/git2.rs`) — whose CLI analogue `git checkout HEAD -- <path>` is
    ///   measured to clear all four shapes with the switch then succeeding
    ///   (`matrix31.log` HH1 blob with companion, HH2 without, HH3 mount with the child
    ///   checkout present, HH4 with it gone). It is destructive in the way the button says:
    ///   HH1 ends with the on-disk copy replaced by HEAD's version. An earlier draft of
    ///   this clause claimed 放弃 silently failed here, measured with
    ///   `git restore --source=HEAD --worktree -- <path>` (CC2, CC5, DD8) — that argv is
    ///   [`crate::domain::restore`]'s discard-a-file command, not this dialog's exit, and
    ///   the distinction is what decides whether 放弃 stays on the button row at all. It
    ///   does, and DD8 is still worth remembering: the worktree-only argv *materialises*
    ///   the file from HEAD while clearing nothing.
    /// - **「暂存并切换」 must not be offered.** A plain `git stash push` does clear the
    ///   block (`matrix25.log` BB3, `matrix27.log` DD7) — the block is not the problem, the
    ///   bring-back is. Following it with the switch and then the pop: with the companion
    ///   still on disk the pop answers `Already up to date`, drops the entry and leaves the
    ///   target's bytes, so the staged removal is **silently discarded** (`matrix32.log`
    ///   FF1); with the companion absent the pop returns
    ///   `CONFLICT (modify/delete)`, leaves an `u UD` unmerged row and keeps the entry
    ///   (FF2); and on a gitlink row the push creates no entry at all, the same
    ///   `matrix24.log` AA-plain measurement that already bars a mount from the stash lane
    ///   (FF3). The session therefore refuses the stash verb on any such row and the dialog
    ///   replaces its primary action with 「取消暂存并切换」.
    ///
    /// A gitlink row whose staged column does not move HEAD's object keeps falling through
    /// to the skip below: `matrix16.log` Q1 measures a staged bump switching. Two staged
    /// shapes refuse and are treated differently, on purpose:
    ///
    /// - A staged **removal** of a mount (`1 D. S… 160000 000000`) is reported by rule 5
    ///   (AA1, EE1). It is exempt from the mount skip because the command that clears it
    ///   cannot write into the child (`matrix26.log` CC4, child checkout intact).
    /// - A staged **typechange** of a mount (`1 TD S…`, `matrix30.log` GG2) stays skipped.
    ///   It does refuse, but no kind-shaped test can be built for it: JJ1/JJ2 refuse against
    ///   targets that delete and rename-away the name and JJ3 switches against a target
    ///   holding the same gitlink, so the real predicate compares the index entry with the
    ///   target's tree entry — a read this pre-check deliberately does not perform, because
    ///   it runs on the watch cadence and would need a tree walk per staged candidate. The
    ///   cost of the skip is one false pass on a rare state (HEAD stores a blob at a name
    ///   that later holds a nested repository the user staged over it), and git's own
    ///   refusal still reaches the user through the error lane. Closing it means carrying
    ///   the target's entries, not another kind test.
    ///
    /// A staged typechange of a real blob is excluded for a different reason: with
    /// `core.fileMode=false`, git's default on Windows, a staged mode change is not reported
    /// as a typechange at all — it prints `1 M.` (`matrix33.log` II1) — so rule 1 owns it,
    /// which is also where 「暂存并切换」 has its designed exit.
    ///
    /// A submodule mount is skipped whatever its shape, with one exception stated below.
    /// `matrix9.log` S1/S2 showed git reports a dirty mount as one gitlink row (`AM S.MU`)
    /// and prints **no** row for untracked work inside the mount even with
    /// `--untracked-files=all`, so 「改名」 can never be offered on one. The follow-up probes
    /// then measured the rest of the mount shapes, and all of them but one switch: dirt
    /// inside (`matrix15.log` P3), dirt plus `submodule.recurse=true` (P2, which prints
    /// 「Entry 'mods/inside.txt' not uptodate. Cannot merge.」 and still switches), a staged
    /// bump the target also bumps (`matrix16.log` Q1, where the switch silently drops the
    /// staged bump), a mount whose `.git` was deleted with work left inside (`matrix14.log`
    /// N2), a deinitialized or replaced mount (`matrix12.log` L2, `matrix13.log` M1/M2/M4),
    /// a clean mount whose gitlink the target bumps (L3): rc=0 throughout, while the dirty
    /// *blob* beside the mount is what git names (P1 rc=1). A rule that reported those rows
    /// would therefore false-block the switch and offer exits this dialog cannot honour:
    /// 「暂存并切换」 would park a gitlink row that restores nothing the user lost — measured
    /// in `matrix24.log` AA-plain, where a plain `git stash push` on exactly that state
    /// creates **no entry at all** (`stashList=[]`) and the switch is refused anyway — and
    /// 「放弃」 would run a worktree restore over a child repository, measured in
    /// `matrix26.log` CC5 to return rc=0 while changing nothing.
    ///
    /// The one mount shape that does refuse is a staged **removal** whose name the target
    /// still fills (rule 5), and it is exempt from this skip because the command that
    /// clears it — an index-only `git reset -- <path>` — cannot write into the child: the
    /// child checkout is measured intact afterwards (`matrix26.log` CC4).
    ///
    /// Skipping the row-driven rules has one more consequence to keep honest: a mount name
    /// can still reach this analysis through an untracked row, twice over — git prints
    /// `? mods/` beside the staged gitlink removal (`matrix20.log` W1, `matrix24.log` AA1),
    /// and the directory-in-the-way loop below iterates the *target's* names without looking
    /// at any row. Both read that companion as an occupier. Neither may: git prints no
    /// untracked row at or below an active, deinitialized or replaced mount (S2, L2,
    /// M1/M2/M4), so the one such row that exists is always that companion, and a mount name
    /// the target vacates switches with rc=0 (`matrix24.log` AA2, `matrix23.log` Z1–Z4). Both
    /// places therefore ask [`mount_names`](analyse_uncapped's local), the set of names the
    /// status read itself calls mounts. Without that test the AA2 state would be offered as
    /// 「改名」 work on a legal switch — and renaming the child checkout aside is measured not
    /// to clear the block on the state where a block does exist (BB7), so the offer would be
    /// wrong on both sides of the target's kind.
    ///
    /// Conflicts are deliberately absent: an operation in progress is surfaced by
    /// the conflict banner (2.10.2) and refuses the checkout through its own code,
    /// not through a recovery offer that would only add a second conflict.
    pub fn analyse_uncapped<F>(
        changes: &[Change],
        target_names: &std::collections::BTreeMap<RepoPath, TargetName>,
        probe: F,
    ) -> Vec<BlockedPath>
    where
        F: Fn(&RepoPath) -> Option<bool>,
    {
        let mut probe = Probe::new(probe);
        // Membership in the target's difference, which is what most clauses ask; the per
        // name answer in `target_names` is for the one question membership cannot
        // distinguish (rule 5: does the target still fill the name, or vacate it).
        let changed_on_target: BTreeSet<RepoPath> = target_names.keys().cloned().collect();
        // "Does the target want a path *below* this name" — asked once per candidate
        // name instead of once per pair of rows.
        let target_parents = strict_ancestors(changed_on_target.iter());
        // Names that hold untracked work, either directly or further down. Git prints one
        // collapsed row for a wholly untracked directory (`? sub/`), so the row's own path
        // is part of the answer, not just its ancestors. Note what this set does *not*
        // contain: git prints no row at all for work inside a directory that replaced a
        // tracked path (`matrix10.log` K6/K7 status is the `.D` row alone) nor for an empty
        // directory (`matrix12.log` L1 status is empty) — which is why the clauses below
        // ask it only where its answer is sufficient, never where it is required.
        let untracked_here_or_below: BTreeSet<RepoPath> = {
            let rows: Vec<&RepoPath> = changes
                .iter()
                .filter(|change| change.kind == ChangeKind::Untracked)
                .map(|change| &change.path)
                .collect();
            let mut names: BTreeSet<RepoPath> = rows.iter().map(|path| (*path).clone()).collect();
            names.extend(strict_ancestors(rows));
            names
        };

        // Names the status read itself calls submodule mounts. A `?` record carries no
        // `sub` column, so the only thing that can tie an untracked row to a mount is
        // another row of the same read: git prints `1 D. S... 160000 000000 000000 … mods`
        // *and* `? mods/` for `git rm --cached <mount>` (`.tmp/checkoutprobe-1213/matrix20.log`
        // W1) because the child checkout stays on disk once the index stops tracking it.
        // No other state pairs the two rows — a path the index tracks cannot be untracked —
        // so this set is exactly "untracked rows that are a submodule checkout".
        let mount_names: BTreeSet<RepoPath> = changes
            .iter()
            .filter(|change| change.submodule)
            .map(|change| change.path.clone())
            .collect();
        let mut reasons: std::collections::BTreeMap<RepoPath, BlockReason> =
            std::collections::BTreeMap::new();
        // A path can appear twice in the status (staged and unstaged rows); the user
        // reads one row per file. Insertion order does not matter because
        // `note` keeps the stronger claim on a name, see `BlockReason::rank`.
        for change in changes {
            if change.kind == ChangeKind::Conflict {
                continue;
            }
            // A submodule mount is never this dialog's business, whatever its shape:
            // git answers rc=0 for dirt inside the mount (`matrix15.log` P3), for dirt
            // plus `submodule.recurse=true` (P2), for a staged bump the target also
            // bumps (`matrix16.log` Q1 — the switch drops the staged bump), for a mount
            // whose `.git` was deleted with work left inside (`matrix14.log` N2), for a
            // deinitialized mount replaced by a plain directory (`matrix12.log` L2), and
            // for a clean mount whose gitlink the target bumps (L3). What it refuses on,
            // in the same status output, is the dirty *blob* beside the mount (P1 rc=1
            // names `blob.txt`). So no mount shape is worth reporting, and reporting one
            // would offer exits this dialog cannot honour: 「暂存并切换」 would park a
            // gitlink row that restores nothing the user lost, and 「放弃」 would run a
            // restore over a child repository.
            //
            // One shape escapes that skip, and it is a *staged* record rather than anything
            // about the child: a row whose staged column drops HEAD's object at that name
            // while the worktree keeps what was there (`1 D. S…`, `matrix24.log` AA1,
            // `matrix29.log` EE1). That row is exempt below and handled by rule 5, because
            // what blocks is the index and the only command that reaches it is an index-only
            // reset, measured to leave the child checkout intact (`matrix26.log` CC4). A
            // staged *typechange* of a mount (`1 TD S…`, `matrix30.log` GG2) also refuses,
            // but is deliberately not exempted: see [`stage_empties_entry`] for why no
            // kind-shaped test can decide that family without false-blocking JJ3.
            //
            // The flag is read per row rather than resolved against
            // [`crate::ports::GitRead::submodule_listing` because that read costs three
            // spawns, one measured at +39.9% because it descends into every child
            // (`cli.rs`'s `--ignore-submodules=none` note), while this analysis runs on
            // the watch cadence. See [`Change::submodule`] for where the flag comes from.
            if change.submodule && !stage_empties_entry(change) {
                continue;
            }
            if change.kind == ChangeKind::Untracked {
                // An untracked row sitting on a name the status itself calls a submodule
                // mount is not occupancy in rule 2's sense. Git prints no `?` row at or
                // below an active, deinitialized or replaced mount (`matrix9.log` S2,
                // `matrix12.log` L2, `matrix13.log` M1/M2/M4), so the one such row that
                // exists is the companion a staged gitlink removal leaves behind — the child
                // checkout the index just stopped tracking (`matrix20.log` W1,
                // `matrix24.log` AA1). Reading that shadow as 「改名」 work is measured wrong
                // in both directions: renaming it aside does not clear the block when the
                // target fills the name (`matrix25.log` BB7) and the switch is free when the
                // target vacates it (AA2, AA3, rc=0). Rule 5 owns the first half and nothing
                // needs to say the second.
                if mount_names.contains(&change.path) {
                    continue;
                }
                if changed_on_target.contains(&change.path) {
                    // Something untracked sits on a name the target needs, in either
                    // direction: a file where it adds a file (`matrix6.log` H2) or a
                    // folder where it adds a file (`matrix3.log` Y4).
                    note(&mut reasons, change.path.clone(), BlockReason::Untracked);
                    continue;
                }
                // A file standing where the target opens a directory. The name itself is
                // not one of the target's paths, so no dirty-row test can see it
                // (`matrix6.log` H2: `? sub` against `A sub/deep.txt`). A *directory*
                // here is not a refusal: git builds the target's paths inside it and
                // leaves the untracked work beside them (`matrix10.log` K8/K9 rc=0).
                if target_parents.contains(&change.path) && probe.is_file(&change.path) {
                    note(&mut reasons, change.path.clone(), BlockReason::Untracked);
                }
                continue;
            }
            if !changed_on_target.contains(&change.path) {
                continue;
            }
            if change.kind == ChangeKind::Deleted {
                // Rule 5, asked before the occupancy probes: a deletion recorded only in the
                // index blocks on the index, and reading the worktree first would misfile it.
                // The order is measurable, not cosmetic — with a companion still on disk the
                // name is occupied (`is_dir` or the `?` row) and 「改名」 is measured not to
                // clear it (`matrix25.log` BB2/BB7), while `git reset -- <path>` does (CC1).
                //
                // The clause is keyed on what the target does to the name because that is what
                // the refusal follows for every shape this reports: the target filling the name
                // refuses (BB1, DD1, DD3, GG1, AA1, EE1), the target vacating it is free
                // (DD4, DD9, AA2, AA3). [`stage_empties_entry`] names the one family where
                // that correspondence breaks (a staged gitlink typechange, JJ1–JJ3), and it
                // stays out of the clause rather than being guessed at.
                if stage_empties_entry(change) {
                    if target_names.get(&change.path) == Some(&TargetName::Fills) {
                        note(
                            &mut reasons,
                            change.path.clone(),
                            BlockReason::StagedRemoval,
                        );
                    }
                    // A mount stops here whatever the answer. Below this point every branch
                    // reads the child checkout as an occupier of the name, and a staged gitlink
                    // removal whose name the target vacates switches with rc=0
                    // (`matrix24.log` AA2, AA3): reporting it would offer 「改名」 on a legal
                    // switch and then refuse the stash verb that removal already forbids.
                    if change.submodule {
                        continue;
                    }
                }
                if probe.is_dir(&change.path) {
                    // A tracked blob whose name is now a directory: the `Deleted` row is
                    // git reading "no file here" through an occupier the user never
                    // staged. Renaming that occupier aside is the only exit that can
                    // work — there is no tracked content to park and nothing to restore —
                    // so the row is 「改名」 work even though git's own sentence blames
                    // local changes or a directory loss (`matrix.log` wt=T,
                    // `matrix3.log` Y1/Y2, `matrix10.log` K6/K7, cleared by rename in
                    // `matrix8.log` and `matrix11.log` R2).
                    //
                    // A submodule mount cannot reach here: gitlink rows are skipped
                    // before any rule reads them, and a mount whose directory is gone
                    // probes `None` anyway (`matrix9.log` S3, `matrix12.log` L2 — both
                    // switch with rc=0). So this clause can never offer to rename a
                    // checkout.
                    note(&mut reasons, change.path.clone(), BlockReason::Untracked);
                    continue;
                }
                // Rule 2's other direction, keyed off the target's row because the
                // squatter is invisible: a *file* on one of this path's ancestor names
                // means git cannot build the directory the path needs. It refuses even
                // when the squatter is ignored, because nothing is being overwritten —
                // git simply has nowhere to put the file (`matrix7.log` K3 rc=1, and the
                // ignored row there is `! sub`, absent from the change model). Measured
                // rc=0 without an occupied ancestor (`matrix.log` wt=D rows,
                // `matrix2.log` S2).
                if let Some(ancestor) = strict_ancestors_of(&change.path)
                    .into_iter()
                    .find(|ancestor| probe.is_file(ancestor))
                {
                    note(&mut reasons, ancestor, BlockReason::Untracked);
                    continue;
                }
                // A local deletion the target also rewrites carries across the switch:
                // git has nothing to write back, so there is no work at risk
                // (`matrix.log` wt=D tg=E/M/D rc=0 three times). A staged deletion of a
                // file that is still on disk keeps its own `M`/`A` worktree row and is
                // handled by the arm below, never here (`matrix2.log` S1/S3b rc=1).
                continue;
            }
            // Rule 1: the name is dirty and the target needs it.
            note(&mut reasons, change.path.clone(), BlockReason::LocalChanges);
        }

        // The target's own names, checked for a directory that is in the way. No status
        // row exists at such a name — the untracked work is deeper and the target's path
        // is not a worktree row — so no iteration over `changes` can find it
        // (`matrix7.log` K4: `? sub/mine.txt` against `A sub` + `D sub/x.txt`).
        //
        // The name has to be *the target's own*, which is the boundary between the two
        // answers that look identical from the worktree: git builds a directory through
        // untracked work (`sub/deep.txt` with `sub/mine.txt` beside it, `matrix10.log`
        // K8/K9 rc=0) but needs the name vacated when it stores a file at that very name
        // (`matrix7.log` K4 rc=1). Membership in `changed_on_target` is exactly that
        // question, so no extra walk over ancestors is needed — an ancestor that is one
        // of the target's names is visited as a target name.
        for path in changed_on_target {
            // A mount name is never a directory in the way. Git prints no untracked row
            // inside a mount, so the only `?` row at such a name is the child checkout a
            // staged gitlink removal left behind (`RepoPath::from_git_output` trims its
            // trailing slash, which is what makes the two rows join) and the refusal on the
            // AA1 state is rule 5's, not this one. Measured: renaming that child aside leaves
            // the block (`matrix25.log` BB7) and a target that vacates the name switches
            // (AA2, AA3) — so this loop can neither help nor need to warn.
            if mount_names.contains(&path) {
                continue;
            }
            if probe.is_dir(&path) && untracked_here_or_below.contains(&path) {
                note(&mut reasons, path.clone(), BlockReason::Untracked);
            }
        }
        reasons
            .into_iter()
            .map(|(path, reason)| BlockedPath { path, reason })
            .collect()
    }

    /// Sorts, then cuts to `MAX_BLOCKED_PATHS`. Same reasoning as `IgnoredListing::cap`:
    /// which rows survive has to be a function of the paths, not of the order the
    /// engine happened to walk the tree, or the same repository shows a different
    /// list on every refresh.
    ///
    /// The per-reason tally is taken from the full list, before the cut, so that the cut
    /// cannot change what a plan is said to contain — see [`BlockCounts`].
    pub fn cap(blocked: Vec<BlockedPath>) -> Self {
        let blocked_count = blocked.len();
        let by_reason = BlockCounts::tally(&blocked);
        let truncated = blocked_count > MAX_BLOCKED_PATHS;
        let mut blocked = blocked;
        blocked.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.reason.cmp(&b.reason)));
        blocked.truncate(MAX_BLOCKED_PATHS);
        Self {
            blocked,
            blocked_count,
            by_reason,
            truncated,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::change::Stage;

    fn change(text: &str, kind: ChangeKind, stage: Stage) -> Change {
        Change::new(RepoPath::new(text).expect("valid path"), kind, stage)
    }

    /// A gitlink row: the flag the status read's `sub` column sets (`cli.rs`'s `push_xy`),
    /// which is the only thing that lets this analysis recognise a submodule mount.
    fn mount(text: &str, kind: ChangeKind, stage: Stage) -> Change {
        change(text, kind, stage).with_submodule()
    }

    /// The target's own difference, spelled with the letters the probe logs use, so a test
    /// reads as the cell it replays: `"M a.txt"` is `tg=M` for that name and `"D a.txt"` is
    /// `tg=D`. Each letter resolves to the answer the rule actually asks — `M`/`A`/`T` fill
    /// the name, `D` vacates it — and `"R old new"` is deliberately two answers, because one
    /// letter means opposite things on its two names: the source is vacated, the destination
    /// is filled. That split is exactly why [`TargetName`] exists instead of a letter.
    fn target(spec: &[&str]) -> std::collections::BTreeMap<RepoPath, TargetName> {
        let mut names = std::collections::BTreeMap::new();
        for row in spec {
            let mut words = row.split_whitespace();
            let letter = words.next().unwrap_or_else(|| panic!("empty target row"));
            let fills = match letter {
                "M" | "A" | "T" => true,
                "D" => false,
                "R" => true,
                other => panic!("unknown target letter {other:?}"),
            };
            let first = words
                .next()
                .unwrap_or_else(|| panic!("target row {row:?} has no path"));
            if letter == "R" {
                names.insert(
                    RepoPath::new(first).expect("valid path"),
                    TargetName::Vacates,
                );
                let second = words
                    .next()
                    .unwrap_or_else(|| panic!("rename {row:?} has no destination"));
                names.insert(
                    RepoPath::new(second).expect("valid path"),
                    TargetName::Fills,
                );
                continue;
            }
            names.insert(
                RepoPath::new(first).expect("valid path"),
                if fills {
                    TargetName::Fills
                } else {
                    TargetName::Vacates
                },
            );
        }
        names
    }

    /// Fixed on-disk answers for the occupancy question, in the two forms the probe can
    /// actually return: `"dir sub"` and `"file sub"`. A name that is absent here answers
    /// `None`, which is what the real probe reports for a path that does not exist.
    fn occupancy(rows: &[&str]) -> impl Fn(&RepoPath) -> Option<bool> {
        let mut answers: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
        for row in rows {
            let (letter, name) = row
                .split_once(' ')
                .unwrap_or_else(|| panic!("occupancy row {row:?} needs a letter and a name"));
            answers.insert(
                name.to_string(),
                match letter {
                    "dir" => true,
                    "file" => false,
                    other => panic!("unknown occupancy letter {other:?}"),
                },
            );
        }
        move |path: &RepoPath| answers.get(path.as_str()).copied()
    }

    #[test]
    fn only_paths_dirty_and_changed_on_the_target_block() {
        // The measured case: "b.txt" is modified locally but identical on the target,
        // so the checkout does not touch it and must not be offered as lost work.
        let plan = CheckoutPlan::analyse(
            &[
                change("a.txt", ChangeKind::Modified, Stage::Unstaged),
                change("b.txt", ChangeKind::Modified, Stage::Unstaged),
            ],
            &target(&["M a.txt", "M c.txt"]),
            occupancy(&[]),
        );
        assert_eq!(plan.blocked_count, 1);
        assert_eq!(plan.blocked[0].path.as_str(), "a.txt");
        assert_eq!(plan.blocked[0].reason, BlockReason::LocalChanges);
        assert!(plan.is_blocked());
    }

    #[test]
    fn untracked_path_blocks_only_when_the_target_adds_it() {
        let plan = CheckoutPlan::analyse(
            &[
                change("notes.md", ChangeKind::Untracked, Stage::Unstaged),
                change("scratch.md", ChangeKind::Untracked, Stage::Unstaged),
            ],
            &target(&["A notes.md"]),
            occupancy(&["file notes.md", "file scratch.md"]),
        );
        assert_eq!(plan.blocked.len(), 1);
        assert_eq!(plan.blocked[0].reason, BlockReason::Untracked);
        assert_eq!(
            plan.paths_with(BlockReason::Untracked)[0].as_str(),
            "notes.md",
        );
        assert!(plan.paths_with(BlockReason::LocalChanges).is_empty());
    }

    #[test]
    fn staged_and_unstaged_rows_for_one_path_yield_one_blocker() {
        let plan = CheckoutPlan::analyse(
            &[
                change("a.txt", ChangeKind::Modified, Stage::Staged),
                change("a.txt", ChangeKind::Modified, Stage::Unstaged),
            ],
            &target(&["M a.txt"]),
            occupancy(&["file a.txt"]),
        );
        assert_eq!(plan.blocked_count, 1);
    }

    #[test]
    fn conflicts_are_left_to_the_conflict_banner() {
        let plan = CheckoutPlan::analyse(
            &[change("a.txt", ChangeKind::Conflict, Stage::Unstaged)],
            &target(&["M a.txt"]),
            occupancy(&["file a.txt"]),
        );
        assert!(!plan.is_blocked());
    }

    #[test]
    fn untouched_worktree_produces_a_clean_plan() {
        assert!(!CheckoutPlan::analyse(&[], &target(&["M a.txt"]), occupancy(&[])).is_blocked());
        let clean = CheckoutPlan::analyse(&[], &target(&[]), occupancy(&[]));
        assert_eq!(clean.blocked_count, 0);
        assert!(!clean.truncated);
    }

    // --------------------------------------------------------------------------------
    // The measured cells. One test per class of state, named after the probe log that
    // forced the clause; the log lines are quoted on the clause itself. A new shape
    // belongs here as a new cell, and a cell that stops matching git is a bug in the rule.
    // --------------------------------------------------------------------------------

    #[test]
    fn a_local_deletion_the_target_rewrites_carries_across_the_switch() {
        // `matrix.log` wt=D tg=E/M/D is rc=0 three times: git has nothing to write back.
        for spec in [
            vec![],
            vec!["M a.txt"],
            vec!["D a.txt"],
            vec!["R a.txt b.txt"],
        ] {
            let plan = CheckoutPlan::analyse(
                &[change("a.txt", ChangeKind::Deleted, Stage::Unstaged)],
                &target(&spec),
                occupancy(&[]),
            );
            assert!(!plan.is_blocked(), "for target {spec:?}");
        }
    }

    #[test]
    fn a_directory_where_a_deleted_blob_was_is_rename_work() {
        // `matrix3.log` Y1/Y2, `matrix10.log` K6/K7: the `.D` row is git reading "no file
        // here" through an occupier the user never staged, and 「改名」 is the only exit
        // that can work. The reason is Untracked even though git's sentence blames
        // local changes.
        let plan = CheckoutPlan::analyse(
            &[change("a.txt", ChangeKind::Deleted, Stage::Unstaged)],
            &target(&["M a.txt"]),
            occupancy(&["dir a.txt"]),
        );
        assert_eq!(plan.paths_with(BlockReason::Untracked).len(), 1);
    }

    #[test]
    fn a_file_on_an_ancestor_name_stops_a_target_path_being_built() {
        // `matrix7.log` K3 rc=1: HEAD tracks `sub/x.txt`, `sub` is a plain file on disk
        // (so the status reads the blob as deleted), and the target rewrites that name. The
        // squatter is invisible in the change model — there it is `! sub`, an ignored row
        // this read never sees — so the ancestor walk is the only thing that can name it,
        // and it names the squatter rather than the target's path because that is what the
        // user has to move.
        let plan = CheckoutPlan::analyse(
            &[change("sub/x.txt", ChangeKind::Deleted, Stage::Unstaged)],
            &target(&["M sub/x.txt"]),
            occupancy(&["file sub"]),
        );
        let untracked = plan.paths_with(BlockReason::Untracked);
        assert_eq!(untracked.len(), 1);
        assert_eq!(untracked[0].as_str(), "sub");
    }

    #[test]
    fn untracked_work_beside_a_target_directory_is_not_a_blocker() {
        // `matrix10.log` K8/K9 rc=0: git builds its paths inside the directory and leaves
        // the untracked work beside them. Only a file the target stores at the very name
        // (`matrix7.log` K4, next test) needs the directory vacated.
        let plan = CheckoutPlan::analyse(
            &[change(
                "sub/mine.txt",
                ChangeKind::Untracked,
                Stage::Unstaged,
            )],
            &target(&["A sub/deep.txt"]),
            occupancy(&["dir sub"]),
        );
        assert!(!plan.is_blocked());
    }

    #[test]
    fn a_directory_on_a_name_the_target_stores_a_file_in_is_rename_work() {
        // `matrix7.log` K4 rc=1: `? sub/mine.txt` against a target that stores `sub` as a
        // file. No status row exists at `sub`, so only the loop over the target's own
        // names can find this.
        let plan = CheckoutPlan::analyse(
            &[change(
                "sub/mine.txt",
                ChangeKind::Untracked,
                Stage::Unstaged,
            )],
            &target(&["A sub", "D sub/x.txt"]),
            occupancy(&["dir sub"]),
        );
        let untracked = plan.paths_with(BlockReason::Untracked);
        assert_eq!(untracked.len(), 1);
        assert_eq!(untracked[0].as_str(), "sub");
    }

    #[test]
    fn a_dirty_mount_switches_and_is_never_reported() {
        // `matrix15.log` P3 (dirt inside), `matrix16.log` Q1 (staged bump the target also
        // bumps): rc=0 for every mount shape that leaves HEAD's object in the index. The
        // status carries the mount as one gitlink row, so the rule has to read the flag.
        for (kind, stage) in [
            (ChangeKind::Modified, Stage::Unstaged),
            (ChangeKind::Modified, Stage::Staged),
            (ChangeKind::TypeChanged, Stage::Unstaged),
        ] {
            let plan = CheckoutPlan::analyse(
                &[mount("mods", kind, stage)],
                &target(&["M mods"]),
                occupancy(&["dir mods"]),
            );
            assert!(!plan.is_blocked(), "for staged={stage:?} kind={kind:?}");
        }
    }

    #[test]
    fn a_staged_removal_blocks_when_the_target_fills_the_name() {
        // The six blocking cells of rule 5 (`matrix25.log` BB1, `matrix27.log` DD1/DD3,
        // `matrix30.log` GG1, `matrix24.log` AA1, `matrix29.log` EE1) over three worktree
        // shapes: companion on disk, name empty, and a mount whose child checkout stays.
        let cases: &[(&str, Vec<Change>, &[&str])] = &[
            (
                "blob with companion",
                vec![
                    change("f.txt", ChangeKind::Deleted, Stage::Staged),
                    change("f.txt", ChangeKind::Untracked, Stage::Unstaged),
                ],
                &["file f.txt"],
            ),
            (
                "name empty",
                vec![change("f.txt", ChangeKind::Deleted, Stage::Staged)],
                &[],
            ),
            (
                "mount",
                vec![mount("mods", ChangeKind::Deleted, Stage::Staged)],
                &["dir mods"],
            ),
            (
                "mount with companion",
                vec![
                    mount("mods", ChangeKind::Deleted, Stage::Staged),
                    change("mods", ChangeKind::Untracked, Stage::Unstaged),
                ],
                &["dir mods"],
            ),
        ];
        for (label, changes, on_disk) in cases {
            for spec in [vec!["M f.txt"], vec!["A f.txt"], vec!["T f.txt"]] {
                let name = if label.contains("mount") {
                    "mods"
                } else {
                    "f.txt"
                };
                let spec: Vec<String> = spec
                    .iter()
                    .map(|row| format!("{} {name}", &row[..1]))
                    .collect();
                let spec: Vec<&str> = spec.iter().map(String::as_str).collect();
                let plan = CheckoutPlan::analyse(changes, &target(&spec), occupancy(on_disk));
                let staged = plan.paths_with(BlockReason::StagedRemoval);
                assert_eq!(staged.len(), 1, "{label} against {spec:?}");
                assert_eq!(staged[0].as_str(), name, "{label}");
                // The companion is the shadow this row cast; rank() keeps it off the list
                // because 「改名」 is measured not to clear the block (BB2, BB7).
                assert!(
                    plan.paths_with(BlockReason::Untracked).is_empty(),
                    "{label} against {spec:?}"
                );
            }
        }
    }

    #[test]
    fn a_staged_removal_is_free_when_the_target_vacates_an_empty_name() {
        // `matrix27.log` DD4 (target deletes) and DD9 (target renames away), and the mount
        // pair `matrix24.log` AA2/AA3: rc=0 because both sides want the name empty.
        for spec in [vec!["D f.txt"], vec!["R f.txt other.txt"]] {
            let plan = CheckoutPlan::analyse(
                &[change("f.txt", ChangeKind::Deleted, Stage::Staged)],
                &target(&spec),
                occupancy(&[]),
            );
            assert!(!plan.is_blocked(), "for target {spec:?}");
        }
    }

    #[test]
    fn a_staged_removal_whose_companion_the_target_vacates_is_rename_work() {
        // `matrix27.log` DD2 (target deletes) and DD5 (renames away): still rc=1, but with
        // 「untracked working tree files would be removed」 — git protects the bytes, so the
        // row is 「改名」 work, which is the one exit that clears it (R2).
        for spec in [vec!["D f.txt"], vec!["R f.txt other.txt"]] {
            let plan = CheckoutPlan::analyse(
                &[
                    change("f.txt", ChangeKind::Deleted, Stage::Staged),
                    change("f.txt", ChangeKind::Untracked, Stage::Unstaged),
                ],
                &target(&spec),
                occupancy(&["file f.txt"]),
            );
            assert_eq!(
                plan.paths_with(BlockReason::Untracked),
                vec![RepoPath::new("f.txt").expect("valid")],
                "for target {spec:?}"
            );
            assert!(plan.paths_with(BlockReason::StagedRemoval).is_empty());
        }
    }

    #[test]
    fn a_staged_removal_of_a_mount_the_target_vacates_is_free() {
        // `matrix24.log` AA2/AA3 and `matrix23.log` Z1–Z4 rc=0. This is the cell the
        // mount-name guard in the directory loop protects: the child checkout prints a
        // `? mods/` companion (`matrix20.log` W1), and reading that as an occupier would
        // offer 「改名」 on a switch git allows.
        for spec in [vec!["D mods"], vec!["R mods other"]] {
            let plan = CheckoutPlan::analyse(
                &[
                    mount("mods", ChangeKind::Deleted, Stage::Staged),
                    change("mods", ChangeKind::Untracked, Stage::Unstaged),
                ],
                &target(&spec),
                occupancy(&["dir mods"]),
            );
            assert!(!plan.is_blocked(), "for target {spec:?}");
        }
    }

    #[test]
    fn a_staged_gitlink_typechange_is_left_to_gits_own_refusal() {
        // `matrix30.log` GG2 (rc=1 against a typechanging target) and `matrix34.log`
        // JJ1/JJ2/JJ3 (rc=1 against a deleting and a renaming target, rc=0 against a target
        // holding the same gitlink). No kind test decides those four, so the row stays
        // skipped and git's refusal reaches the user through the error lane; see
        // [`stage_empties_entry`]. A false pass on a rare state is the cheaper error.
        for spec in [
            vec!["M mods"],
            vec!["T mods"],
            vec!["D mods"],
            vec!["R mods other"],
        ] {
            let plan = CheckoutPlan::analyse(
                &[mount("mods", ChangeKind::TypeChanged, Stage::Staged)],
                &target(&spec),
                occupancy(&["dir mods"]),
            );
            assert!(!plan.is_blocked(), "for target {spec:?}");
        }
    }

    #[test]
    fn a_worktree_only_deletion_does_not_take_the_staged_removal_reason() {
        // The staged column is the whole trigger: `git rm` deletes the bytes as well, and
        // that shape is the ordinary local-changes dialog (`matrix.log` wt=D) or free. A
        // row whose staged column still holds HEAD's object must not lose 「暂存并切换」,
        // which is its designed exit here.
        let plan = CheckoutPlan::analyse(
            &[change("f.txt", ChangeKind::Deleted, Stage::Unstaged)],
            &target(&["M f.txt"]),
            occupancy(&[]),
        );
        assert!(plan.paths_with(BlockReason::StagedRemoval).is_empty());
        assert!(!plan.is_blocked());
    }

    #[test]
    fn cap_sorts_then_reports_the_full_count() {
        let blocked: Vec<BlockedPath> = (0..=MAX_BLOCKED_PATHS)
            .rev()
            .map(|index| BlockedPath {
                path: RepoPath::new(format!("src/mod{index:04}.rs")).expect("valid"),
                reason: BlockReason::LocalChanges,
            })
            .collect();
        let plan = CheckoutPlan::cap(blocked);
        assert_eq!(plan.blocked.len(), MAX_BLOCKED_PATHS);
        assert_eq!(plan.blocked_count, MAX_BLOCKED_PATHS + 1);
        assert!(plan.truncated);
        assert_eq!(plan.blocked[0].path.as_str(), "src/mod0000.rs");
    }

    #[test]
    fn per_reason_totals_survive_the_cut() {
        // The window is sorted across the *mixed* reasons and then cut, so a reason whose
        // paths sort last can be missing from `blocked` while still being in the way. The
        // shape below is the one that matters: `MAX_BLOCKED_PATHS` modified files under
        // `a/` and one untracked file under `z/`. `blocked` is all `LocalChanges`, yet the
        // plan must still say an untracked row exists — the session's stash guards and the
        // dialog's footer both read these totals, and a guard that read the window would
        // park a tree whose untracked file the pop then marker-merges and drops
        // (`.tmp/checkoutprobe-1213/matrix32.log` FF1/FF2).
        let mut blocked: Vec<BlockedPath> = (0..MAX_BLOCKED_PATHS)
            .map(|index| BlockedPath {
                path: RepoPath::new(format!("a/mod{index:04}.rs")).expect("valid"),
                reason: BlockReason::LocalChanges,
            })
            .collect();
        blocked.push(BlockedPath {
            path: RepoPath::new("z/notes.md").expect("valid"),
            reason: BlockReason::Untracked,
        });
        blocked.push(BlockedPath {
            path: RepoPath::new("m/gone.rs").expect("valid"),
            reason: BlockReason::StagedRemoval,
        });

        let plan = CheckoutPlan::cap(blocked);

        assert!(plan.truncated);
        assert!(
            plan.blocked
                .iter()
                .all(|row| row.reason == BlockReason::LocalChanges),
            "the cut window really does hold no untracked row — this is the trap"
        );
        assert_eq!(plan.by_reason.local_changes, MAX_BLOCKED_PATHS);
        assert_eq!(plan.by_reason.untracked, 1);
        assert_eq!(plan.by_reason.staged_removal, 1);
        assert!(plan.by_reason.has(BlockReason::Untracked));
        assert!(plan.by_reason.has(BlockReason::StagedRemoval));
        // The totals are a partition of the same list the total count reports, so a reason
        // can never be counted twice or dropped.
        assert_eq!(
            plan.by_reason.local_changes + plan.by_reason.untracked + plan.by_reason.staged_removal,
            plan.blocked_count
        );
    }

    #[test]
    fn every_reason_is_counted_and_none_is_hardcoded() {
        // `BlockReason::ALL` is the reason this test exists: a fourth variant joins the
        // enum, the exhaustive `match` in `BlockCounts::tally` fails to compile, and this
        // assertion proves each one lands in its own field rather than in a sibling's.
        assert_eq!(BlockReason::ALL.len(), 3);
        for reason in BlockReason::ALL {
            let plan = CheckoutPlan::cap(vec![
                BlockedPath {
                    path: RepoPath::new("one.txt").expect("valid"),
                    reason,
                },
                BlockedPath {
                    path: RepoPath::new("two.txt").expect("valid"),
                    reason,
                },
            ]);
            assert_eq!(
                plan.by_reason.of(reason),
                2,
                "{reason:?} tallies into itself"
            );
            for other in BlockReason::ALL {
                if other != reason {
                    assert_eq!(plan.by_reason.of(other), 0, "{other:?} stays empty");
                }
            }
        }
    }

    #[test]
    fn smart_stash_message_names_the_target_and_the_origin() {
        // Exact shape, because the session restores by matching this whole string:
        // the format is a contract, not a pretty label.
        assert_eq!(
            smart_stash_message("feature/login", "main"),
            "ai-git: smart checkout to feature/login (from main)"
        );
    }

    #[test]
    fn only_the_message_this_module_builds_selects_our_stash_entry() {
        // The session restores by matching this exact message. Real git default
        // messages and hand-written ones must never collide with it, or a pop would
        // consume work the application never parked.
        let ours = smart_stash_message("feature/login", "main");
        for message in [
            "WIP on main: 1a2b3c4 subject line",
            "On main: hand written message",
            "ai-git: hand written message",
            // Same shape, different branches: still not the entry this call parked.
            "ai-git: smart checkout to feature (from main)",
        ] {
            assert_ne!(ours, message, "{message}");
        }
    }
}
