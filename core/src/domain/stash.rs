//! Stash model (DESIGN.md 2.14.1). The adapters parse `git stash list`; this
//! module owns the default message, selector semantics and the pure request
//! builder for the 2.14.1 进阶 push (selected files / keep index).

use super::argv::PATHSPEC_LITERAL;
use crate::domain::change::{Change, ChangeKind};
use crate::domain::checkout::{MAX_BLOCKED_PATHS, MAX_LEGIBLE_ROWS};
use crate::domain::ids::{Oid, RepoPath};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StashEntry {
    /// `stash@{0}` style selector, stable inside one list response only.
    pub selector: String,
    pub index: usize,
    /// The entry commit itself. This is the only *durable* identity of an entry:
    /// selectors are reflog positions, so every push, pop or drop renumbers the
    /// entries below it (DESIGN.md 2.13.1 恢复 Diff 标签 means a tab restored
    /// after a restart must not silently point at a different entry, and a tab
    /// is by definition opened later than the list it came from). Readers
    /// therefore take the oid; the write lane keeps selectors because the user
    /// acts on a list that was just refreshed and git's own write syntax is
    /// selector-based.
    pub oid: Oid,
    /// When the entry was created, seconds since the unix epoch (DESIGN.md 2.14.1
    /// 列表 requires 时间). This is the stash commit's **committer** time, which is
    /// the clock of the operation itself rather than of the work: `git stash`
    /// writes the entry commit and its reflog line from the same committer clock,
    /// measured equal (`refs/stash` reflog `1577934245` == `git stash list
    /// --format=%ct`) — while the author side of that commit follows
    /// `GIT_AUTHOR_DATE` and was measured to diverge by fourteen years under a
    /// pinned author date. A stash is created *now*, so the committer clock is the
    /// honest one, and it is the value the gix lane already has for free (the
    /// reflog line's own timestamp), which keeps the two lanes byte-identical.
    pub time: i64,
    pub message: String,
    /// Branch parsed from the default `WIP on <branch>: ...` message.
    pub branch: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum StashError {
    #[error("stash.invalid_selector")]
    InvalidSelector,
    #[error("stash.not_found")]
    NotFound,
    /// `--keep-index` combined with `--include-untracked` and an explicit path
    /// scope (see `validate_push_request`).
    #[error("stash.keep_index_conflict")]
    KeepIndexConflict,
    /// The requested path scope matched no local change, so no entry exists (or
    /// git refused the pathspec outright). Measured (git 2.56.0.windows.2) the
    /// two ways to get here behave differently — a pathspec naming an unknown
    /// file is refused with exit 128 and "did not match any file(s) known to
    /// git", while a scope that covers only already-committed paths exits 0 and
    /// writes nothing — which is why the engine checks for an entry rather than
    /// trusting the exit code (see `GitWrite::stash_push_scoped`). Either way the
    /// caller must say so instead of reporting a stash that was never written.
    #[error("stash.empty_scope")]
    EmptyScope,
    /// A write was refused while merge/rebase/cherry-pick/revert is paused
    /// (2.10.3); the detail carries the `gitop.*` label of the state.
    #[error("stash.in_progress")]
    InProgress(&'static str),
}

impl StashError {
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::InvalidSelector => "stash.invalid_selector",
            Self::NotFound => "stash.not_found",
            Self::KeepIndexConflict => "stash.keep_index_conflict",
            Self::EmptyScope => "stash.empty_scope",
            Self::InProgress(_) => "stash.in_progress",
        }
    }
}

/// One `stash push` request (2.14.1 进阶: stash 选中文件 / Keep index). Pure
/// data; `push_argv` turns it into the system-git argument array, so the full
/// git surface is reachable without the callers learning git syntax.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StashPushRequest {
    /// `-m <message>`; `None` means the caller already resolved the default
    /// (`default_stash_message`) or the message comes from this struct's
    /// consumer. `push_argv` never emits `-m` for `None` (git's own fallback
    /// wording would then apply, which is what the plain `stash_push` lane
    /// avoids by resolving the default in the session — see 2.14.1).
    pub message: Option<String>,
    /// `--include-untracked`: untracked files inside the scope join the stash
    /// and are removed from the worktree (measured with `:(literal)` scopes:
    /// an untracked-only directory is stashed and deleted as a unit).
    pub include_untracked: bool,
    /// `--keep-index`: the staged half is captured into the stash *and* left in
    /// the worktree, so a staged state can be tested before being shelved.
    /// Interaction: without `paths` it stashes everything including the index;
    /// with `paths` the scope applies to both halves.
    pub keep_index: bool,
    /// Explicit file scope; each entry becomes one `:(literal)`-prefixed
    /// pathspec after `--` (D38: repository-controlled names must never be
    /// interpreted as glob magic). Empty = whole repository, like plain
    /// `git stash push`.
    pub paths: Vec<RepoPath>,
}

impl StashPushRequest {
    /// Rejects combinations the engine must not attempt (call before any
    /// precondition check — a broken invocation is a request bug regardless of
    /// repository state).
    ///
    /// Design basis (measured, git 2.56.0.windows.2): `stash push --keep-index
    /// --include-untracked -- ':(literal)file'` exits 128 with
    /// "pathspec ... did not match any file(s) known to git" **after** the
    /// stash entry has been created and the files removed from the worktree —
    /// an inconsistent state the user can only discover by accident. Every
    /// pairwise combination (keep-index+paths, untracked+paths,
    /// keep-index+untracked without paths) works, so only the triple is
    /// refused. The rejection is upfront (before spawning anything) because a
    /// partial state is worse than a declined request (2.10.3).
    pub fn validate(&self) -> Result<(), StashError> {
        if self.keep_index && self.include_untracked && !self.paths.is_empty() {
            return Err(StashError::KeepIndexConflict);
        }
        Ok(())
    }

    /// The requested path scope, empty means the whole repository.
    ///
    /// `EmptyScope`'s detail is built from this so the user is told *which*
    /// selection produced nothing instead of being told the operation failed.
    pub fn scope_description(&self) -> String {
        if self.paths.is_empty() {
            return "entire repository".to_string();
        }
        let mut names: Vec<&str> = self.paths.iter().map(|path| path.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        names.join(", ")
    }

    /// Whether one status change belongs to this request's scope: inside a path
    /// prefix (a directory name covers its subtree, which is how a directory
    /// row in the change list maps to its files) and visible to the stash mode
    /// (untracked changes need `include_untracked`). `keep_index` widens the
    /// view only in that staged entries count too — `merged_changes` already
    /// reports both halves, so this mirrors what git would capture.
    pub fn covers(&self, change: &Change) -> bool {
        if change.kind == ChangeKind::Untracked && !self.include_untracked {
            return false;
        }
        self.paths.is_empty()
            || self
                .paths
                .iter()
                .any(|path| change.path.starts_with_path(path))
    }
}

/// Argument array for `stash push` (system-git fallback lane, 4.12.1): built
/// through the argv helpers, never a shell string.
///
/// `-q` because git's progress chatter ("Saved working directory...") is not
/// user-facing here — the snapshot after the push is the feedback (2.10.4).
/// No hook-disable override (`argv::DISABLE_HOOKS_OPTION`): measured, `git
/// stash push` fires no hooks at all, not even with a hook directory
/// configured, so the option would only add unexplained config noise.
/// Pathspecs go after `--` each with the `:(literal)` prefix (D38); the flag
/// order below matches git's documented option order and keeps the argv
/// byte-stable for tests.
pub fn push_argv(request: &StashPushRequest) -> Vec<String> {
    let mut argv = vec!["stash".to_string(), "push".to_string(), "-q".to_string()];
    if let Some(message) = &request.message {
        argv.push("-m".to_string());
        argv.push(message.clone());
    }
    if request.include_untracked {
        argv.push("--include-untracked".to_string());
    }
    if request.keep_index {
        argv.push("--keep-index".to_string());
    }
    if !request.paths.is_empty() {
        argv.push("--".to_string());
        for path in &request.paths {
            argv.push(format!("{PATHSPEC_LITERAL}{}", path.as_str()));
        }
    }
    argv
}

/// Default stash message; matches git's own `WIP on <branch>: ...` form used by
/// IDEA so stashes created here look native (2.14.1).
pub fn default_stash_message(branch: &str) -> String {
    format!("WIP on {branch}")
}

pub fn parse_selector(value: &str) -> Result<usize, StashError> {
    let inner = value
        .trim()
        .strip_prefix("stash@{")
        .and_then(|rest| rest.strip_suffix('}'))
        .ok_or(StashError::InvalidSelector)?;
    inner.parse().map_err(|_| StashError::InvalidSelector)
}

pub fn selector(index: usize) -> String {
    format!("stash@{{{index}}}")
}

/// The reflog spelling every engine consumer must use for one entry:
/// `refs/stash@{N}`.
///
/// Two reasons, both measured (git 2.56.0.windows.2):
/// - a bare `stash@{N}` is resolved through the normal revision rules, so when
///   `refs/stash` does not exist it can still resolve against the *HEAD* reflog
///   and name an unrelated commit — a "not found" case would silently operate on
///   the wrong object. Qualifying the ref removes the fallback.
/// - the write lane hands the string to a child process, so it must be a
///   canonical token rather than whatever the caller typed; re-rendering from the
///   parsed index also drops surrounding whitespace (`parse_selector` accepts
///   `" stash@{2} "`) and clamps the spelling git itself prints in
///   `stash list`, so one entry always has one name in logs, probes and argv.
pub fn qualified_selector(value: &str) -> Result<String, StashError> {
    let index = parse_selector(value)?;
    Ok(format!("refs/{}", selector(index)))
}

/// Base commit of a stash entry = its first parent (2.14.1 操作: Create branch
/// from stash). A stash commit is a merge-shaped commit created by
/// `git stash`: parent 1 is the HEAD commit the work was saved from, parent 2
/// the recorded index state, an optional parent 3 the untracked files
/// (measured via `git rev-list --parents -n1 stash@{0}` → three oids).
///
/// Branching from parent 1 is the only option that reproduces the author's
/// original working state: branching from the stash commit itself would put a
/// merge-shaped commit with the changes *committed* on the new branch (the
/// log would show a phantom merge), and cherry-picking the stash diff onto
/// some other base can conflict where the original work never did. A stash
/// recorded on an unborn HEAD has no parent and is reported as `NotFound`.
pub fn base_parent(parents: &[Oid]) -> Option<Oid> {
    parents.first().copied()
}

/// Untracked commit of a stash entry = its third parent, `None` when the entry
/// was taken without `-u` (2.14.1 双击看 diff).
///
/// The viewer needs this because the untracked half of an entry is not part of
/// the stash commit's own tree: `git stash` writes it into a separate commit and
/// attaches it as parent 3 (measured in `base_parent`). So a path flagged
/// `untracked` by [`crate::app::session::RepoSession::stash_show`] has its
/// content at parent 3 and *no* baseline at all — it did not exist when the work
/// was saved. Diffing it against parent 1 instead would show every line as an
/// addition all the same, but the labels would be wrong: the left side would
/// claim to be the base revision of a file that revision never contained.
///
/// Two parents rather than one `parent(index)` accessor because the two facts the
/// shell acts on — "where the tracked work is" and "whether untracked work
/// exists at all" — are exactly these two, and an index-taking helper would let
/// a caller name parent 2 (the recorded index state), which is not a thing any
/// surface here displays.
pub fn untracked_parent(parents: &[Oid]) -> Option<Oid> {
    parents.get(2).copied()
}

/// The entry in `entries` identified by `oid`, if it is still a live entry.
///
/// Membership rather than a bare `rev-parse`: readers are given an oid the shell
/// stored (possibly across a restart, see [`StashEntry::oid`]), and without this
/// check *any* commit oid in the repository would answer `stash show` — a normal
/// commit would then be labelled as a stash entry, and the diff would agree with
/// the label. Requiring the entry to be in the current list makes the answer
/// honest in both directions: an entry that was popped, dropped or rewritten away
/// is reported as `NotFound` even while git has not garbage-collected its object,
/// and a foreign oid never renders.
pub fn entry_for_oid(entries: &[StashEntry], oid: Oid) -> Option<&StashEntry> {
    entries.iter().find(|entry| entry.oid == oid)
}

/// The paths of an entry's untracked half that cannot be written, plus the
/// honesty pair for a capped list (the `IgnoredListing`/`CheckoutPlan` pattern,
/// D34).
///
/// `total` counts every blocked path and `paths` carries at most
/// [`MAX_BLOCKED_PATHS`] of them, so a short list is never mistaken for a
/// complete one. A repository whose whole build directory was stashed can block
/// on thousands of paths; the count is what the message quotes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UntrackedBlock {
    pub paths: Vec<RepoPath>,
    pub total: usize,
    pub truncated: bool,
}

impl UntrackedBlock {
    /// True when at least one path is occupied, which is the whole question the
    /// session asks before deciding whether to spawn.
    pub fn is_blocked(&self) -> bool {
        self.total > 0
    }

    /// Sorts, then cuts to [`MAX_BLOCKED_PATHS`].
    ///
    /// Sorting before the cut (rather than keeping the first N) is what makes the
    /// visible prefix a function of the paths rather than of the order git
    /// happened to walk the entry's tree — the same reason
    /// [`crate::domain::ignored::IgnoredListing::cap`] sorts, and the reason a
    /// blocked list would otherwise change between two refreshes of one
    /// unchanged repository.
    pub fn cap(paths: Vec<RepoPath>) -> Self {
        let total = paths.len();
        let truncated = total > MAX_BLOCKED_PATHS;
        let mut paths = paths;
        paths.sort();
        paths.truncate(MAX_BLOCKED_PATHS);
        Self {
            paths,
            total,
            truncated,
        }
    }
}

/// What the worktree holds where an entry wants to write one path.
///
/// Three answers rather than a bool because a strict ancestor and the leaf have
/// different rules (see [`blocked_untracked_paths`]): `None` is nothing at all,
/// `Some(true)` a real directory, `Some(false)` anything else — file, symlink
/// (to anything, including a directory), FIFO, or a dangling link.
pub type Occupation = Option<bool>;

/// The entry paths that git would refuse to restore, classified without touching
/// the filesystem twice and without parsing a sentence of git's output.
///
/// The rule is the measured one. Every probe below is an **unfollowed**
/// `symlink_metadata`, and the two families are git's own two refusals:
///
/// - **the leaf exists as anything** → git prints
///   `path already exists, no checkout`. Measured for a file, an empty
///   directory, a non-empty directory, an untracked occupier, a tracked path
///   (clean and modified), an ignored path, an occupier whose bytes are
///   byte-identical to the stashed blob, and a symlink to a file, to a
///   directory, and to nothing (`.tmp/stashprobe-1212/out5.log` F/H,
///   `out6.log` K/L/M/O, `out7.log` P4, `out8.log` R1-R4, `out10.log` T3/T4).
///   "Identical content" does *not* make it free, which is why this cannot be
///   `try_exists`-plus-a-diff.
/// - **a strict ancestor exists and is not a real directory** → git prints
///   `fatal: cannot create directory at 'ancestor': File exists`. Measured for a
///   file (`.tmp/stashprobe-1212/out7.log` P1), a symlink to a file, a symlink
///   to a directory, and a dangling symlink (`out10.log` T1/T2/T5). T1 is the
///   case that forces the unfollowed read: git refuses a *symlinked* directory,
///   so following ancestors would call it free and spawn a command git refuses
///   after already applying the tracked half.
///
/// Empty parent directories are free (`.tmp/stashprobe-1212/out8.log` R5):
/// `stash -u` prunes the tree it emptied, so a nested entry normally returns into
/// directories that no longer exist and git recreates them.
///
/// A blocked *ancestor* is reported as the **entry path** it prevents, not as
/// the ancestor: `dir/sub/f.txt` is the file the user sees in the stash viewer
/// and the one they have to make room for, while `dir` may be a shared prefix
/// that blocks a hundred entries at once. `probe` is called once per component
/// of every entry path, so the caller answers from one `symlink_metadata` each.
pub fn blocked_untracked_paths<'a, F>(paths: &[&'a RepoPath], probe: F) -> Vec<&'a RepoPath>
where
    F: Fn(&RepoPath) -> Occupation,
{
    paths
        .iter()
        .copied()
        .filter(|path| is_blocked_path(path, &probe))
        .collect()
}

fn is_blocked_path<F>(path: &RepoPath, probe: &F) -> bool
where
    F: Fn(&RepoPath) -> Occupation,
{
    let mut ancestor = String::new();
    let parts: Vec<&str> = path.components().collect();
    // Everything but the last component is a directory git must be able to walk
    // into; the last is where the blob has to land.
    for part in parts.iter().rev().skip(1).rev() {
        if !ancestor.is_empty() {
            ancestor.push('/');
        }
        ancestor.push_str(part);
        if probe(&RepoPath::from_git_output(ancestor.as_str())) == Some(false) {
            return true;
        }
    }
    probe(path).is_some()
}

/// [`blocked_untracked_paths`] against a real worktree: one unfollowed
/// `symlink_metadata` per component, no spawn and no git output to parse.
///
/// A metadata error other than "not found" (a permissions problem mid-path, say)
/// answers *free*. That is deliberate: the pre-check exists to avoid a refusal
/// git is certain to produce, and when the engine cannot tell it must let git
/// answer with its own sentence rather than refuse work the user is entitled to
/// do. A false block is the worse error — it blocks an operation outright, on a
/// guess, with nothing in the worktree to look at.
pub fn probe_worktree(root: &std::path::Path, path: &RepoPath) -> Occupation {
    let absolute = root.join(path.as_str());
    match std::fs::symlink_metadata(&absolute) {
        Ok(meta) => Some(meta.is_dir()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => None,
    }
}

/// The single on-disk thing that has to move for a blocked entry to become
/// restorable — the blocker, **not** the entry path.
///
/// This distinction is the whole reason the 「改名」 exit cannot be "rename the file
/// the refusal names". When the occupier sits on a strict ancestor, the entry path
/// does not exist on disk at all: measured with `.tmp/stashprobe-1212/out12c.log`,
/// a file at `sub` blocks the entry `sub/deep.txt`, and `mv sub/deep.txt
/// sub/deep.txt.ai-git-conflict` fails with `Not a directory` — there is nothing
/// there to move, and the following `stash pop` still exits 128. Renaming the
/// blocker itself is what frees it: the same probe shows `mv sub
/// sub.ai-git-conflict` then makes the pop exit 0 with `sub/deep.txt` restored and
/// the blocker's bytes intact in the moved-aside name.
///
/// The two families therefore answer differently:
///
/// - occupied **leaf** → the leaf itself (the entry path). Renaming it away is
///   measured to unblock (`.tmp/stashprobe-1212/out12.log` A: pop exits 0, the
///   entry's content is restored, the moved-aside occupier survives).
/// - occupied **ancestor** → that ancestor, which is one path *above* the entry and
///   is the reason every sibling under it is blocked too.
///
/// Returns the shallowest occupier, so one move is asked to free as many entries as
/// it actually can. `None` means the path is not blocked, which the caller must
/// handle rather than assume: offering a move for a free path would rename a file
/// the user never asked about.
pub fn occupier_of<F>(path: &RepoPath, probe: &F) -> Option<RepoPath>
where
    F: Fn(&RepoPath) -> Occupation,
{
    let mut ancestor = String::new();
    let parts: Vec<&str> = path.components().collect();
    // Leaf identified by POSITION, not by comparing the component text to
    // `file_name()`: for `a/a` the first component equals the file name, and a name
    // test would stop at the ancestor and call the directory the thing to move.
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            ancestor.push('/');
        }
        ancestor.push_str(part);
        let candidate = RepoPath::from_git_output(ancestor.as_str());
        let is_leaf = index + 1 == parts.len();
        if is_leaf {
            return probe(&candidate).map(|_| candidate);
        }
        // Ancestors block only as a non-directory; the final component blocks as
        // anything at all — the same split [`blocked_untracked_paths`] applies, and
        // for the same measured reasons.
        if probe(&candidate) == Some(false) {
            return Some(candidate);
        }
    }
    None
}

/// The distinct files that have to move for `paths` to become restorable.
///
/// One entry path has exactly one occupier ([`occupier_of`]), but many entry paths
/// can share one occupier — a file at `sub` blocks `sub/a.txt` and `sub/b.txt`
/// together. Deduplicating here is what stops the confirmation dialog from
/// promising the same rename twice, and `total` then counts *renames*, which is the
/// number the message quotes.
///
/// The capped-honesty pair is [`UntrackedBlock`], reused rather than re-spelled:
/// this list answers the same question about the same dialog, so it inherits the
/// same ceiling and the same "short list is not a complete list" rule (D34). A
/// truncated set is not a failure either — the caller moves what it named and the
/// next attempt reports the rest, which is how [`UntrackedBlock`] already behaves on
/// the refusal side.
pub fn occupiers_of<F>(paths: &[&RepoPath], probe: F) -> UntrackedBlock
where
    F: Fn(&RepoPath) -> Occupation,
{
    let mut distinct: std::collections::BTreeSet<RepoPath> = std::collections::BTreeSet::new();
    for path in paths {
        if let Some(occupier) = occupier_of(path, &probe) {
            distinct.insert(occupier);
        }
    }
    UntrackedBlock::cap(distinct.into_iter().collect())
}

/// Suffix spelling for a worktree file moved aside by the 「改名」 exit.
///
/// ASCII on purpose: the name has to survive a Windows Explorer rename box, a
/// terminal `ls`, and a support ticket in either language, and it is the string a
/// user is told to look for if they want their file back. Kept short because it is
/// appended after the original name and Windows counts bytes against its 260-character
/// default path budget.
pub const RENAME_SUFFIX: &str = ".ai-git-conflict";

/// The first name the 「改名」 exit can move `path` to without landing on
/// something, or `None` when no candidate is free.
///
/// The first candidate is the bare [`RENAME_SUFFIX`]; a second occupier of that
/// exact name would otherwise turn "make room" into a second failure, so the list
/// keeps the suffix stable and numbers what comes before it —
/// `name.ai-git-conflict`, `name.ai-git-conflict.2`, `name.ai-git-conflict.3`, …
/// Sibling-spelled rather than timestamped on purpose: the moved-aside file sits in
/// the user's own folder, and a family that sorts together under the name of the
/// file it came from is findable, whereas `name.20261212-113000` is neither
/// guessable nor groupable. It also needs no clock, so the whole choice is testable
/// rather than dependent on when the test ran.
///
/// `occupied` answers "is there anything at this name", the same unfollowed question
/// [`probe_worktree`] asks — a dangling symlink at the candidate name blocks a rename
/// exactly as a file does.
///
/// The cap is [`MAX_LEGIBLE_ROWS`] because these candidates are *files in the user's
/// folder*: if a repository were poisoned with that exact pattern, the engine would
/// be adding rows to a list a person scans by eye, and past a screen of same-named
/// siblings the honest answer is to stop and say so rather than keep guessing. The
/// bound is about legibility, not performance.
pub fn free_rename_slot<F>(path: &RepoPath, occupied: F) -> Option<RepoPath>
where
    F: Fn(&RepoPath) -> bool,
{
    let base = path.as_str();
    for index in 1..=(MAX_LEGIBLE_ROWS as u32) {
        let name = if index == 1 {
            format!("{base}{RENAME_SUFFIX}")
        } else {
            format!("{base}{RENAME_SUFFIX}.{index}")
        };
        let candidate = RepoPath::from_git_output(name);
        if !occupied(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// One blocker and the name the 「改名」 exit would move it to.
///
/// Pairs a blocker with its slot because the two are decided by different
/// questions — *what* is in the way comes from the occupancy predicate, *where it
/// can go* from [`free_rename_slot`] — and the confirmation dialog has to state both
/// before anything moves. A moved-aside file is visible untracked work afterwards
/// (measured: `.tmp/stashprobe-1212/out12.log` shows both the original and the
/// moved-aside name as `??` rows), so an unnamed move would leave the user finding
/// out the new name from the change list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameMove {
    pub from: RepoPath,
    /// `None` when every candidate name is taken: the honest answer is that this
    /// one cannot be renamed, carried as data so the dialog can say so instead of
    /// offering a rename that would quietly skip a file.
    pub to: Option<RepoPath>,
}

/// The plan the 「改名」 exit executes: one entry per blocker, in the order the
/// blockers were listed.
///
/// Deliberately *not* filtered down to the movable ones. Dropping the unnamed rows
/// would make "N files will be renamed" false in the one case where the number
/// matters, and would hide the file that keeps the entry un-restorable even after a
/// successful batch. The caller counts the `Some` entries for its own sentence and
/// names the `None` ones as what it could not do.
pub fn rename_moves<F>(blockers: &[RepoPath], occupied: F) -> Vec<RenameMove>
where
    F: Fn(&RepoPath) -> bool,
{
    blockers
        .iter()
        .map(|from| RenameMove {
            from: from.clone(),
            to: free_rename_slot(from, &occupied),
        })
        .collect()
}

/// The blockers this plan moves, in plan order.
///
/// The 「改名」 confirmation quotes this list rather than the blocker total (D123 ⑪):
/// the engine's write lane renames the `Some` rows and nothing else, so a prompt that
/// counted all the blockers would promise a rename it is not about to perform, and the
/// file that keeps its name would then reappear in the next refusal with no explanation
/// of why the verb did not fix it. Names and not a count because the two lists have to
/// be the *same partition* of the plan — see [`stuck_paths`], whose doc explains why one
/// side of that split spelled twice is how a confirmation and a write drift apart.
pub fn movable_paths(moves: &[RenameMove]) -> Vec<RepoPath> {
    moves
        .iter()
        .filter_map(|mv| mv.to.clone().map(|_| mv.from.clone()))
        .collect()
}

/// The blockers no candidate name fits, in plan order.
///
/// [`movable_paths`]'s mirror, and the pair is the whole point: *which* files cannot be
/// moved is the user's information — they have to free one of those names in their own
/// folder — so the lane that writes the plan and the lane that describes it must read
/// both answers out of the same struct. Together the two lists partition the plan, which
/// is what lets the confirmation name every file it touches *and* every file it does
/// not, without either side re-deriving `to.is_some()`.
pub fn stuck_paths(moves: &[RenameMove]) -> Vec<RepoPath> {
    moves
        .iter()
        .filter(|mv| mv.to.is_none())
        .map(|mv| mv.from.clone())
        .collect()
}

/// The obstacle a refused `stash pop` / `stash apply` named for its untracked half —
/// or the honest confession that its stderr cannot be read as one.
///
/// A restore refusal is a *safe* failure, and that is what makes classifying it the
/// engine's whole job on this path: measured rc 128 with the stash entry kept and the
/// user's own bytes untouched (`.tmp/r81v-stashpop.log` C1/C2 for a file collision,
/// D1/D2 for a file-standing-in-a-directory-place collision), and arm E measured a
/// second identical `stash pop` on the collided fixture repeating the failure
/// byte-for-byte (`rc 128 -> 128, state unchanged`), so re-showing the remedy after a
/// retry is honest. What differs per shape is the remedy the UI states:
///
/// - [`File`](StashRestoreCollision::File): the worktree holds something where the
///   entry's untracked file wants to land — those named files are what the 「改名」
///   exit moves aside ([`RENAME_SUFFIX`]).
/// - [`Directory`](StashRestoreCollision::Directory): a *file* sits where git must
///   create a directory, so the named path is an ancestor and no entry file exists at
///   it — the same blocker-vs-entry split [`occupier_of`] documents, arriving here
///   from git's own mouth instead of from the pre-check probe.
/// - [`Unnamed`](StashRestoreCollision::Unnamed): git refused, but its stderr fits
///   neither measured shape. The house rule applies: a confident wrong path is worse
///   than silence, so nothing is named and the UI says only that the restore was
///   refused.
///
/// Only [`classify_restore_refusal`] builds one, and it guarantees `File` and
/// `Directory` carry at least one path each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StashRestoreCollision {
    /// Every distinct colliding path, in the order stderr named them (git prints one
    /// such line per colliding file and repeats the same line when it collides on the
    /// same path twice — see [`classify_restore_refusal`] for the collection rule).
    File { paths: Vec<RepoPath> },
    /// Every distinct ancestor git could not create, stderr order.
    Directory { paths: Vec<RepoPath> },
    /// A restore refusal this classifier cannot name an obstacle for.
    Unnamed,
}

/// The companion line every measured restore refusal carries, and the only string
/// that distinguishes one: `error: could not restore untracked files from stash`
/// follows the obstacle line in every collision arm (`.tmp/r81v-stashpop.log`
/// C1/C2/D1/D2, the arm-E retries and the arm-F re-drives). The log's KEY STRINGS
/// section is the evidence for reading it as a gate rather than a hint — it lists
/// exactly those collision arms and no other for this phrase, while
/// `would be overwritten by merge`, `would be overwritten by checkout` and
/// `CONFLICT` are measured **NONE** across all of them. A tracked-content conflict
/// (arm B) exits 1 with an *empty* stderr and puts `CONFLICT (content)` on stdout,
/// so its bytes can never reach a collision arm through this gate.
const RESTORE_COMPANION: &str = "could not restore untracked files from stash";

/// Tail anchor of the file-shape line `new.txt already exists, no checkout`
/// (`.tmp/r81v-stashpop.log` C1/C2, arm E-C, F-C0). The path is **unquoted** and
/// runs to the start of this suffix — the leading space belongs to the anchor, so a
/// path ending in a space survives it and no path text is ever invented from prose:
/// the KEY STRINGS section lists `already exists, no checkout` only inside the
/// collision arms.
const FILE_SHAPE_SUFFIX: &str = " already exists, no checkout";

/// Head and tail anchors of the dir-shape line
/// `fatal: cannot create directory at 'x': File exists`
/// (`.tmp/r81v-stashpop.log` D1/D2, arm E-D, F-D0). The obstacle path is
/// single-quoted *between* the anchors and may itself contain spaces; git printed
/// the name unescaped there in every measured arm.
const DIR_SHAPE_PREFIX: &str = "fatal: cannot create directory at '";
const DIR_SHAPE_SUFFIX: &str = "': File exists";

/// Reads the stderr of a failed `stash pop` / `stash apply` and decides whether git
/// refused to restore the untracked half, naming the obstacle when its line has one
/// of the two measured shapes.
///
/// `None` is the module's "no answer" for *this classifier*: the stderr is not a
/// restore refusal at all (companion line absent), so the caller falls back to
/// whatever generic failure reporting it has — arm B's conflict, arm E's
/// `could not write index` and a clean run's empty stderr all land there.
///
/// Parsing rules, each one a measured fact rather than a style:
///
/// - lines are split on `\n` and a trailing `\r` trimmed, nothing else — the probe
///   ran on Windows and every other byte must match git's own for the anchors;
/// - the file shape is anchored on its **suffix** ([`FILE_SHAPE_SUFFIX`]) and the
///   dir shape on its prefix *and* suffix, never on `contains()` of a path: the
///   extracted span is the path exactly as git wrote it, so a name with spaces,
///   quotes or a near-miss sentence can never contribute a bogus path;
/// - every matching line is collected (git prints repeats), an identical repeat
///   names one obstacle and is recorded once — the same dedup reason as
///   [`occupiers_of`]: the user acts on files, not on stderr lines;
/// - an anchored span that will not become a [`RepoPath`] (empty, or `..`) names
///   nothing, and a refusal whose spans all drop lands in `Unnamed`.
///
/// The file arm takes precedence if both shapes ever appear in one capture: every
/// measured arm holds exactly one shape, so the precedence is a documented policy
/// for unmeasured input, chosen because the per-file remedy is the actionable one.
pub fn classify_restore_refusal(stderr: &str) -> Option<StashRestoreCollision> {
    let mut refused = false;
    let mut files: Vec<RepoPath> = Vec::new();
    let mut dirs: Vec<RepoPath> = Vec::new();
    for raw in stderr.lines() {
        // The only normalisation, for CRLF captures; LF bytes classify identically.
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.contains(RESTORE_COMPANION) {
            refused = true;
        }
        if let Some(path) = line.strip_suffix(FILE_SHAPE_SUFFIX) {
            push_named_path(&mut files, path);
        } else if line
            .strip_prefix(DIR_SHAPE_PREFIX)
            .and_then(|rest| rest.strip_suffix(DIR_SHAPE_SUFFIX))
            .is_some()
        {
            let path = &line[DIR_SHAPE_PREFIX.len()..line.len() - DIR_SHAPE_SUFFIX.len()];
            push_named_path(&mut dirs, path);
        }
    }
    if !refused {
        return None;
    }
    if !files.is_empty() {
        return Some(StashRestoreCollision::File { paths: files });
    }
    if !dirs.is_empty() {
        return Some(StashRestoreCollision::Directory { paths: dirs });
    }
    Some(StashRestoreCollision::Unnamed)
}

/// The engine message key for a restore that applied its tracked half and refused its
/// untracked half — one sentence per obstacle shape.
///
/// Lives here rather than inline at the spawn so `check-i18n`'s copy-scan sees the
/// literals (it recognises a function named `*_key` returning `&'static str`, and it
/// also scans each match arm's copy literal), and so the three sentences cannot drift
/// away from the three [`StashRestoreCollision`] arms they describe.
///
/// Three keys, not one with the shape interpolated, because the actionable half of the
/// sentence names *what to move*, and that differs by shape: the file shape names the
/// entry's own files (they exist on disk and can be renamed), the dir shape names an
/// ancestor that is a file standing where git must build a directory — the same
/// blocker-vs-entry split [`occupier_of`] documents, arriving from git's own mouth. A
/// single sentence correct for both would have to say "the files in the way" without
/// being able to mean the entry's files, which is the vagueness the split exists to
/// avoid. The unnamed arm gets the third sentence because it is the house rule: a
/// confident wrong path is worse than none, so that one promises no path at all.
pub fn restore_partial_message_key(collision: &StashRestoreCollision) -> &'static str {
    match collision {
        StashRestoreCollision::File { .. } => "stash.restore_partial_file",
        StashRestoreCollision::Directory { .. } => "stash.restore_partial_dir",
        StashRestoreCollision::Unnamed => "stash.restore_partial_unnamed",
    }
}

/// Records one anchored span as a path, or names nothing at all for it.
///
/// `RepoPath::new`'s refusals (an empty span, a `..` component) mean the line looked
/// like a shape but carried no usable path; dropping the span is what keeps the arms
/// honest — a refusal whose every span drops lands in `Unnamed` rather than naming an
/// obstacle that does not exist.
fn push_named_path(paths: &mut Vec<RepoPath>, text: &str) {
    if let Ok(path) = RepoPath::new(text) {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
}

/// Parses one `%gd<US>%H<US>%ct<US>%gs` row (`US` = 0x1f, chosen because it cannot
/// appear in branch names, object ids, decimal timestamps or commit subjects
/// rendered by git). The message is last on purpose: it is the only field that can
/// contain spaces and arbitrary text, so a positional split stays unambiguous.
pub fn parse_list_row(row: &str) -> Option<StashEntry> {
    let (selector, rest) = row.split_once('\u{1f}')?;
    let (hex, rest) = rest.split_once('\u{1f}')?;
    let (seconds, message) = rest.split_once('\u{1f}')?;
    let index = parse_selector(selector).ok()?;
    let oid = Oid::from_hex(hex.trim()).ok()?;
    let time: i64 = seconds.trim().parse().ok()?;
    let branch = message
        .strip_prefix("WIP on ")
        .and_then(|rest| rest.split_once(':'))
        .map(|(branch, _)| branch.trim().to_string())
        .filter(|branch| !branch.is_empty());
    Some(StashEntry {
        selector: selector.trim().to_string(),
        index,
        oid,
        time,
        message: message.trim().to_string(),
        branch,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    // `Stage` is only needed to build fixture changes; the library itself reads
    // `Change::kind`, never its stage (see `covers`).
    use crate::domain::change::Stage;

    /// Fixture shorthand: the partition helpers return paths, and every assertion
    /// about them reads as names.
    fn names(paths: &[RepoPath]) -> Vec<String> {
        paths.iter().map(|p| p.as_str().to_string()).collect()
    }

    #[test]
    fn default_message_matches_git_convention() {
        assert_eq!(default_stash_message("main"), "WIP on main");
    }

    #[test]
    fn selector_roundtrip() {
        assert_eq!(selector(3), "stash@{3}");
        assert_eq!(parse_selector("stash@{3}"), Ok(3));
        assert_eq!(
            parse_selector("stash@{x}"),
            Err(StashError::InvalidSelector)
        );
        assert_eq!(parse_selector("HEAD@{1}"), Err(StashError::InvalidSelector));
    }

    #[test]
    fn qualified_selector_canonicalises_and_qualifies() {
        // The write lane puts this string in a child process's argv, so sloppy
        // input must normalise rather than pass through.
        assert_eq!(
            qualified_selector(" stash@{12} ").as_deref(),
            Ok("refs/stash@{12}")
        );
        // A HEAD reflog selector would name an unrelated commit, and an
        // injection-shaped string must never reach argv unvalidated.
        for bad in [
            "HEAD@{1}",
            "refs/stash@{0}",
            "stash@{0} --help",
            "stash@{0}; rm -rf /",
            "stash@{-1}",
            "",
        ] {
            assert_eq!(
                qualified_selector(bad),
                Err(StashError::InvalidSelector),
                "{bad} must not be accepted"
            );
        }
    }

    #[test]
    fn scope_description_lists_the_selection_once_each() {
        // The detail behind `stash.empty_scope`: the user chose these paths, so
        // the sentence names them. Order is normalised because the caller's
        // selection order is a click order, not information.
        let scoped = request(false, false, &["src/b.rs", "src/a.rs", "src/a.rs"]);
        assert_eq!(scoped.scope_description(), "src/a.rs, src/b.rs");
        let wide = request(false, false, &[]);
        assert_eq!(wide.scope_description(), "entire repository");
    }

    #[test]
    fn list_row_parses_branch_from_default_message() {
        let row = row(
            "stash@{0}",
            OID_A,
            "WIP on feature/login: 1234abcd temp work",
        );
        let entry = parse_list_row(&row).unwrap();
        assert_eq!(entry.index, 0);
        assert_eq!(entry.branch.as_deref(), Some("feature/login"));
        assert_eq!(entry.oid, Oid::from_hex(OID_A).unwrap());
        assert_eq!(
            entry.time, TIME,
            "the panel shows when the work was stashed"
        );
    }

    #[test]
    fn custom_message_has_no_branch() {
        let row = row("stash@{1}", OID_A, "before experiment");
        let entry = parse_list_row(&row).unwrap();
        assert!(entry.branch.is_none());
    }

    #[test]
    fn malformed_row_is_rejected() {
        assert!(parse_list_row("no separator").is_none());
        assert!(parse_list_row(&row("HEAD@{0}", OID_A, "msg")).is_none());
        // A missing or non-hex oid must not produce an entry: the oid is the
        // identity the read lane looks entries up by, so a half-parsed row would
        // make a real entry invisible or, worse, resolvable to the wrong object.
        assert!(parse_list_row("stash@{0}\u{1f}no-oid\u{1f}1700000000\u{1f}msg").is_none());
        assert!(parse_list_row("stash@{0}\u{1f}zzzz\u{1f}1700000000\u{1f}msg").is_none());
        assert!(parse_list_row("stash@{0}\u{1f}").is_none());
        // The same reasoning applies to the timestamp: without it the panel would
        // have to invent a date, and a row missing a field is a format mismatch —
        // the whole row is then untrustworthy, not just the one field. These rows
        // carry a valid oid so the rejection can only come from the time column.
        assert!(parse_list_row(&row_time("stash@{0}", OID_A, None, "msg")).is_none());
        assert!(parse_list_row(&row_time("stash@{0}", OID_A, Some("no-time"), "msg")).is_none());
        assert!(parse_list_row(&row_time("stash@{0}", OID_A, Some(""), "msg")).is_none());
    }

    #[test]
    fn oid_lookup_only_answers_for_live_entries() {
        let a = Oid::from_hex(OID_A).unwrap();
        let b = Oid::from_hex(OID_B).unwrap();
        let entries = vec![entry("stash@{0}", 0, a), entry("stash@{1}", 1, b)];
        assert_eq!(
            entry_for_oid(&entries, b).map(|e| e.selector.as_str()),
            Some("stash@{1}")
        );
        // Dropped, popped or gc-pending oids and foreign commits answer None.
        assert_eq!(entry_for_oid(&entries, Oid::from_hex(OID_C).unwrap()), None);
        assert_eq!(entry_for_oid(&[], a), None);
    }

    fn change(rel: &str, kind: ChangeKind) -> Change {
        Change::new(RepoPath::new(rel).unwrap(), kind, Stage::Unstaged)
    }

    // Fixture object ids: any 40 hex characters are a valid oid, and using three
    // fixed ones keeps the parse/lookup assertions readable.
    const OID_A: &str = "1111111111111111111111111111111111111111";
    const OID_B: &str = "2222222222222222222222222222222222222222";
    const OID_C: &str = "3333333333333333333333333333333333333333";

    /// One `%gd<US>%H<US>%ct<US>%gs` row as the adapters deliver it.
    fn row(selector: &str, hex: &str, message: &str) -> String {
        let time = TIME.to_string();
        row_time(selector, hex, Some(time.as_str()), message)
    }

    /// Same row with the time column under test control: `None` drops the column
    /// the way an older adapter build would, `Some` writes it verbatim.
    fn row_time(selector: &str, hex: &str, time: Option<&str>, message: &str) -> String {
        match time {
            Some(time) => format!("{selector}\u{1f}{hex}\u{1f}{time}\u{1f}{message}"),
            None => format!("{selector}\u{1f}{hex}\u{1f}{message}"),
        }
    }

    // One fixture timestamp for every readable row; the value is arbitrary but
    // fixed, because the assertions care that the field round-trips, not which
    // second it names.
    const TIME: i64 = 1_577_934_245;

    fn entry(selector: &str, index: usize, oid: Oid) -> StashEntry {
        StashEntry {
            selector: selector.to_string(),
            index,
            oid,
            time: TIME,
            message: "WIP on main".to_string(),
            branch: Some("main".to_string()),
        }
    }

    fn request(keep_index: bool, include_untracked: bool, paths: &[&str]) -> StashPushRequest {
        StashPushRequest {
            message: Some("WIP".to_string()),
            include_untracked,
            keep_index,
            paths: paths.iter().map(|p| RepoPath::new(*p).unwrap()).collect(),
        }
    }

    #[test]
    fn push_argv_plain_matches_legacy_shape() {
        let argv = push_argv(&request(false, false, &[]));
        assert_eq!(argv, ["stash", "push", "-q", "-m", "WIP"]);
    }

    #[test]
    fn push_argv_carries_all_three_advanced_flags_and_literal_pathspecs() {
        // Order documented on `push_argv`; pathspecs after `--` with the
        // `:(literal)` prefix (D38) so a name like `*[x]` stashes itself.
        let argv = push_argv(&request(true, false, &["src/app.rs", "docs dir/笔记.txt"]));
        assert_eq!(
            argv,
            [
                "stash",
                "push",
                "-q",
                "-m",
                "WIP",
                "--keep-index",
                "--",
                ":(literal)src/app.rs",
                ":(literal)docs dir/笔记.txt"
            ]
        );
    }

    #[test]
    fn push_argv_untracked_without_paths_keeps_scope_marker_out() {
        let argv = push_argv(&request(false, true, &[]));
        assert_eq!(
            argv,
            ["stash", "push", "-q", "-m", "WIP", "--include-untracked"]
        );
        assert!(!argv.contains(&"--".to_string()));
    }

    #[test]
    fn push_argv_without_message_emits_no_minus_m() {
        let mut request = request(false, false, &[]);
        request.message = None;
        assert_eq!(push_argv(&request), ["stash", "push", "-q"]);
    }

    #[test]
    fn keep_index_untracked_with_paths_is_refused_before_spawn() {
        // Measured git 2.56 breakage: rc 128 *after* the entry was created and
        // the files removed. The engine must never spawn this combination.
        let broken = request(true, true, &["file2.txt"]);
        assert_eq!(broken.validate(), Err(StashError::KeepIndexConflict));
        assert_eq!(
            StashError::KeepIndexConflict.message_key(),
            "stash.keep_index_conflict"
        );
        // Each pairwise combination stays valid (all measured rc 0):
        assert_eq!(request(true, false, &["a.txt"]).validate(), Ok(()));
        assert_eq!(request(false, true, &["a.txt"]).validate(), Ok(()));
        assert_eq!(request(true, true, &[]).validate(), Ok(()));
        assert_eq!(request(false, false, &[]).validate(), Ok(()));
    }

    #[test]
    fn covers_follows_scope_and_untracked_visibility() {
        let scoped = request(false, false, &["src"]);
        assert!(scoped.covers(&change("src/app.rs", ChangeKind::Modified)));
        // A directory row covers its subtree.
        assert!(scoped.covers(&change("src/deep/module.rs", ChangeKind::Added)));
        assert!(!scoped.covers(&change("src-tauri/app.rs", ChangeKind::Modified)));
        assert!(!scoped.covers(&change("src/new.txt", ChangeKind::Untracked)));
        // With include_untracked the same scope does cover it.
        let with_untracked = request(false, true, &["src"]);
        assert!(with_untracked.covers(&change("src/new.txt", ChangeKind::Untracked)));
        // Empty scope covers everything the mode sees.
        let wide = request(false, false, &[]);
        assert!(wide.covers(&change("anywhere.txt", ChangeKind::Deleted)));
        assert!(!wide.covers(&change("fresh.txt", ChangeKind::Untracked)));
    }

    #[test]
    fn base_parent_is_the_first_parent() {
        let base = Oid::from_hex("1111111111111111111111111111111111111111").unwrap();
        let index = Oid::from_hex("2222222222222222222222222222222222222222").unwrap();
        assert_eq!(base_parent(&[base, index]), Some(base));
        assert_eq!(base_parent(&[]), None);
    }

    #[test]
    fn untracked_parent_is_the_third_and_only_the_third() {
        // The viewer must be able to tell "this entry has no untracked half" from
        // "it has one" without counting, so parent 2 (the recorded index state)
        // must not be mistaken for it.
        let a = Oid::from_hex("1111111111111111111111111111111111111111").unwrap();
        let b = Oid::from_hex("2222222222222222222222222222222222222222").unwrap();
        let c = Oid::from_hex("3333333333333333333333333333333333333333").unwrap();
        assert_eq!(untracked_parent(&[a, b, c]), Some(c));
        assert_eq!(untracked_parent(&[a, b]), None);
        assert_eq!(untracked_parent(&[]), None);
    }

    /// Probe built from a set of "this path exists" answers plus which of them are
    /// real directories. Anything not listed reads as absent, so a test states only
    /// the occupiers it cares about — mirroring how the worktree looks.
    struct Fixture {
        dirs: Vec<&'static str>,
        files: Vec<&'static str>,
    }

    impl Fixture {
        fn probe(&self) -> impl Fn(&RepoPath) -> Occupation + '_ {
            move |path: &RepoPath| {
                let s = path.as_str();
                if self.dirs.contains(&s) {
                    Some(true)
                } else if self.files.contains(&s) {
                    Some(false)
                } else {
                    None
                }
            }
        }

        fn blocked(&self, paths: &[&'static RepoPath]) -> Vec<String> {
            blocked_untracked_paths(paths, self.probe())
                .into_iter()
                .map(|p| p.as_str().to_string())
                .collect()
        }
    }

    fn rp(s: &'static str) -> &'static RepoPath {
        // Leaked because the fixture hands out references with the same lifetime a
        // caller's `&[&RepoPath]` has; tests are the only user.
        Box::leak(Box::new(RepoPath::from_git_output(s)))
    }

    #[test]
    fn every_measured_leaf_occupation_blocks_the_entry() {
        // out5 F/H, out6 K/L/M/O, out7 P4, out8 R1-R4, out10 T3/T4, out11 U1/U2:
        // git refuses when the leaf is *anything*, so every occupation that is not
        // "absent" must block. The list is one entry per measured shape; a symlink
        // is indistinguishable from a file to the predicate, which is the point.
        for leaf in [
            "file",
            "empty-dir",
            "non-empty-dir",
            "dangling-link",
            "link-to-file",
            "link-to-dir",
        ] {
            let occupied = Fixture {
                dirs: if leaf.contains("dir") {
                    vec![leaf]
                } else {
                    vec![]
                },
                files: if leaf.contains("dir") {
                    vec![]
                } else {
                    vec![leaf]
                },
            };
            assert_eq!(
                occupied.blocked(&[rp(leaf)]),
                vec![leaf.to_string()],
                "leaf shape {leaf} must block"
            );
        }
    }

    #[test]
    fn an_absent_leaf_with_absent_or_empty_parents_is_free() {
        // out8 R5: the whole directory chain was pruned by `stash -u` and git
        // recreates it, so nothing here may block.
        let empty_parents = Fixture {
            dirs: vec!["dir", "dir/sub"],
            files: vec![],
        };
        assert!(empty_parents.blocked(&[rp("dir/sub/f.txt")]).is_empty());
        let nothing = Fixture {
            dirs: vec![],
            files: vec![],
        };
        assert!(nothing.blocked(&[rp("dir/sub/f.txt")]).is_empty());
        assert!(nothing.blocked(&[rp("a.txt")]).is_empty());
    }

    #[test]
    fn a_non_directory_ancestor_blocks_and_is_reported_as_the_entry() {
        // out7 P1 and out10 T1/T2/T5: file, symlink-to-file, symlink-to-dir and
        // dangling link at an ancestor all produce git's
        // `cannot create directory` refusal. The reported path is the entry, not
        // the shared ancestor, because that is the file the user must clear.
        for ancestor in ["dir", "dir/sub"] {
            let blocked = Fixture {
                dirs: vec![],
                files: vec![ancestor],
            };
            assert_eq!(
                blocked.blocked(&[rp("dir/sub/f.txt")]),
                vec!["dir/sub/f.txt"],
                "ancestor {ancestor} as a file must block its entry"
            );
        }
        // A real directory mid-path never blocks on its own (out8 R5 again), even
        // when a deeper component is the occupier.
        let deep = Fixture {
            dirs: vec!["dir"],
            files: vec!["dir/sub"],
        };
        assert_eq!(deep.blocked(&[rp("dir/sub/f.txt")]), vec!["dir/sub/f.txt"]);
    }

    #[test]
    fn one_ancestor_occupier_blocks_every_entry_under_it() {
        // The reason the rule is per-component rather than per-leaf: `dir` being a
        // file refuses every stashed path below it, and the user needs to see how
        // many files are affected, not one representative.
        let blocked = Fixture {
            dirs: vec![],
            files: vec!["dir"],
        };
        let mut got = blocked.blocked(&[rp("dir/a.txt"), rp("dir/b.txt"), rp("other.txt")]);
        got.sort();
        assert_eq!(got, vec!["dir/a.txt".to_string(), "dir/b.txt".to_string()]);
    }

    #[test]
    fn sibling_entries_do_not_leak_across_prefixes() {
        // A directory row must not be read as blocking a different subtree that
        // merely shares a name prefix (`dir` vs `dir-2`, and `dirx`).
        let blocked = Fixture {
            dirs: vec![],
            files: vec!["dir"],
        };
        assert!(blocked.blocked(&[rp("dir-2/a.txt")]).is_empty());
        assert!(blocked.blocked(&[rp("dirx/a.txt")]).is_empty());
        assert!(blocked.blocked(&[rp("other/dir/a.txt")]).is_empty());
    }

    #[test]
    fn probe_reports_absent_free_directory_and_occupied_against_a_real_worktree() {
        // The classification the whole predicate rests on, pinned against real
        // files rather than only against the fixture: absent is `None`, a real
        // directory is `Some(true)`, anything else is `Some(false)`.
        //
        // The dangling-symlink case (probe7 P4 / probe10 T4: `try_exists` calls it
        // absent, git refuses it) is *not* exercised here on purpose — creating a
        // native symlink needs Windows developer mode, and a test that silently
        // skipped its own headline claim would be the same mistake as an unverified
        // probe setup. What the unit test can pin is that the probe is
        // `symlink_metadata`-shaped (a link reports as a non-directory, the same
        // answer a file gets) and that the git-level measurement stands behind it.
        let root = std::env::temp_dir().join(format!(
            "git-core-probe-{}-{}",
            std::process::id(),
            "worktree"
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        assert_eq!(
            probe_worktree(&root, &RepoPath::from_git_output("missing.txt")),
            None
        );

        std::fs::write(root.join("file.txt"), b"x").unwrap();
        assert_eq!(
            probe_worktree(&root, &RepoPath::from_git_output("file.txt")),
            Some(false)
        );

        std::fs::create_dir(root.join("empty")).unwrap();
        assert_eq!(
            probe_worktree(&root, &RepoPath::from_git_output("empty")),
            Some(true)
        );
        // An empty directory is still an occupation: the rule is "not absent", not
        // "not empty" (out8 R1/R3).
        assert!(probe_worktree(&root, &RepoPath::from_git_output("empty")).is_some());

        // Under a subdirectory, so the ancestor walk is exercised too.
        std::fs::create_dir(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/nested.txt"), b"x").unwrap();
        assert_eq!(
            probe_worktree(&root, &RepoPath::from_git_output("sub/nested.txt")),
            Some(false)
        );
        assert_eq!(
            probe_worktree(&root, &RepoPath::from_git_output("sub/absent.txt")),
            None
        );
        // A path whose ancestor is a *file* cannot be stated as an error here: the
        // OS reports "not found", which the predicate reads as free. That is the
        // documented fail-open, and the ancestor rule catches the real case before
        // it reaches a leaf probe.
        std::fs::write(root.join("afile"), b"x").unwrap();
        assert_eq!(
            probe_worktree(&root, &RepoPath::from_git_output("afile/deep.txt")),
            None
        );
        assert!(
            blocked_untracked_paths(&[&RepoPath::from_git_output("afile/deep.txt")], |p| {
                probe_worktree(&root, p)
            })
            .iter()
            .any(|p| p.as_str() == "afile/deep.txt")
        );

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn cap_sorts_then_reports_the_full_count() {
        let paths: Vec<RepoPath> = (0..=MAX_BLOCKED_PATHS)
            .map(|i| RepoPath::from_git_output(format!("build/gen-{i:04}.o")))
            .collect();
        let block = UntrackedBlock::cap(paths);
        assert_eq!(block.paths.len(), MAX_BLOCKED_PATHS);
        assert_eq!(block.total, MAX_BLOCKED_PATHS + 1);
        assert!(block.truncated);
        assert!(block.is_blocked());
        // Sorted, so the visible prefix is stable across refreshes: the reverse
        // input order has to produce the same first element.
        let reversed: Vec<RepoPath> = (0..=MAX_BLOCKED_PATHS)
            .rev()
            .map(|i| RepoPath::from_git_output(format!("build/gen-{i:04}.o")))
            .collect();
        assert_eq!(UntrackedBlock::cap(reversed).paths, block.paths);
    }

    #[test]
    fn cap_keeps_a_short_list_whole_and_unblocked() {
        let block = UntrackedBlock::cap(vec![
            RepoPath::from_git_output("z.txt"),
            RepoPath::from_git_output("a.txt"),
        ]);
        assert_eq!(
            block.paths,
            vec![
                RepoPath::from_git_output("a.txt"),
                RepoPath::from_git_output("z.txt")
            ]
        );
        assert_eq!(block.total, 2);
        assert!(!block.truncated);
        assert!(block.is_blocked());

        let empty = UntrackedBlock::cap(vec![]);
        assert!(!empty.is_blocked());
        assert_eq!(empty.total, 0);
        assert_eq!(empty, UntrackedBlock::default());
    }

    #[test]
    fn an_occupied_leaf_names_itself_as_the_thing_to_move() {
        // The `.tmp/stashprobe-1212/out12.log` A case: the leaf is the occupier, so
        // the leaf is what a rename has to take away.
        let fixture = Fixture {
            dirs: vec![],
            files: vec!["leaf.txt"],
        };
        let path = RepoPath::from_git_output("leaf.txt");
        assert_eq!(
            occupier_of(&path, &fixture.probe()).map(|p| p.as_str().to_string()),
            Some("leaf.txt".to_string())
        );
    }

    #[test]
    fn an_occupied_ancestor_is_named_instead_of_the_entry_under_it() {
        // `.tmp/stashprobe-1212/out12c.log`: the refusal names `sub/deep.txt`, but
        // that path does not exist — the file at `sub` is the only movable thing,
        // and moving IT is what was measured to let the pop succeed.
        let fixture = Fixture {
            dirs: vec![],
            files: vec!["sub"],
        };
        let path = RepoPath::from_git_output("sub/deep.txt");
        assert_eq!(
            occupier_of(&path, &fixture.probe()).map(|p| p.as_str().to_string()),
            Some("sub".to_string())
        );
    }

    #[test]
    fn a_free_path_has_no_occupier_to_move() {
        let fixture = Fixture {
            dirs: vec!["sub"],
            files: vec![],
        };
        let path = RepoPath::from_git_output("sub/deep.txt");
        assert_eq!(occupier_of(&path, &fixture.probe()), None);
    }

    #[test]
    fn the_shallowest_occupier_wins_so_one_move_frees_the_whole_prefix() {
        // Both `sub` and the leaf are non-directories here. Naming the shallowest is
        // what lets a single rename free every sibling entry at once; naming the leaf
        // would ask for a move that cannot even run, because `sub/x.txt` is not
        // reachable while `sub` is a file.
        let fixture = Fixture {
            dirs: vec![],
            files: vec!["sub", "sub/x.txt"],
        };
        let path = RepoPath::from_git_output("sub/x.txt");
        assert_eq!(
            occupier_of(&path, &fixture.probe()).map(|p| p.as_str().to_string()),
            Some("sub".to_string())
        );
    }

    #[test]
    fn a_repeated_component_is_classified_by_position_not_by_name() {
        // `a/a`: the first component's text equals the file name, so a name-equality
        // test for "is this the leaf" would stop at the ancestor. A directory there
        // is free, so the answer must come from the second component.
        let as_dir = Fixture {
            dirs: vec!["a/a", "a"],
            files: vec![],
        };
        let path = RepoPath::from_git_output("a/a");
        assert_eq!(
            occupier_of(&path, &as_dir.probe()).map(|p| p.as_str().to_string()),
            Some("a/a".to_string())
        );

        // And the mirror: `a` as a file blocks as the ancestor even though the leaf
        // name repeats it.
        let ancestor_as_file = Fixture {
            dirs: vec![],
            files: vec!["a"],
        };
        assert_eq!(
            occupier_of(&path, &ancestor_as_file.probe()).map(|p| p.as_str().to_string()),
            Some("a".to_string())
        );
    }

    #[test]
    fn one_shared_blocker_is_counted_once_as_a_rename() {
        // A file at `sub` blocks both entries. The dialog must offer ONE rename and
        // say "1 file", not list the same file twice because two entries tripped on
        // it — the count the user acts on is the number of renames, not of entries.
        let fixture = Fixture {
            dirs: vec![],
            files: vec!["sub"],
        };
        let paths = [rp("sub/a.txt"), rp("sub/b.txt")];
        let block = occupiers_of(&paths, fixture.probe());
        assert_eq!(block.total, 1);
        assert_eq!(block.paths.len(), 1);
        assert_eq!(block.paths[0].as_str(), "sub");
        assert!(!block.truncated);
    }

    #[test]
    fn distinct_blockers_are_each_named_and_sorted() {
        let fixture = Fixture {
            dirs: vec!["keep"],
            files: vec!["z.txt", "sub"],
        };
        let paths = [rp("z.txt"), rp("sub/a.txt"), rp("keep/free.txt")];
        let block = occupiers_of(&paths, fixture.probe());
        // `keep/free.txt` is free (real directory above, absent leaf) and contributes
        // nothing, while the two real blockers come back sorted and deduped.
        assert_eq!(block.total, 2);
        assert_eq!(block.paths[0].as_str(), "sub");
        assert_eq!(block.paths[1].as_str(), "z.txt");
    }

    #[test]
    fn a_rename_slot_skips_names_that_are_already_taken() {
        let path = RepoPath::from_git_output("a.txt");
        let taken = ["a.txt.ai-git-conflict", "a.txt.ai-git-conflict.2"];
        let slot = free_rename_slot(&path, |candidate| {
            taken.iter().any(|name| *name == candidate.as_str())
        });
        assert_eq!(
            slot.map(|p| p.as_str().to_string()),
            Some("a.txt.ai-git-conflict.3".to_string())
        );
    }

    #[test]
    fn an_untouched_path_takes_the_bare_suffix() {
        let path = RepoPath::from_git_output("dir/b.txt");
        let slot = free_rename_slot(&path, |_| false);
        assert_eq!(
            slot.map(|p| p.as_str().to_string()),
            Some("dir/b.txt.ai-git-conflict".to_string())
        );
    }

    #[test]
    fn the_rename_slot_stops_at_the_legibility_bound() {
        // Every candidate taken: the answer is "I could not make room", not a
        // sixteenth sibling and not an overwrite of somebody's file.
        let path = RepoPath::from_git_output("a.txt");
        let slot = free_rename_slot(&path, |_| true);
        assert_eq!(slot, None);

        // The bound is the last candidate tried, so the sweep is exactly
        // MAX_LEGIBLE_ROWS wide — proven by freeing only that last name.
        let last = format!("a.txt{RENAME_SUFFIX}.{MAX_LEGIBLE_ROWS}");
        let slot = free_rename_slot(&path, |candidate| candidate.as_str() != last.as_str());
        assert_eq!(slot.map(|p| p.as_str().to_string()), Some(last));
    }

    #[test]
    fn rename_moves_keeps_the_blockers_it_could_not_place() {
        // A mixed batch is the realistic shape: one blocker has room, the other sits
        // in a folder already poisoned with the pattern. Dropping the unnamed row
        // would make the dialog's list lie about how many files are in the way, so
        // it stays with `to == None` and the two partition helpers are what the
        // confirmation reads.
        let blockers = vec![
            RepoPath::from_git_output("a.txt"),
            RepoPath::from_git_output("b.txt"),
        ];
        let moves = rename_moves(&blockers, |candidate| {
            candidate.as_str().starts_with("b.txt")
        });
        assert_eq!(moves.len(), 2);
        assert_eq!(moves[0].from.as_str(), "a.txt");
        assert_eq!(
            moves[0].to.as_ref().map(|p| p.as_str().to_string()),
            Some("a.txt.ai-git-conflict".to_string())
        );
        assert_eq!(moves[1].from.as_str(), "b.txt");
        assert_eq!(moves[1].to, None);
        // The exact pair the 「改名」 confirmation is built from: it promises `a.txt`
        // and warns about `b.txt`, and nothing else.
        assert_eq!(names(&movable_paths(&moves)), ["a.txt"]);
        assert_eq!(names(&stuck_paths(&moves)), ["b.txt"]);
    }

    #[test]
    fn an_all_unnamed_batch_moves_nothing() {
        let blockers = vec![
            RepoPath::from_git_output("a.txt"),
            RepoPath::from_git_output("sub"),
        ];
        let moves = rename_moves(&blockers, |_| true);
        assert!(movable_paths(&moves).is_empty());
        assert_eq!(names(&stuck_paths(&moves)), ["a.txt", "sub"]);
        // The session turns exactly this case into `E_STASH_RENAME_NO_ROOM`, so the
        // two facts have to agree: nothing is movable yet every blocker is listed.
        assert_eq!(moves.len(), 2);
    }

    #[test]
    fn an_empty_blockade_produces_no_moves() {
        // Reachable: the blockade is re-read before the rename, and if the user
        // cleared the files in another window the plan is empty rather than wrong.
        assert!(rename_moves(&[], |_| false).is_empty());
        assert!(movable_paths(&[]).is_empty());
        assert!(stuck_paths(&[]).is_empty());
    }

    #[test]
    fn the_two_partition_helpers_split_the_plan_exactly() {
        // `StashBlockersDto` ships both lists as one partition, and the UI adds their
        // lengths back together to decide between a confirmation, a caveat and the
        // no-room report. A row counted twice, or lost between the two, would make
        // that sentence wrong in a way no single-list test can see — so the property
        // is asserted directly, across a plan that mixes both kinds.
        let blockers = vec![
            RepoPath::from_git_output("a.txt"),
            RepoPath::from_git_output("b.txt"),
            RepoPath::from_git_output("c.txt"),
        ];
        let moves = rename_moves(&blockers, |candidate| {
            candidate.as_str().starts_with("b.txt") || candidate.as_str().starts_with("d.txt")
        });
        let movable = names(&movable_paths(&moves));
        let stuck = names(&stuck_paths(&moves));
        assert_eq!(movable, ["a.txt", "c.txt"]);
        assert_eq!(stuck, ["b.txt"]);
        let mut both: Vec<String> = movable.iter().chain(stuck.iter()).cloned().collect();
        both.sort();
        // Same multiset as the plan, in plan order — disjointness falls out of
        // `to` being one value per row.
        assert_eq!(both, names(&blockers));
    }

    /// The two stderr blocks of `.tmp/r81v-stashpop.log` C1 (`stash pop` on a file
    /// collision) and D1 (`stash pop` where a file stands in a directory's place),
    /// copied byte for byte including the `error: ` prefixes, so every literal the
    /// classifier anchors on is held against what git actually wrote on this machine.
    const C1_STDERR: &str = "new.txt already exists, no checkout\n\
                             error: could not restore untracked files from stash\n";
    const D1_STDERR: &str = "fatal: cannot create directory at 'x': File exists\n\
                             error: could not restore untracked files from stash\n";
    /// The companion line as C1/D1 print it, for fixtures that only need the gate.
    const COMPANION_LINE: &str = "error: could not restore untracked files from stash";

    /// Arm B1/B2 leave stderr *empty* (the conflict text is all stdout) and arm E's
    /// conflicted retry writes `error: could not write index`; neither carries the
    /// companion line, so both must fall out of the classifier as "not a restore
    /// refusal" — the classification the KEY STRINGS section of
    /// `.tmp/r81v-stashpop.log` proves (the companion phrase appears in the
    /// collision arms and nowhere else, `CONFLICT` in none).
    #[test]
    fn a_tracked_conflict_capture_is_not_a_restore_refusal() {
        // B1/B2 stderr, byte for byte: empty.
        assert_eq!(classify_restore_refusal(""), None);
        // E-B-conflict run 2 stderr, byte for byte (a failed pop that is not an
        // untracked-restore refusal).
        assert_eq!(
            classify_restore_refusal("error: could not write index\n"),
            None
        );
        // The arm-B stdout bytes as if they were stderr: `CONFLICT (content)` alone
        // must not classify either.
        assert_eq!(
            classify_restore_refusal(
                "Auto-merging a.txt\nCONFLICT (content): Merge conflict in a.txt\n"
            ),
            None
        );
    }

    /// `.tmp/r81v-stashpop.log` C1/C2, and arm E-C runs 1 and 2 (measured to print
    /// these bytes again after a retry, so one classifier answer is the retry
    /// answer): the file shape names its path unquoted, one line per colliding file.
    #[test]
    fn file_shape_collision_names_the_colliding_path() {
        assert_eq!(
            classify_restore_refusal(C1_STDERR),
            Some(StashRestoreCollision::File {
                paths: vec![RepoPath::from_git_output("new.txt")],
            })
        );
    }

    /// `.tmp/r81v-stashpop.log` D1/D2 and arm E-D runs 1 and 2: the obstacle is
    /// between single quotes, and it is the *file* `x` where git needed the
    /// directory holding `x/data.txt` — a different remedy from the file arm, which
    /// is why the two shapes are different arms.
    #[test]
    fn dir_shape_collision_names_the_obstacle_between_quotes() {
        assert_eq!(
            classify_restore_refusal(D1_STDERR),
            Some(StashRestoreCollision::Directory {
                paths: vec![RepoPath::from_git_output("x")],
            })
        );
        // A quoted path may itself hold spaces (the anchors are the quotes plus the
        // fixed prefix/suffix, not the whitespace): the span between them is taken
        // verbatim.
        assert_eq!(
            classify_restore_refusal(
                "fatal: cannot create directory at 'my dir': File exists\n\
                 error: could not restore untracked files from stash\n"
            ),
            Some(StashRestoreCollision::Directory {
                paths: vec![RepoPath::from_git_output("my dir")],
            })
        );
    }

    /// git prints one file-shape line per colliding file and repeats the same line
    /// when it collides on the same path again, so every distinct line must be
    /// collected (arm C1/C2/E-C show the single-path case; the repeats are the
    /// multi-path case of the same shape). Deduping mirrors [`occupiers_of`]: the
    /// 「改名」 dialog counts renames, not stderr lines.
    #[test]
    fn repeated_colliding_file_lines_collect_every_path_once() {
        let stderr = "new.txt already exists, no checkout\n\
                      build/out.o already exists, no checkout\n\
                      new.txt already exists, no checkout\n\
                      error: could not restore untracked files from stash\n";
        let Some(StashRestoreCollision::File { paths }) = classify_restore_refusal(stderr) else {
            panic!("file shape must collect the multi-line refusal");
        };
        // stderr order, repeats folded.
        assert_eq!(
            names(&paths),
            ["new.txt".to_string(), "build/out.o".to_string()]
        );
    }

    /// The same C1/D1 bytes through `\r\n` terminators: the probe ran on Windows
    /// (git 2.56.0.windows.2), so CRLF is a real capture shape, and a trailing `\r`
    /// left on the line would defeat both anchors.
    #[test]
    fn collision_shapes_classify_identically_under_crlf() {
        assert_eq!(
            classify_restore_refusal(&C1_STDERR.replace('\n', "\r\n")),
            classify_restore_refusal(C1_STDERR)
        );
        assert_eq!(
            classify_restore_refusal(&D1_STDERR.replace('\n', "\r\n")),
            classify_restore_refusal(D1_STDERR)
        );
        // And a capture without a final newline still classifies (`lines()` ends the
        // last line at the last byte).
        assert_eq!(
            classify_restore_refusal(
                "new.txt already exists, no checkout\r\n\
                 error: could not restore untracked files from stash"
            ),
            Some(StashRestoreCollision::File {
                paths: vec![RepoPath::from_git_output("new.txt")],
            })
        );
    }

    /// The KEY STRINGS section measured `would be overwritten by merge` and
    /// `would be overwritten by checkout` in **no** captured arm, and the classifier
    /// must not start inventing collisions from those neighbouring sentences — nor
    /// from a line that merely contains `already exists` inside prose, because the
    /// file shape is anchored on its exact suffix ` already exists, no checkout`.
    #[test]
    fn near_miss_sentences_never_produce_a_path() {
        // The two overwriting sentences, even alongside the companion line: they are
        // not one of the two anchored shapes, so the refusal is `Unnamed`, never a
        // path.
        for sentence in [
            "error: The following untracked working tree files would be overwritten by merge:",
            "error: The following untracked working tree files would be overwritten by checkout:",
        ] {
            let stderr = format!("{sentence}\nnew.txt\n{COMPANION_LINE}\n");
            assert_eq!(
                classify_restore_refusal(&stderr),
                Some(StashRestoreCollision::Unnamed),
                "{sentence} must not name a path"
            );
        }
        // `already exists` inside prose that does not end with the anchored suffix,
        // and without the companion line anyway: no answer at all.
        assert_eq!(
            classify_restore_refusal(
                "note: a file already exists here, so nothing was checked out today\n"
            ),
            None
        );
        // With the companion line present, the same prose still must not name a
        // path — it is a refusal of unparseable shape.
        assert_eq!(
            classify_restore_refusal(&format!(
                "note: a file already exists here, so nothing was checked out\n{COMPANION_LINE}\n"
            )),
            Some(StashRestoreCollision::Unnamed)
        );
        // Dir shape without either quote anchor: no match, no path.
        assert_eq!(
            classify_restore_refusal(&format!(
                "fatal: cannot create directory at x: File exists\n{COMPANION_LINE}\n"
            )),
            Some(StashRestoreCollision::Unnamed)
        );
    }

    /// A refusal whose stderr carries the companion line but no parseable obstacle
    /// must refuse to name one: the house rule that a confident wrong path is worse
    /// than silence (the UI remedy for `Unnamed` says the restore was refused and
    /// quotes no file).
    #[test]
    fn a_refusal_with_unparseable_shape_refuses_to_name_a_path() {
        assert_eq!(
            classify_restore_refusal(&format!(
                "error: some other git sentence\n{COMPANION_LINE}\n"
            )),
            Some(StashRestoreCollision::Unnamed)
        );
        // The bare companion line alone.
        assert_eq!(
            classify_restore_refusal(&format!("{COMPANION_LINE}\n")),
            Some(StashRestoreCollision::Unnamed)
        );
    }

    /// Both shapes in one capture is not a measured arm, so the documented policy
    /// holds: the per-file arm (the actionable 「改名」 remedy) classifies first.
    #[test]
    fn the_file_arm_wins_when_both_shapes_appear() {
        let combined = format!("{C1_STDERR}{D1_STDERR}");
        assert_eq!(
            classify_restore_refusal(&combined),
            Some(StashRestoreCollision::File {
                paths: vec![RepoPath::from_git_output("new.txt")],
            })
        );
    }

    /// Each collision shape gets the sentence whose second half names *that* obstacle:
    /// the file arm says the name is taken, the directory arm says a file stands where
    /// a folder has to be created, and the unnamed arm admits git did not say
    /// (`.tmp/r82b-mixed.log` H1, `.tmp/r81v-stashpop.log` D1). The mapping is asserted
    /// against the literals rather than derived, because `check-i18n` only proves a key
    /// resolves in both locales — it cannot notice a sentence attached to the wrong
    /// shape, which is the mistake a refactor of this `match` would make.
    #[test]
    fn each_collision_shape_selects_its_own_remedy_sentence() {
        assert_eq!(
            restore_partial_message_key(&StashRestoreCollision::File {
                paths: vec![RepoPath::from_git_output("new.txt")],
            }),
            "stash.restore_partial_file"
        );
        assert_eq!(
            restore_partial_message_key(&StashRestoreCollision::Directory {
                paths: vec![RepoPath::from_git_output("x")],
            }),
            "stash.restore_partial_dir"
        );
        assert_eq!(
            restore_partial_message_key(&StashRestoreCollision::Unnamed),
            "stash.restore_partial_unnamed"
        );
    }

    /// The shape must survive with an empty path list: [`Unnamed`] is built whenever git
    /// refuses without naming an obstacle, and the file/dir arms are reachable with an
    /// empty list only if the classifier regresses — so the sentence choice must not
    /// depend on the list, only on the shape.
    #[test]
    fn the_sentence_ignores_whether_paths_came_with_the_shape() {
        assert_eq!(
            restore_partial_message_key(&StashRestoreCollision::File { paths: Vec::new() }),
            "stash.restore_partial_file"
        );
        assert_eq!(
            restore_partial_message_key(&StashRestoreCollision::Directory { paths: Vec::new() }),
            "stash.restore_partial_dir"
        );
    }
}
