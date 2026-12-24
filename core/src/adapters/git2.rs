//! libgit2 (`git2`) write lane: index, commit, checkout, rollback and
//! ignore-file editing (DESIGN.md 4.1 / 4.12.3, decision O5), plus the
//! repository-admin operations of M4/M5 (branches, tags, stash, reset).
//!
//! Only repository-local state is touched here: the index, refs and worktree
//! files. Network operations belong to `adapters::cli` (`GitSync`) because the
//! vendored libgit2 build has no https/ssh transports (D3). History-rewriting
//! and materializing operations libgit2 cannot express (rebase, merge with
//! conflict reporting, cherry-pick/revert, `reset --keep`, `apply --3way`) use
//! the system-git fallback lane named in 4.12.1, always with an argument array
//! and `CREATE_NO_WINDOW`.
//!
//! Error handling follows 2.10.4: every failure maps to a stable code plus an
//! i18n key, with the raw libgit2/git message kept in `context` only.

use crate::adapters::fsread::worktree_path;
use crate::domain::argv::PATHSPEC_LITERAL;
use crate::domain::change::{Change, ChangeKind, ConflictState, Stage};
use crate::domain::commit::{CommitRequest, Signature};
use crate::domain::errorscan::{self, GitFailure};
use crate::domain::history::{
    drop_route, rewrite_refusal, subset_scope, ChainEntry, DropRoute, ReplayTail, RewriteKind,
    RewriteRefusal, RewriteState,
};
use crate::domain::hooks::HookPolicy;
use crate::domain::ids::{Oid, RepoPath};
use crate::domain::ignore::{
    save_gate, IgnoreAddress, IgnoreSaveDecision, IgnoreTarget, RulePattern,
};
use crate::domain::merge_pick::Plan;
use crate::domain::patch::{self, PatchFilePreview, PatchFileStatus, PatchPreview, PatchVerdict};
use crate::domain::refname;
use crate::domain::restore;
use crate::domain::revert;
use crate::domain::rollback::RollbackRequest;
use crate::domain::stash;
use crate::domain::submodule::GITLINK_MODE;
use crate::ports::{DropChanges, GitError, GitWrite, MergeOutcome, ResetMode, RevertStaged};
use git2::build::{CheckoutBuilder, TreeUpdateBuilder};
use git2::{BranchType, Commit, Delta, DiffFindOptions, DiffOptions, ErrorCode, FileMode, Index};
use git2::{IndexEntry, IndexTime, Repository, ResetType, Tree};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Git's executable blob mode. The write lane preserves it from the staged
/// index entry so a `chmod +x` staged by another tool survives a commit.
const EXECUTABLE_BLOB_MODE: u32 = 0o100_755;

/// Git's symlink blob mode (120000), preserved when a link replaces a file.
const SYMLINK_BLOB_MODE: u32 = 0o120_000;

/// How often a deadline-bounded spawn checks its child. The floor is not ours to
/// choose: the Windows system clock resolution defaults to ~15.6 ms, so a shorter
/// interval cannot be delivered by `sleep` and only adds wakeups — the same
/// derivation as [`crate::adapters::cli`]’s cancel poll (DESIGN.md D36). On the
/// other side, this interval *is* the worst-case extra latency a user waits after
/// the child has already exited, so keeping it at one clock tick costs at most
/// 20 ms on top of a ~35 ms spawn — unmeasurable next to gpg itself, whereas a
/// coarser tick would be a visible stall at the end of every signed commit.
const DEADLINE_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// How long the commit-hook lane may wait for one hook before it stops the hook's
/// whole process tree. 300 s is not ours to set: DESIGN.md 4.10 fixes the bound in
/// the requirement this lane implements (「Hooks 执行：仓库根目录、继承用户环境、
/// 捕获 stdout/stderr、5 分钟超时」).
///
/// It is a *wall-clock* bound on the hook execution rather than a per-spawn budget,
/// which is why [`Self::run_commit_hook`] derives one absolute deadline and hands
/// the second attempt only the time the first one left. An unsupported
/// `git hook run` is detected in milliseconds, so the fallback path is not what the
/// bound is protecting against; the thing it protects against is a hook that never
/// returns, and a hook may not get five minutes twice.
///
/// The bound exists because the alternative is unbounded in the worst way: the hook
/// holds this write lane, and a wedged descendant keeps the repository's
/// `index.lock`, so every later operation — here and in every other tool — reports
/// the held-lock error (`error.index_lock`) until somebody kills it by hand.
const HOOK_DEADLINE: Duration = Duration::from_secs(300);

/// How long a signed commit may wait for its child before the lane gives up.
/// 300 s is the value DESIGN.md 4.10 already fixes for the other interactive,
/// user-blocking child this product starts (hooks: 「捕获 stdout/stderr、5 分钟
/// 超时」), and signing belongs to the same class: the wait is a human answering
/// pinentry or touching a smartcard, which no shorter bound may interrupt, and
/// nothing in gpg offers a bound of its own to inherit (pinentry’s default
/// timeout is “never”). Taking [`HOOK_DEADLINE`] rather than restating a second
/// 300 s means one user-visible patience policy for “a git child is waiting on
/// you”, instead of two numbers that can drift apart while claiming to agree.
///
/// The bound exists because the alternative is unbounded: an abandoned prompt
/// would otherwise hold this write lane — and with it the repository’s index
/// lock — open for as long as the terminal stays open.
const SIGNING_DEADLINE: Duration = HOOK_DEADLINE;

/// The `(NAME, EMAIL, DATE)` env keys for the author side of a plumbing spawn.
/// Named because a typo in one of these strings is silent: git falls back to
/// `user.name`/the current clock and the commit is written with the wrong
/// identity, which is the one outcome this lane exists to avoid.
const GIT_AUTHOR_ENV: (&str, &str, &str) =
    ("GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL", "GIT_AUTHOR_DATE");

/// Committer counterpart of [`GIT_AUTHOR_ENV`].
const GIT_COMMITTER_ENV: (&str, &str, &str) = (
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
    "GIT_COMMITTER_DATE",
);

/// Lower epoch bound git accepts in a numeric `GIT_*_DATE` (1973-03-03T09:46:40Z).
/// Measured boundary, not a policy: `99999999 +0800` exits 128 with
/// `fatal: invalid date format`, `100000000 +0800` is stored verbatim.
const GIT_ENV_DATE_MIN_EPOCH: i64 = 100_000_000;

/// Upper epoch bound git accepts in a numeric `GIT_*_DATE` (2099-12-31T23:59:59Z),
/// found by binary search over the same probe (largest accepted
/// `4102444799 +0000`, first rejected `4102444800 +0000`) — i.e. git’s own
/// "three digits of year" style heuristic, not a 32-bit limit: `2147483648` and
/// `3000000000` are both accepted, so the usual 2038 story does not apply here.
const GIT_ENV_DATE_MAX_EPOCH: i64 = 4_102_444_799;

/// Exclusive bound on `|offset_minutes|` for a numeric `GIT_*_DATE`. Measured:
/// `+2359`/`-2359` (1439 minutes) are honoured, `+2400` is replaced by the local
/// zone without any complaint. The band is therefore ±1439 and the constant is the
/// first rejected value, so the check reads `<` rather than `<=` — and the reason to
/// check at all is that this particular overflow is silent.
const GIT_ENV_DATE_MAX_OFFSET_MINUTES: i32 = 1440;

/// Worktree-side write operations.
pub struct Git2Repo {
    repo: Repository,
    root: PathBuf,
    /// The 「运行 Git 提交钩子」 policy this lane consults before every spawn listed in
    /// [`crate::domain::hooks::HOOK_BEARING_VERBS`].
    ///
    /// A policy value rather than a `bool` because the answer is not one fact: it is the
    /// global setting plus the request currently in flight, and the two live in different
    /// layers (settings save vs session entry point). See [`GitWrite::attach_hook_policy`].
    hooks: HookPolicy,
}

impl Git2Repo {
    /// Opens the repository whose worktree root (or gitdir) is `root`.
    /// A bare repository is rejected: the write lane needs a worktree.
    pub fn open(root: &Path) -> Result<Self, GitError> {
        let repo = Repository::open(root).map_err(|error| open_error(root, error))?;
        if repo.is_bare() {
            return Err(
                GitError::new(crate::ports::E_BARE_REPOSITORY, "error.bare_repository")
                    .with_context(root.display().to_string()),
            );
        }
        Ok(Self {
            repo,
            root: root.to_path_buf(),
            // Unattached lanes follow the app's baseline, which is git's own behaviour
            // (hooks run). A lane built by a test or a tool without the router wired still
            // behaves like the command line rather than silently differing from it.
            hooks: HookPolicy::with_settings_default(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn workdir(&self) -> Result<&Path, GitError> {
        self.repo.workdir().ok_or_else(|| {
            GitError::new(crate::ports::E_BARE_REPOSITORY, "error.bare_repository")
                .with_context(self.root.display().to_string())
        })
    }

    /// HEAD commit, or `None` for an unborn branch.
    fn head_commit(&self) -> Result<Option<Commit<'_>>, GitError> {
        match self.repo.head() {
            Ok(head) => match head.peel_to_commit() {
                Ok(commit) => Ok(Some(commit)),
                Err(error) if is_unborn(&error) => Ok(None),
                Err(error) => Err(mapped(error, crate::ports::E_HEAD_FAILED, "head.failed")),
            },
            Err(error) if is_unborn(&error) => Ok(None),
            Err(error) => Err(mapped(error, crate::ports::E_HEAD_FAILED, "head.failed")),
        }
    }

    fn head_tree(&self) -> Result<Option<Tree<'_>>, GitError> {
        match self.head_commit()? {
            Some(commit) => commit
                .tree()
                .map(Some)
                .map_err(|error| mapped(error, crate::ports::E_HEAD_FAILED, "head.failed")),
            None => Ok(None),
        }
    }

    /// Empty tree used as the baseline for an unborn HEAD (M1 Step 3).
    fn empty_tree(&self) -> Result<Tree<'_>, GitError> {
        let id = self
            .repo
            .treebuilder(None)
            .and_then(|builder| builder.write())
            .map_err(|error| mapped(error, crate::ports::E_COMMIT_FAILED, "commit.failed"))?;
        self.repo
            .find_tree(id)
            .map_err(|error| mapped(error, crate::ports::E_COMMIT_FAILED, "commit.failed"))
    }

    /// Baseline for the projection: HEAD's tree, or the empty tree when the
    /// branch has no commits yet.
    fn baseline_tree(&self) -> Result<Tree<'_>, GitError> {
        match self.head_tree()? {
            Some(tree) => Ok(tree),
            None => self.empty_tree(),
        }
    }

    /// Points HEAD at `target` after a commit: the symbolic branch ref is
    /// rewritten, or HEAD is detached when it was detached before.
    fn move_head(&self, target: git2::Oid) -> Result<(), GitError> {
        let head = self
            .repo
            .find_reference("HEAD")
            .map_err(|error| mapped(error, crate::ports::E_COMMIT_FAILED, "commit.failed"))?;
        let symbolic = head
            .symbolic_target()
            .map_err(|error| mapped(error, crate::ports::E_COMMIT_FAILED, "commit.failed"))?
            .map(str::to_string);
        match symbolic {
            Some(name) if name.starts_with("refs/heads/") => {
                self.repo
                    .reference(&name, target, true, "commit (ai-git)")
                    .map_err(|error| {
                        mapped(error, crate::ports::E_COMMIT_FAILED, "commit.failed")
                    })?;
            }
            _ => {
                self.repo.set_head_detached(target).map_err(|error| {
                    mapped(error, crate::ports::E_COMMIT_FAILED, "commit.failed")
                })?;
            }
        }
        Ok(())
    }

    /// Re-points the on-disk index at the committed tree for `paths` only, so
    /// staged entries that were not part of this commit stay staged.
    ///
    /// An entry that already holds the committed blob is left exactly as it is, stat
    /// data included. Rewriting it is not a no-op: [`index_entry`] has no file to stat,
    /// so it writes zeroes, and git reads a zeroed stat as "this work-tree file has not
    /// been checked" — every later `git apply --index` on that path then refuses with
    /// `error: <path>: does not match index`. Measured on the state this lane produces
    /// itself (`.tmp/r41-seqdiag4.log`): the same patch bytes gate rc=1 before a
    /// `git status` and rc=0 after one, because status refreshes the stat cache. Since
    /// the second revert of a batch does not run a status first, the batch refused with
    /// a message blaming the user's work tree.
    fn sync_index_paths(&self, tree: &Tree<'_>, paths: &[&RepoPath]) -> Result<(), GitError> {
        let mut index = self.repo.index().map_err(index_error)?;
        for path in paths {
            let git_path = Path::new(path.as_str());
            match tree.get_path(git_path) {
                Ok(entry) => {
                    if index
                        .get_path(git_path, 0)
                        .is_some_and(|current| current.id == entry.id())
                    {
                        continue;
                    }
                    let entry = index_entry(path.as_str(), entry.filemode() as u32, entry.id());
                    index.add(&entry).map_err(index_error)?;
                }
                Err(error) if error.code() == ErrorCode::NotFound => {
                    if index.get_path(git_path, 0).is_some() {
                        index.remove_path(git_path).map_err(index_error)?;
                    }
                }
                Err(error) => return Err(index_error(error)),
            }
        }
        index.write().map_err(index_error)
    }

    /// Resets index entries for `paths` to the given tree (HEAD by default),
    /// removing entries that do not exist in it. Untouched entries survive.
    fn reset_index_to_tree(
        index: &mut Index,
        tree: Option<&Tree<'_>>,
        paths: &[RepoPath],
    ) -> Result<bool, GitError> {
        let mut dirty = false;
        for path in paths {
            let git_path = Path::new(path.as_str());
            let entry = match tree {
                Some(tree) => match tree.get_path(git_path) {
                    Ok(entry) => Some(entry),
                    Err(error) if error.code() == ErrorCode::NotFound => None,
                    Err(error) => return Err(index_error(error)),
                },
                None => None,
            };
            match entry {
                Some(entry) => {
                    index
                        .add(&index_entry(
                            path.as_str(),
                            entry.filemode() as u32,
                            entry.id(),
                        ))
                        .map_err(index_error)?;
                    dirty = true;
                }
                None => {
                    if index.get_path(git_path, 0).is_some() {
                        index.remove_path(git_path).map_err(index_error)?;
                        dirty = true;
                    }
                }
            }
        }
        Ok(dirty)
    }

    fn ignore_file_path(&self, target: IgnoreTarget) -> Result<PathBuf, GitError> {
        match target {
            IgnoreTarget::Gitignore => {
                Ok(self.workdir()?.join(IgnoreTarget::Gitignore.file_name()))
            }
            // `info/exclude` lives in the common dir so linked worktrees share
            // the same local exclude list, matching `git rev-parse --git-path`.
            IgnoreTarget::Exclude => Ok(self
                .repo
                .commondir()
                .join("info")
                .join(IgnoreTarget::Exclude.file_name())),
        }
    }

    /// Filesystem location of a body-edit address (DESIGN.md gap ④). The
    /// append lane's [`Self::ignore_file_path`] cannot express the directory
    /// dimension, so this resolves it separately: the directory component goes
    /// through the same traversal guard the worktree read lane uses, which is
    /// what structurally guarantees a directory-scoped save can never land on
    /// the root `.gitignore`. Reads of the same addresses happen on the read
    /// lanes (gix/cli), which resolve the identical paths natively.
    fn ignore_address_path(&self, address: &IgnoreAddress) -> Result<PathBuf, GitError> {
        match address {
            IgnoreAddress::Gitignore { directory: None } => Ok(self.workdir()?.join(".gitignore")),
            IgnoreAddress::Gitignore {
                directory: Some(directory),
            } => {
                let dir = worktree_path(self.workdir()?, directory)?;
                Ok(dir.join(".gitignore"))
            }
            IgnoreAddress::Exclude => Ok(self
                .repo
                .commondir()
                .join("info")
                .join(IgnoreTarget::Exclude.file_name())),
        }
    }

    fn head_id(&self) -> Result<Option<git2::Oid>, GitError> {
        Ok(self.head_commit()?.map(|commit| commit.id()))
    }

    fn find_commit(&self, id: Oid) -> Result<Commit<'_>, GitError> {
        self.repo
            .find_commit(domain_oid_to_git(id))
            .map_err(|error| {
                GitError::not_found(format!("commit {}", id.to_hex()))
                    .with_context(error.message().to_string())
            })
    }

    /// How many parents one commit has, read from the object database.
    ///
    /// This is the only cheap way for a write lane to learn whether a commit is a
    /// merge *before* handing it to `git revert`/`git cherry-pick`. The alternatives
    /// were rejected on measurement, not taste (D87 ④): parsing git's rc 128
    /// `is a merge but no -m option was given` afterwards means a sequencer has
    /// already been started against a commit we have decided not to touch, and
    /// asking the caller is not an option because the wire type deliberately
    /// carries no parent list into the write path. `parent_count` reads the commit
    /// header, so unlike walking `parents()` it allocates nothing, and the count —
    /// never the parent oids — is all `Plan::decide` needs.
    ///
    /// A commit that cannot be looked up is reported as an unknown revision rather
    /// than surfacing libgit2's "object not found": every other write lane answers
    /// a bad id with `E_UNKNOWN_REVISION`/`revision.unknown`, and a stale row in the
    /// log list is exactly that case. `find_commit` deliberately keeps its
    /// `E_NOT_FOUND` for the object-level lanes, where the id came from a path we
    /// just resolved.
    fn parent_count(&self, id: Oid) -> Result<usize, GitError> {
        let hex = id.to_hex();
        self.repo
            .find_commit(domain_oid_to_git(id))
            .map(|commit| commit.parent_count())
            .map_err(|_| {
                GitError::new(crate::ports::E_UNKNOWN_REVISION, "revision.unknown")
                    .with_context(hex.clone())
            })
    }

    fn find_branch(&self, name: &str) -> Result<git2::Branch<'_>, GitError> {
        self.repo
            .find_branch(name, BranchType::Local)
            .map_err(|error| {
                if error.code() == ErrorCode::NotFound {
                    GitError::new(crate::ports::E_BRANCH_NOT_FOUND, "branch.not_found")
                        .with_context(name.to_string())
                } else {
                    mapped(
                        error,
                        crate::ports::E_BRANCH_LOOKUP_FAILED,
                        "branch.lookup_failed",
                    )
                }
            })
    }

    fn tag_ref_exists(&self, name: &str) -> bool {
        self.repo
            .find_reference(&format!("refs/tags/{name}"))
            .is_ok()
    }

    fn local_config(&self) -> Result<git2::Config, GitError> {
        // Only the repository's own config file is written: never the global or
        // system scope, so a repository can never widen the host's settings.
        let path = self.repo.commondir().join("config");
        git2::Config::open(&path).map_err(|error| {
            GitError::new(crate::ports::E_CONFIG_FAILED, "config.failed").with_context(format!(
                "{}: {}",
                path.display(),
                error.message()
            ))
        })
    }

    /// Index reloaded from disk: system-git fallbacks rewrite it mid-session, so
    /// a cached libgit2 index would not see newly written conflict stages.
    fn load_index(&self) -> Result<Index, GitError> {
        let mut index = self.repo.index().map_err(index_error)?;
        index.read(true).map_err(index_error)?;
        Ok(index)
    }

    fn refresh_index(&self) -> Result<(), GitError> {
        self.load_index().map(|_| ())
    }

    /// Unmerged index paths. Every write lane that can stop in the conflict
    /// state (2.10.2) answers "did this command create conflicts?" from this set,
    /// because an exit code cannot: git exits 1 for a conflict *and* 128 for a
    /// refusal, and a refusal can happen while an older conflict is still parked
    /// in the index. Comparing the path set before and after the spawn tells the
    /// two apart. A path is named by whichever stage entry exists — a
    /// deleted-by-us conflict has no "ours" half (measured `DU`). Index paths are
    /// bytes with `/` separators and are not always UTF-8, so the decode is lossy:
    /// the set is only ever compared against itself, and a name we cannot read
    /// still compares equal to itself.
    fn conflict_paths(&self) -> Result<HashSet<String>, GitError> {
        let index = self.load_index()?;
        let mut paths = HashSet::new();
        for conflict in index.conflicts().map_err(index_error)? {
            let conflict = conflict.map_err(index_error)?;
            let entry = conflict
                .our
                .as_ref()
                .or(conflict.their.as_ref())
                .or(conflict.ancestor.as_ref());
            if let Some(entry) = entry {
                paths.insert(String::from_utf8_lossy(&entry.path).into_owned());
            }
        }
        Ok(paths)
    }

    fn index_has_conflicts(&self) -> Result<bool, GitError> {
        Ok(!self.conflict_paths()?.is_empty())
    }

    /// Unmerged index paths keyed by the **index bytes**, each with the
    /// [`ConflictState`] its stage triple names.
    ///
    /// [`Self::conflict_paths`] cannot answer the question the removal lane asks.
    /// It returns a set of "is unmerged", and the two states that
    /// [`ConflictState::removal_policy`] allows (`DU`/`UD`) are the same answer to
    /// that question as the two it refuses (`UU`/`AA`) — a guard written against
    /// the set would delete a file whose conflict was about content, which is the
    /// one mistake this lane cannot take back. The stage *presence* triple is what
    /// decides, and this iterator already has all three halves in hand, so no
    /// second view of the index is needed.
    ///
    /// Byte keys rather than the lossy `String` keys next door, because this map is
    /// looked up with a path that came from the wire: `conflict_paths` decodes
    /// lossily and is only ever compared against itself, so two names that are
    /// undecodable in the same way collapse harmlessly there. Here a collision
    /// would resolve a conflict on a path the user did not name, so the lookup has
    /// to be exact. Index paths use `/` separators (documented on
    /// [`Self::conflict_paths`]), which is the separator [`RepoPath`] guarantees.
    fn unmerged_stage_states(&self) -> Result<HashMap<Vec<u8>, ConflictState>, GitError> {
        let index = self.load_index()?;
        let mut states = HashMap::new();
        for conflict in index.conflicts().map_err(index_error)? {
            let conflict = conflict.map_err(index_error)?;
            // The key is whichever half the index carries; a deleted side is absent,
            // and the three-way shape is what `from_stages` reads.
            let path = conflict
                .our
                .as_ref()
                .or(conflict.their.as_ref())
                .or(conflict.ancestor.as_ref())
                .map(|entry| entry.path.clone());
            let Some(path) = path else { continue };
            if let Some(state) = ConflictState::from_stages(
                conflict.ancestor.is_some(),
                conflict.our.is_some(),
                conflict.their.is_some(),
            ) {
                states.insert(path, state);
            }
            // `from_stages` answers `None` only for the no-stage shape, which this
            // iterator does not produce; skipping rather than defaulting keeps a
            // row this adapter cannot name from being treated as removable.
        }
        Ok(states)
    }

    fn index_conflict_count(&self) -> Result<usize, GitError> {
        Ok(self.conflict_paths()?.len())
    }

    /// Entries in `refs/stash` right now. A scoped `stash push` reports nothing on
    /// stdout (`-q`) and can exit 0 without writing an entry, so the count around
    /// the spawn is the only evidence that work was actually captured.
    fn stash_entry_count(&self) -> Result<usize, GitError> {
        // `%gd` only, so the row count is the entry count regardless of message
        // content (a stash message can contain anything, including newlines from
        // `-m`; the default message never does). No `--format` on the count line:
        // with no `refs/stash` at all `git stash list` prints nothing and exits 0.
        let outcome = self.git(&["stash", "list", "--format=%gd"])?;
        if !outcome.success {
            return Err(outcome.failure(crate::ports::E_STASH_FAILED, "stash.failed"));
        }
        Ok(outcome
            .stdout
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count())
    }

    /// Tip of `refs/stash` = the newest entry (2.14.1: the write lane returns the
    /// new stash commit so the caller can show it without re-reading the list).
    fn stash_tip(&self) -> Result<Oid, GitError> {
        let reference = self
            .repo
            .find_reference("refs/stash")
            .map_err(|error| mapped(error, crate::ports::E_STASH_FAILED, "stash.failed"))?;
        let target = reference.target().ok_or_else(|| {
            GitError::new(crate::ports::E_STASH_FAILED, "stash.failed")
                .with_context("refs/stash is symbolic")
        })?;
        Ok(git_oid_to_domain(target))
    }

    fn worktree_has_changes(&self, include_untracked: bool) -> Result<bool, GitError> {
        let mut options = git2::StatusOptions::new();
        options.include_untracked(include_untracked);
        options.include_ignored(false);
        let statuses = self
            .repo
            .statuses(Some(&mut options))
            .map_err(|error| mapped(error, crate::ports::E_STATUS_FAILED, "status.failed"))?;
        Ok(statuses.iter().any(|entry| !entry.status().is_empty()))
    }

    fn git(&self, args: &[&str]) -> Result<GitOutcome, GitError> {
        self.git_with_env(args, &[])
    }

    /// The argv for one of the verbs in
    /// [`crate::domain::hooks::HOOK_BEARING_VERBS`], with the 「运行 Git 提交钩子」 answer
    /// of this lane's [`HookPolicy`] applied — owned form.
    ///
    /// Every spawn of a hook-bearing verb goes through one of these two helpers rather
    /// than deciding for itself, because the previous state of this file was eleven sites
    /// that each had to remember, and nine of them did not. The option is prepended, never
    /// appended: a `-c` is a git *global* option and loses its meaning after the
    /// subcommand, which is the constraint recorded on
    /// [`crate::domain::argv::DISABLE_HOOKS_OPTION`].
    ///
    /// A verb measured to be outside the switch ([`crate::domain::hooks::HOOK_EXEMPT_VERBS`])
    /// must *not* use this helper: passing the option to `--abort` suggests it does
    /// something there, and it does not (out5 X2b).
    ///
    /// [`crate::domain::hooks::HOOK_BEARING_VERBS`]: crate::domain::hooks::HOOK_BEARING_VERBS
    fn policy_argv(&self, mut args: Vec<String>) -> Vec<String> {
        if let Some(option) = self.hooks.decision().suppression() {
            args.insert(0, option[1].to_string());
            args.insert(0, option[0].to_string());
        }
        args
    }

    /// [`Self::policy_argv`] for a site whose argv is a `&[&str]` literal or slice.
    fn policy_args<'a>(&self, args: &[&'a str]) -> Vec<&'a str> {
        match self.hooks.decision().suppression() {
            Some(option) => {
                let mut prefixed = vec![option[0], option[1]];
                prefixed.extend_from_slice(args);
                prefixed
            }
            None => args.to_vec(),
        }
    }

    /// Spawns a hook-bearing verb whose argv is already a slice.
    fn hooked_git(&self, args: &[&str]) -> Result<GitOutcome, GitError> {
        let argv = self.policy_args(args);
        self.git(&argv)
    }

    /// [`Self::hooked_git`] with environment overrides.
    fn hooked_git_with_env(
        &self,
        args: &[&str],
        envs: &[(&str, OsString)],
    ) -> Result<GitOutcome, GitError> {
        let argv = self.policy_args(args);
        self.git_with_env(&argv, envs)
    }

    fn git_with_env(
        &self,
        args: &[&str],
        envs: &[(&str, OsString)],
    ) -> Result<GitOutcome, GitError> {
        let owned: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
        self.run_git_process(&owned, envs, None)
    }

    /// System-git fallback lane (4.12.1): argument arrays only, no shell string,
    /// interactive prompts disabled, and never a console window on Windows.
    fn run_git_process(
        &self,
        args: &[String],
        envs: &[(&str, OsString)],
        stdin: Option<&[u8]>,
    ) -> Result<GitOutcome, GitError> {
        let mut command = Command::new("git");
        command.current_dir(&self.root).args(args);
        command.env("GIT_TERMINAL_PROMPT", "0");
        for (key, value) in envs {
            command.env(key, value);
        }
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        if stdin.is_some() {
            command.stdin(Stdio::piped());
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW: never flash a console window for a git child.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn().map_err(|error| {
            GitError::new(crate::ports::E_GIT_UNAVAILABLE, "error.git_not_found")
                .with_context(format!("git {}: {error}", args.join(" ")))
        })?;
        if let Some(data) = stdin {
            let mut pipe = child
                .stdin
                .take()
                .ok_or_else(|| GitError::io("git stdin unavailable"))?;
            pipe.write_all(data)
                .map_err(|error| GitError::io(format!("git stdin: {error}")))?;
            // Close stdin so git sees EOF before we wait for its exit status.
            drop(pipe);
        }
        let output = child
            .wait_with_output()
            .map_err(|error| GitError::io(format!("git wait: {error}")))?;
        Ok(GitOutcome {
            success: output.status.success(),
            // A signalled Unix child has no numeric code; -1 is outside git's
            // own exit range, so callers that branch on `code` treat it as
            // "some other failure" — which is exactly what it means here.
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).trim().to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            command: format!("git {}", args.join(" ")),
        })
    }

    /// Spawn used by the signing lane: same guarantees as
    /// [`Self::run_git_process`] (argument array, no shell, no console window,
    /// prompts disabled) plus a deadline, because the child this lane starts may
    /// never exit on its own — gpg asks for a passphrase through pinentry and an
    /// unanswered prompt hangs forever (DESIGN 2.13.1 requires the system gpg, so
    /// the prompt is unavoidable and cannot be silenced with
    /// `GIT_TERMINAL_PROMPT`, which only covers git's own terminal prompts).
    ///
    /// `timed_out` is reported rather than guessed: `domain::gpg` deliberately
    /// makes the caller supply it, because no output line distinguishes "the user
    /// never answered" from "gpg was still working"
    /// ([`crate::domain::gpg::SigningAttempt::timed_out`]).
    ///
    /// The pipes are drained on reader threads while the child runs. That is not
    /// defensive polish: gpg's status-fd and error output for an SSH-key or
    /// smartcard run is far larger than a pipe buffer, and collecting only after
    /// `wait` would deadlock against it — turning a slow key into a wedged commit
    /// and a killed child into a truncated diagnosis.
    fn run_git_process_with_deadline(
        &self,
        args: &[String],
        envs: &[(&str, OsString)],
        stdin: &[u8],
        budget: Duration,
    ) -> Result<(GitOutcome, bool), GitError> {
        let mut command = Command::new("git");
        command.current_dir(&self.root).args(args);
        command.env("GIT_TERMINAL_PROMPT", "0");
        for (key, value) in envs {
            command.env(key, value);
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW: never flash a console window for a git child.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn().map_err(|error| {
            GitError::new(crate::ports::E_GIT_UNAVAILABLE, "error.git_not_found")
                .with_context(format!("git {}: {error}", args.join(" ")))
        })?;
        // Pipes are taken before anything blocks: a writer that waits for the child
        // to read while the child waits for room to write is the deadlock this
        // shape exists to avoid.
        let stdin_pipe = child.stdin.take();
        let payload = stdin.to_vec();
        let stdin_writer = std::thread::spawn(move || {
            if let Some(mut handle) = stdin_pipe {
                // EPIPE means git decided it needs nothing (measured: it exits 128
                // for a bad `gpg.format` before reading stdin). The exit status
                // below is the authoritative report, so the error is not swallowed
                // silently — it is simply not this lane's signal.
                let _ = handle.write_all(&payload);
                let _ = handle.flush();
            }
        });
        let stdout_thread = drain_pipe(child.stdout.take());
        let stderr_thread = drain_pipe(child.stderr.take());
        let started = Instant::now();
        let mut timed_out = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if started.elapsed() >= budget {
                        // `kill` then `wait`: an unreaped child would keep the
                        // repository's locks and gpg-agent's temp files behind.
                        let _ = child.kill();
                        timed_out = true;
                        break child.wait().map_err(|error| {
                            GitError::io(format!("git wait after timeout: {error}"))
                        })?;
                    }
                    std::thread::sleep(DEADLINE_POLL_INTERVAL);
                }
                Err(error) => {
                    return Err(GitError::io(format!("git wait: {error}")));
                }
            }
        };
        let _ = stdin_writer.join();
        let stdout_raw = stdout_thread.join().unwrap_or_default();
        let stderr_raw = stderr_thread.join().unwrap_or_default();
        let outcome = GitOutcome {
            success: status.success(),
            code: status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&stdout_raw).trim().to_string(),
            stderr: String::from_utf8_lossy(&stderr_raw).trim().to_string(),
            command: format!("git {}", args.join(" ")),
        };
        Ok((outcome, timed_out))
    }

    /// Spawn used by the commit-hook lane: the same guarantees as
    /// [`Self::run_git_process`] (argument array, no shell string, no console window,
    /// git's own prompts disabled) plus the two things that lane needs and the plain
    /// spawn cannot provide.
    ///
    /// # A kill that reaches the hook's tree
    /// The child is started through [`crate::adapters::subprocess::bound`], so on
    /// Windows the timeout stops every process the hook spawned as well as the hook
    /// itself. That is not a refinement of [`Self::run_git_process_with_deadline`]'s
    /// `child.kill()`, it is the difference between a bound and a suggestion: a hook
    /// is a script, and the process wedged at minute five is normally one of *its*
    /// children sitting under a script that is itself in `waitpid`. Killing only the
    /// direct child leaves that grandchild holding `index.lock` and the worktree
    /// files it opened — so the app would report the hook as timed out and then
    /// refuse every later operation with the held-lock error, in this app and in the
    /// user's own terminal. The signing lane can live with `child.kill()` because
    /// `git commit-tree` is one process and its gpg is a helper that exits with it.
    ///
    /// # Readers, not `wait_with_output`
    /// The pipes are drained on reader threads while the child runs, for the reason
    /// recorded on [`Self::run_git_process_with_deadline`] and in a sharper form
    /// here: a hook is the one spawn in this lane whose output nobody bounds —
    /// `npm test`, a linter, a formatter writing its report to stderr all produce
    /// more than a pipe holds. Collecting after `wait` would then hang forever, and
    /// a timeout that cannot fire is exactly the freeze this deadline exists to end.
    ///
    /// # A closed stdin
    /// The child gets no stdin rather than the app's. A hook that reads standard
    /// input is written against a terminal, and this app has none: inheriting one
    /// would leave the hook parked on a read that nothing can ever answer, which the
    /// deadline would then report as a five-minute hang. EOF is the honest answer to
    /// "what did the user type", and it is what git's own callers see when there is
    /// no terminal (`DESIGN.md 4.10` fixes environment inheritance for hooks, which
    /// is about the environment).
    ///
    /// `budget` is remaining wall-clock time, so a caller with one bound across two
    /// attempts passes what the first attempt did not use. The deadline is reported,
    /// never inferred: an unanswered question inside a hook and a hook that is merely
    /// still working look identical from its output
    /// ([`crate::domain::gpg::SigningAttempt::timed_out`] is the same decision on the
    /// signing lane).
    fn run_bounded_git(
        &self,
        args: &[String],
        budget: Duration,
    ) -> Result<(GitOutcome, bool), GitError> {
        let mut command = Command::new("git");
        command.current_dir(&self.root).args(args);
        command.env("GIT_TERMINAL_PROMPT", "0");
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW: never flash a console window for a git child.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut bounded = crate::adapters::subprocess::bound(command).map_err(|error| {
            GitError::new(crate::ports::E_GIT_UNAVAILABLE, "error.git_not_found")
                .with_context(format!("git {}: {error}", args.join(" ")))
        })?;
        let stdout_thread = drain_pipe(bounded.child.stdout.take());
        let stderr_thread = drain_pipe(bounded.child.stderr.take());
        let started = Instant::now();
        let mut timed_out = false;
        let status = loop {
            match bounded.child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if started.elapsed() >= budget {
                        // Both facts are read *before* the kill because both describe
                        // the tree as it was while it ran: CPU says whether the hook was
                        // working or parked, and the tree-kill claim says whether the
                        // descendants really stopped. They go to the log rather than to
                        // the user's sentence, because neither has a copy this product
                        // may hang on them with: near-zero CPU is *also* what an
                        // unanswered prompt inside a hook looks like, and guessing
                        // "your hook is slow" would be guessing.
                        let cpu = bounded.cpu_time();
                        let tree_kill = bounded.tree_kill_guaranteed();
                        bounded.kill();
                        timed_out = true;
                        tracing::warn!(
                            target: "git_core::hook",
                            command = %format!("git {}", args.join(" ")),
                            budget_seconds = budget.as_secs(),
                            cpu_milliseconds = cpu.map(|value| value.as_millis() as u64),
                            tree_kill,
                            "hook did not finish within its deadline and its process tree was stopped"
                        );
                        break bounded.child.wait().map_err(|error| {
                            GitError::io(format!("git wait after hook timeout: {error}"))
                        })?;
                    }
                    std::thread::sleep(DEADLINE_POLL_INTERVAL);
                }
                Err(error) => {
                    return Err(GitError::io(format!("git wait: {error}")));
                }
            }
        };
        let stdout_raw = stdout_thread.join().unwrap_or_default();
        let stderr_raw = stderr_thread.join().unwrap_or_default();
        let outcome = GitOutcome {
            success: status.success(),
            // A terminated Unix child has no numeric code; -1 is outside git's own
            // exit range, the same convention [`Self::run_git_process`] uses.
            code: status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&stdout_raw).trim().to_string(),
            stderr: String::from_utf8_lossy(&stderr_raw).trim().to_string(),
            command: format!("git {}", args.join(" ")),
        };
        Ok((outcome, timed_out))
    }

    /// Write a **signed** commit object through the system-git lane and return its
    /// id, deliberately stopping short of moving HEAD (see
    /// [`Self::commit_paths`] for the full sequence).
    ///
    /// # Why `commit-tree` and not `git commit`
    /// `git commit` would redo the staging the write lane just finished — it
    /// commits the *whole* index, and the whole point of this lane is to commit a
    /// selected path set out of a partially staged index. `commit-tree` takes the
    /// tree, the parents and the message we already resolved and writes exactly
    /// one object, which is the same operation `Repository::commit` performs
    /// unsigned.
    ///
    /// # Measured bases (git 2.56.0.windows.2, isolated `GIT_CONFIG_GLOBAL`,
    /// `LC_ALL=C`, `.tmp/sgv2/`)
    /// - **`-S` is passed, and only `-S` is passed.** `commit-tree` ignores
    ///   `commit.gpgsign`: `-c commit.gpgsign=true commit-tree …` exited 0 and
    ///   printed a byte-identical oid to the unsigned run, so a repository that
    ///   sets that key still needs the explicit flag. And `--no-gpg-sign` is never
    ///   passed: `commit-tree` has no signing default to switch off (usage lists
    ///   only `-S[<keyid>]` and `--no-gpg-sign`), so passing it would be a no-op at
    ///   best and — because the *absence* of `-S` is already the honest "don't
    ///   sign" — a second, redundant way to say no. This lane decides by branch,
    ///   not by argument.
    /// - **`-F -` is byte-faithful for this lane's messages.** `--cleanup` does not
    ///   exist here (rc 129, `error: unknown option 'cleanup=verbatim'`), so the
    ///   question is what the plumbing path does by default. Measured: a message of
    ///   `"subject  \n\nbody line\n\n\n"` stored interior and trailing spaces and
    ///   trailing blank lines verbatim; `#`-comment lines were stored verbatim (no
    ///   `commit.cleanup` stripping in plumbing mode); UTF-8 survived intact; a
    ///   message without a trailing newline stayed without one. Leading blank lines
    ///   are also kept — which is *not* what `git commit` does, but it is what
    ///   `git2::commit` already does for the unsigned branch, so the two branches
    ///   agree. The panel rejects an empty or whitespace-only message upstream
    ///   (`domain::commit::CommitRequest`), so the one case where the difference
    ///   would matter cannot reach this call.
    /// - **Identity travels as environment, not as an argument.** `commit-tree` has
    ///   no author/committer flags. Setting `GIT_AUTHOR_*`/`GIT_COMMITTER_*` was
    ///   verified to produce exactly those two lines in the object, including the
    ///   name, the address and the date with its offset. This is what makes amend's
    ///   `keep_author`/`keep_committer` expressible: those two cases already resolved
    ///   to a replayed signature above, and replaying it here needs no extra
    ///   machinery.
    /// - **A refusal writes nothing.** With no usable secret key the child exits 1
    ///   with empty stdout and gpg's report on stderr, and the loose-object count
    ///   before/after is unchanged — so a refused signature cannot leave a dangling
    ///   commit behind. The caller relies on that: HEAD has not moved by the time
    ///   this returns `Err`, and it never will.
    ///
    /// # Key selection
    /// No `--local-user`/`-S<keyid>` is constructed here. `user.signingkey` (and,
    /// failing that, the user's default key) is git's own decision and this product
    /// treats that key as read-only ([`crate::domain::gpg::CONFIG_USER_SIGNINGKEY`]
    /// doc): picking a key for the user would mean guessing which of several keys
    /// "their" identity means, and a wrong guess signs with somebody else's key.
    fn signed_commit_oid(
        &self,
        tree: &Tree<'_>,
        parents: &[&Commit<'_>],
        message: &str,
        author: &git2::Signature<'_>,
        committer: &git2::Signature<'_>,
    ) -> Result<git2::Oid, GitError> {
        let mut args: Vec<String> = vec!["commit-tree".to_string(), tree.id().to_string()];
        // `-p` once per parent: the amend case replays every parent of the commit
        // being replaced (`git commit --amend` semantics), and a root commit gets
        // none — measured that a parent-less `commit-tree` object is created with a
        // `tree`/`author`/`committer` and no `parent` line, which is a root commit.
        for parent in parents {
            args.push("-p".to_string());
            args.push(parent.id().to_string());
        }
        args.push("-S".to_string());
        args.push("-F".to_string());
        args.push("-".to_string());

        let mut envs: Vec<(&'static str, OsString)> = Vec::with_capacity(6);
        push_identity_env(&mut envs, GIT_AUTHOR_ENV, author)?;
        push_identity_env(&mut envs, GIT_COMMITTER_ENV, committer)?;
        // Only for the diagnosis: `SignFailure::GpgNotFound` names the program the
        // user has to fix, and re-deriving it from git's `cannot spawn …` echo is
        // the parsing this project's error rules forbid.
        let gpg_program = self.signing_program();

        let (outcome, timed_out) =
            self.run_git_process_with_deadline(&args, &envs, message.as_bytes(), SIGNING_DEADLINE)?;
        if outcome.success && !outcome.stdout.is_empty() {
            return git2::Oid::from_str(&outcome.stdout).map_err(|error| {
                GitError::new(crate::ports::E_COMMIT_FAILED, "commit.failed")
                    .with_context(format!("commit-tree oid {:?}: {}", outcome.stdout, error))
            });
        }

        // No pre-emptive format check: `gpg.format=ssh` and `x509` are refused by
        // the spawn itself and `classify` already recognises both refusals from
        // measured text (`LINE_SSH_KEY_REQUIRED`, `LINE_FORMAT_INVALID`,
        // gpgsm's per-uid line). Guessing the format here would add a second,
        // weaker source of truth — and would be wrong, because ssh signing *does*
        // work when the user configures `user.signingkey`: git passes that key to
        // gpg itself, which is why this lane reads the format but never the key.
        let failure = crate::domain::gpg::classify(&crate::domain::gpg::SigningAttempt {
            exit_code: if outcome.code == 0 && outcome.stdout.is_empty() {
                // rc 0 with no oid is not a documented success; classify needs a
                // non-zero code to answer "why", and this *is* a failure, so the
                // generic git failure code is the honest one to report.
                1
            } else {
                outcome.code
            },
            stdout: Some(&outcome.stdout),
            stderr: &outcome.stderr,
            timed_out,
            gpg_program: gpg_program.as_deref(),
        });
        let detail = if outcome.stderr.is_empty() {
            outcome.stdout.clone()
        } else {
            outcome.stderr.clone()
        };
        let mut error = GitError::new(failure.code(), failure.message_key())
            .with_context(crate::domain::errorscan::clip(&detail));
        // DESIGN.md 2.10.4's 签名失败 row: the dialog's button comes from the cause,
        // which only this point knows. Attaching it here rather than letting the UI
        // branch on `code` keeps the rule in one place — a future second signing
        // surface (tagging, or the CLI lane's `commit.gpg_failed` path) gets the same
        // button without re-deriving it, and `CancelledByUser` correctly arrives with
        // no button at all instead of one that accuses a working config.
        if let Some(recovery) = failure.recovery() {
            error = error.with_recovery(recovery);
        }
        Err(error)
    }

    /// `gpg.program` as the user's own merged config has it (read-only: writing it
    /// would change which binary signs every future commit). `None` means git's
    /// default `gpg` on PATH, which is what [`SigningAttempt::gpg_program`] means by
    /// the same.
    fn signing_program(&self) -> Option<String> {
        self.config_value(crate::domain::gpg::CONFIG_GPG_PROGRAM)
    }

    /// Read one string key from the merged config, absent-or-unreadable becoming
    /// `None`. Signing consults config only to *describe* a failure; the lane must
    /// never fail a commit because a diagnostic read went wrong.
    fn config_value(&self, key: &str) -> Option<String> {
        self.repo
            .config()
            .ok()
            .and_then(|config| config.get_string(key).ok())
    }

    /// Conflict-exit-1 is a state, not a failure (2.10.2): the caller shows the
    /// banner and the app layer decides what comes next.
    fn succeed_or_conflict(
        &self,
        outcome: GitOutcome,
        code: &'static str,
        message_key: &'static str,
    ) -> Result<(), GitError> {
        if outcome.success || self.index_has_conflicts()? {
            Ok(())
        } else {
            Err(outcome.failure(code, message_key))
        }
    }

    /// Stricter sibling of `succeed_or_conflict`, for the commands where a
    /// refusal can arrive *while* conflicts are already parked in the index.
    ///
    /// Measured (git 2.56.0.windows.2, `stash apply`/`pop` re-run against an
    /// unmerged index): the child exits 128 with "path 'a.txt' is unmerged" /
    /// "could not write index" and changes nothing. `succeed_or_conflict` would
    /// call that a conflicted success, and the caller would then tell the user the
    /// stash was applied when it was not — for `pop` it would even drop or keep the
    /// entry on a false premise. So the conflict must be *new*: only paths this
    /// command added to the stage set count as evidence, which is what `before`
    /// (the conflict paths read before the spawn) makes decidable.
    fn succeed_if_new_conflicts(
        &self,
        outcome: GitOutcome,
        before: &HashSet<String>,
        code: &'static str,
        message_key: &'static str,
    ) -> Result<(), GitError> {
        if outcome.success {
            return Ok(());
        }
        let conflicts = self.conflict_paths()?;
        if conflicts.iter().any(|path| !before.contains(path)) {
            return Ok(());
        }
        // Classified off `outcome.stderr` and never off the built error's `context`:
        // `GitOutcome::context` prepends the command line to stderr's first line, and the
        // classifier's file shape is *suffix*-anchored with the path running to the start
        // of the line — a prefixed capture would yield "git stash pop: new.txt" as a path.
        // The classifier is gated on git's own companion line (`.tmp/r81v-stashpop.log`
        // KEY STRINGS) and answers `None` for every other stderr, so a future second
        // caller of this helper inherits a `None` rather than a borrowed verdict.
        let collision = crate::domain::stash::classify_restore_refusal(&outcome.stderr);
        let mut error = outcome.failure(code, message_key);
        if let Some(collision) = collision {
            error = error.with_restore_collision(collision);
        }
        Err(error)
    }

    fn rebase_step(&self, flag: &str) -> Result<(), GitError> {
        // GIT_EDITOR=true keeps `rebase --continue` from blocking on a message.
        let outcome =
            self.hooked_git_with_env(&["rebase", flag], &[("GIT_EDITOR", OsString::from("true"))])?;
        self.succeed_or_conflict(outcome, crate::ports::E_REBASE_FAILED, "rebase.failed")
    }

    /// Commits from `target` up to `head` in replay order (oldest first).
    fn ancestor_chain(
        &self,
        head: git2::Oid,
        target: git2::Oid,
        code: &'static str,
        message_key: &'static str,
    ) -> Result<Vec<git2::Oid>, GitError> {
        let mut walk = self
            .repo
            .revwalk()
            .map_err(|error| mapped(error, code, message_key))?;
        walk.push(head)
            .map_err(|error| mapped(error, code, message_key))?;
        walk.set_sorting(git2::Sort::TOPOLOGICAL)
            .map_err(|error| mapped(error, code, message_key))?;
        let mut chain = Vec::new();
        for next in walk {
            let id = next.map_err(|error| mapped(error, code, message_key))?;
            chain.push(id);
            if id == target {
                break;
            }
        }
        if chain.last() != Some(&target) {
            return Err(GitError::new(code, message_key)
                .with_context(format!("{target} is not an ancestor of HEAD")));
        }
        chain.reverse();
        Ok(chain)
    }

    /// Runs `git rebase -i` with our todo injected through a generated
    /// sequence-editor script; `message` swaps in a message-editor script for
    /// reword, otherwise `GIT_EDITOR=true` keeps the original messages.
    fn run_interactive_rebase(
        &self,
        upstream: RebaseStart,
        onto: Option<git2::Oid>,
        todo: &str,
        message: Option<&str>,
    ) -> Result<GitOutcome, GitError> {
        let workspace = TempWorkspace::new()?;
        let todo_path = workspace.write_file("rebase-todo", todo)?;
        let sequence_editor =
            workspace.write_script("sequence-editor.sh", SEQUENCE_EDITOR_SCRIPT)?;
        let mut envs: Vec<(&str, OsString)> = vec![
            ("GIT_SEQUENCE_EDITOR", editor_command(&sequence_editor)),
            ("AI_GIT_TODO", OsString::from(todo_path)),
        ];
        match message {
            Some(message) => {
                let message_path = workspace.write_file("reword-message", message)?;
                let message_editor =
                    workspace.write_script("message-editor.sh", MESSAGE_EDITOR_SCRIPT)?;
                envs.push(("GIT_EDITOR", editor_command(&message_editor)));
                envs.push(("AI_GIT_MSG", OsString::from(message_path)));
            }
            None => envs.push(("GIT_EDITOR", OsString::from("true"))),
        }
        let mut args: Vec<String> = vec!["rebase".to_string(), "-i".to_string()];
        if let Some(base) = onto {
            args.push("--onto".to_string());
            args.push(base.to_string());
        }
        match upstream {
            RebaseStart::Root => args.push("--root".to_string()),
            RebaseStart::Parent(oid) => args.push(oid.to_string()),
        }
        let args = self.policy_argv(args);
        self.run_git_process(&args, &envs, None)
    }

    /// Stages the request's paths into the index exactly as `git add` would
    /// (clean filters, symlinks, deletions) without writing the index yet.
    fn stage_request_paths(
        &self,
        index: &mut Index,
        workdir: &Path,
        paths: &[&RepoPath],
    ) -> Result<(), GitError> {
        for path in paths {
            let fs_path = worktree_path(workdir, path)?;
            match fs::symlink_metadata(&fs_path) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    let target = fs::read_link(&fs_path)
                        .map_err(|error| GitError::io(format!("{}: {error}", fs_path.display())))?;
                    let bytes = target.as_os_str().to_string_lossy();
                    let id = self.repo.blob(bytes.as_bytes()).map_err(commit_error)?;
                    let entry = index_entry(path.as_str(), SYMLINK_BLOB_MODE, id);
                    index.add(&entry).map_err(index_error)?;
                }
                Ok(metadata) if metadata.file_type().is_file() => {
                    // libgit2 applies clean filters here (autocrlf, LFS, custom
                    // drivers), so the committed blob matches `git add`.
                    index.add_path(Path::new(path.as_str())).map_err(|error| {
                        let message = error.message().to_string();
                        mapped(error, crate::ports::E_COMMIT_FAILED, "commit.failed")
                            .with_context(format!("stage {}: {message}", path.as_str()))
                    })?;
                }
                _ => {
                    let git_path = Path::new(path.as_str());
                    if index.get_path(git_path, 0).is_some() {
                        index.remove_path(git_path).map_err(index_error)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Resolves the hooks directory the way git does (`core.hooksPath` wins
    /// over `.git/hooks`), so a custom hook path is not silently ignored.
    fn hooks_dir(&self) -> Result<PathBuf, GitError> {
        let outcome = self.git(&["rev-parse", "--git-path", "hooks"])?;
        if !outcome.success {
            return Err(outcome.failure(crate::ports::E_CONFIG_FAILED, "config.failed"));
        }
        let path = PathBuf::from(outcome.stdout.trim());
        Ok(if path.is_absolute() {
            path
        } else {
            self.root.join(path)
        })
    }

    fn has_commit_hooks(&self) -> Result<bool, GitError> {
        let dir = self.hooks_dir()?;
        Ok(["pre-commit", "commit-msg", "post-commit"]
            .iter()
            .any(|hook| dir.join(hook).is_file()))
    }

    fn commit_message_path(&self) -> Result<PathBuf, GitError> {
        // Same location git uses, so hooks that resolve `.git/COMMIT_EDITMSG`
        // relative to $GIT_DIR behave identically.
        Ok(self.repo.path().join("COMMIT_EDITMSG"))
    }

    fn run_commit_hook(&self, hook: &str, arg: Option<&Path>) -> Result<(), GitError> {
        // `git hook run` arrived in Git 2.36; older installations fall back to
        // executing the hook through git's own shell (an `!` alias), which
        // keeps shebang handling identical without a private shell layer.
        //
        // The two attempts share one [`HOOK_DEADLINE`] rather than each getting a
        // fresh one, because the bound the spec fixes is on how long *the hook* may
        // run, not on how long one of our spellings of it may run. A git old enough to
        // lack `git hook run` fails on the first attempt in milliseconds, so the
        // fallback keeps essentially the whole budget; a hook slow enough to consume it
        // never reaches the fallback at all.
        let started = Instant::now();
        let mut args: Vec<String> = vec!["hook".into(), "run".into(), hook.into()];
        if let Some(path) = arg {
            args.push("--".into());
            args.push(path.to_string_lossy().to_string());
        }
        let (outcome, timed_out) = self.run_bounded_git(&args, HOOK_DEADLINE)?;
        if timed_out {
            return Err(hook_timeout_error(&args, &outcome));
        }
        if outcome.success {
            return Ok(());
        }
        let unsupported = outcome.stderr.contains("not a git command")
            || outcome.stderr.contains("unknown subcommand")
            || outcome.stderr.contains("usage: git hook");
        if !unsupported {
            return Err(outcome.failure(crate::ports::E_HOOK_FAILED, "commit.hook_failed"));
        }
        let script = self.hooks_dir()?.join(hook);
        if !script.is_file() {
            return Ok(());
        }
        // The fallback gets what the first attempt did not use, and the deadline is
        // tested *before* the spawn. The threshold is not a round number chosen here:
        // below one [`DEADLINE_POLL_INTERVAL`] the wait loop cannot observe a live child
        // at all — its first `try_wait` already finds the budget spent — so spawning
        // there would kill a hook on the term it was started, and report it as a hook
        // that "ran too long and was stopped", which is a sentence about a child this
        // app never let run.
        //
        // An exhausted deadline is reported as the refusal it actually is: the first
        // attempt did exit non-zero, and its output — the only output this hook produced
        // — is what the details panel shows. Not as a timeout, because in this branch
        // nothing was stopped, and the timeout copy's whole point is that stopping is
        // what protected the repository. Reaching this line requires the first attempt to
        // have spent five minutes and still matched the "unsupported" sniff above, which a
        // git too old for `hook run` does in milliseconds — but a hook whose own output
        // happens to contain one of those three strings does reach it, and that hook has
        // already had its five minutes. A guard must not invent a diagnosis for either.
        let remaining = HOOK_DEADLINE.saturating_sub(started.elapsed());
        if remaining < DEADLINE_POLL_INTERVAL {
            let first = outcome.context();
            return Err(
                GitError::new(crate::ports::E_HOOK_FAILED, "commit.hook_failed").with_context(
                    format!(
                        "{first}; hook fallback skipped, {}s of the {}s hook deadline already used",
                        started.elapsed().as_secs(),
                        HOOK_DEADLINE.as_secs()
                    ),
                ),
            );
        }
        let mut fallback: Vec<String> = vec![
            "-c".into(),
            "alias.ai-git-hook=!f() { sh \"$@\"; }; f".into(),
            "ai-git-hook".into(),
            script.to_string_lossy().to_string(),
        ];
        if let Some(path) = arg {
            fallback.push(path.to_string_lossy().to_string());
        }
        let (outcome, timed_out) = self.run_bounded_git(&fallback, remaining)?;
        if timed_out {
            return Err(hook_timeout_error(&fallback, &outcome));
        }
        if outcome.success {
            Ok(())
        } else {
            Err(outcome.failure(crate::ports::E_HOOK_FAILED, "commit.hook_failed"))
        }
    }

    /// Map a failed `git apply` to a stable code, preferring the classifier.
    ///
    /// `apply` is the only command in this lane that can be blocked by an unrelated
    /// repository state (an index lock, an unmerged path), and those have their own
    /// copy — reporting "cannot revert cleanly" for a lock tells the user to do
    /// something that will not help. An index lock additionally proves the cached index
    /// is stale, so it is reloaded before the error leaves; that reload is best-effort
    /// because it must not replace the user's diagnosis with an I/O error.
    fn apply_refusal(&self, outcome: GitOutcome, context: &str) -> GitError {
        self.spawn_refusal(
            outcome,
            context,
            crate::ports::E_REVERT_FAILED,
            "revert.failed",
        )
    }

    /// [`Self::apply_refusal`] with the lane's own fallback pair.
    ///
    /// The classifier answers "what repository condition blocked this spawn", which is
    /// lane-independent; the fallback answers "which operation did the user ask for",
    /// and that is exactly what differs per lane. Sharing the first half and
    /// parameterising the second is what keeps a drop from reporting `revert.failed`.
    fn spawn_refusal(
        &self,
        outcome: GitOutcome,
        context: &str,
        fallback_code: &'static str,
        fallback_key: &'static str,
    ) -> GitError {
        let description = outcome.context();
        let diagnosis = errorscan::classify(
            &GitFailure::new(outcome.code, outcome.stderr.as_bytes())
                .with_stdout(outcome.stdout.as_bytes()),
        );
        if diagnosis == errorscan::Diagnosis::IndexLock {
            let _ = self.refresh_index();
        }
        if !matches!(diagnosis, errorscan::Diagnosis::Unknown { .. }) {
            return GitError::new(diagnosis.error_code(), diagnosis.message_key())
                .with_context(description)
                .with_recovery(diagnosis.recovery());
        }
        GitError::new(fallback_code, fallback_key).with_context(format!("{context}: {description}"))
    }

    /// Ask git whether this reversal is resolvable by its 3-way merge, and return the
    /// two scratch indexes that question leaves behind — see [`MergeProbe`].
    ///
    /// Answers the question [`revert::gate_argv`]'s rc=1 raises but cannot answer: "is
    /// the content gone, or merely edited elsewhere?" See [`revert::merge_check_argv`]
    /// for the measurement that makes a *scratch* index the only safe place to ask —
    /// the same argv against the real index writes `<<<<<<<` markers into the user's
    /// files on the conflicting shape.
    ///
    /// Returns `None` for every reason the check cannot run, including a repository
    /// without an index file yet: the caller already holds a well-classified refusal
    /// from the plain gate, and "replace a refusal we understand with an I/O error we
    /// invented" is a strictly worse diagnosis. `Err` is therefore only the copy
    /// failing, which is a real disk problem the user must hear about.
    fn probe_merge(
        &self,
        workspace: &TempWorkspace,
        patch_file: &TempFile,
    ) -> Result<Option<MergeProbe>, GitError> {
        let index_path = match self.repo.index().ok().and_then(|index| {
            index.path().map(|path| {
                if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    // `GIT_INDEX_FILE` is resolved against the child's cwd, which is
                    // `self.root` for every spawn of this adapter
                    // (`run_git_process`), so a relative path names the same file
                    // either way. Made absolute because it is also reported in errors.
                    self.root.join(path)
                }
            })
        }) {
            Some(path) => path,
            None => return Ok(None),
        };
        // A repository with no index file yet (`git init`, nothing staged) has nothing
        // to merge *into*, so it answers like an unopenable one instead of inventing an
        // I/O failure.
        if !index_path.is_file() {
            return Ok(None);
        }
        // Copied rather than referenced: `--cached` would otherwise edit the file the
        // UI is reading, and a crash between the copy and its use must not be able to
        // leave the real index half-merged. Two copies, because the scratch run edits
        // the one it is given and the untouched one is the rollback target.
        let pristine = workspace.reserve("index.pristine");
        let preview = workspace.reserve("index.preview");
        let from = |target: &TempFile| -> Result<(), GitError> {
            fs::copy(&index_path, std::path::Path::new(&target.argv))
                .map_err(|error| GitError::io(format!("{}: {error}", index_path.display())))
                .map(|_| ())
        };
        from(&pristine)?;
        from(&preview)?;
        let envs = [(revert::INDEX_FILE_ENV, OsString::from(&preview.argv))];
        let outcome =
            self.run_git_process(&revert::merge_check_argv(&patch_file.argv), &envs, None)?;
        // rc=0 is `Applied patch to '<path>' cleanly.`; rc=1 is a conflict (`U
        // <path>`). Any other code — 128 for a patch git cannot parse or an unusable
        // `GIT_INDEX_FILE` — is "not mergeable", so the caller reports the plain
        // gate's answer, which is the diagnosis the user can act on.
        Ok(outcome.success.then_some(MergeProbe { pristine, preview }))
    }

    /// Refuse a reversal that would **resurrect a file the user deleted**.
    ///
    /// Every other hazard the merge branch could hit is self-protecting — measured on
    /// the very argv the branch runs, `git apply --reverse --index --binary --3way`:
    /// - an uncommitted *edit* on a touched path: rc=1 `does not match index`, nothing
    ///   written (`.tmp/r41-consistencyprobe/cons.sh` Q1b, `mergeable.sh` F6);
    /// - an *untracked* file sitting where the reversal wants to create one: rc=1
    ///   `cannot read the current contents of '<path>'`, nothing written (`guard2.sh`
    ///   U2) — git reads the work tree for a create and refuses rather than clobber it;
    /// - a path that is a *directory* on disk: rc=1 `does not match index` (`guard2.sh`
    ///   U5).
    ///   The one shape git does **not** refuse is a path that is in the index but deleted
    ///   from the work tree while the reversal still produces content for it: there the
    ///   3-way merge answers **rc=0** `Applied patch to 'f.txt' cleanly.`, writes the file
    ///   back and stages it (`cons.sh` Q1c, `mergeable.sh` F5). Content-wise nothing is
    ///   lost, but a click that means "undo this commit on this file" must not quietly
    ///   cancel a deletion the user made for their own reasons — and a *successful*
    ///   resurrect can't be caught by the rollback (which only runs on failure). So this
    ///   is checked before the apply, and only this.
    ///
    /// The discriminator is the **current** (pristine) index, which is what separates a
    /// hazard from the two legitimate shapes that also leave a path absent from disk:
    /// a reversal that *creates* a file has no pristine entry for it (`dirs2.sh` case 3)
    /// and one that *deletes* a file has no preview entry (`dirs2.sh` case 4/6, the
    /// latter starting from an already-deleted file — a staged deletion, correctly
    /// allowed). Refusing is limited to `pristine ∧ preview ∧ ¬present`.
    ///
    /// Paths come from the touch-set ([`Self::index_stage0_map`] diff), never from the
    /// selection, so a directory the user clicked (`expand_selection` keeps it) and any
    /// file whose reversal is a no-op are absent by construction and are not checked.
    fn refuse_resurrection(
        &self,
        pristine: &BTreeMap<String, String>,
        preview: &BTreeMap<String, String>,
        touched: &[String],
    ) -> Result<(), GitError> {
        let resurrected = touched
            .iter()
            .filter(|path| preview.contains_key(path.as_str()))
            .find(|path| {
                pristine.contains_key(path.as_str())
                    && !RepoPath::new(path.as_str()).ok().is_some_and(|path| {
                        worktree_path(&self.root, &path).is_ok_and(|fs| fs.exists())
                    })
            });
        match resurrected {
            None => Ok(()),
            Some(path) => Err(
                GitError::new(crate::ports::E_REVERT_FAILED, "revert.failed")
                    .with_context(format!("worktree deleted {path}")),
            ),
        }
    }

    /// `path -> stage-0 blob oid` of an index file at an arbitrary path.
    ///
    /// Reads a scratch index (`GIT_INDEX_FILE` copies) the same way [`Self::staged_state`]
    /// reads the live one, but unscoped: the touch-set is *whichever* paths differ between
    /// the two scratch runs, and scoping to the selection would hide a path git decides to
    /// write anyway. Only stage 0 counts (a stage 1/2/3 entry is a conflict, which the
    /// mergeability check has already refused before this is called) — the same rule
    /// [`crate::adapters::cli::parse_ls_files_s_z`] applies for the same reason.
    fn index_stage0_map(
        &self,
        index_file: &TempFile,
    ) -> Result<BTreeMap<String, String>, GitError> {
        let index = Index::open(Path::new(&index_file.argv))
            .map_err(|error| GitError::io(format!("{}: {error}", index_file.argv)))?;
        let mut map = BTreeMap::new();
        for entry in index.iter() {
            // git stores the stage in `flags`, bits 12–13 (`GIT_INDEX_ENTRY_STAGESHIFT`
            // = 12 in `git2/include/git2/index.h`); everything but stage 0 is a conflict
            // side, not a content entry.
            if (entry.flags >> 12) & 0x3 != 0 {
                continue;
            }
            let path = String::from_utf8_lossy(&entry.path).replace('\\', "/");
            map.insert(path, entry.id.to_string());
        }
        Ok(map)
    }

    /// Every path the merge apply is about to write, as `git` sees it.
    ///
    /// `git apply` has no `--name-only` (measured rc=129 `unknown option`) and takes no
    /// pathspec, and reading the patch to list files ourselves would be a second diff
    /// parser to keep in sync. The two scratch indexes are git's own answer: the pristine
    /// and preview differ on exactly the paths the reversal changes (`dirs2.sh` rows
    /// 1–4), and — measured in `guard2.sh` U4 — the preview's stage-0 oids equal the ones
    /// the real `--index --3way` produces, file for file, even in the conflict case. So
    /// this diff is simultaneously the snapshot scope, the guard scope, and the
    /// post-apply oracle, with no parsing and no extra spawn.
    fn touched_paths(
        pristine: &BTreeMap<String, String>,
        preview: &BTreeMap<String, String>,
    ) -> Vec<String> {
        preview
            .iter()
            .filter(|(path, oid)| {
                pristine.get(path.as_str()).map(String::as_str) != Some(oid.as_str())
            })
            .map(|(path, _)| path.clone())
            .chain(
                pristine
                    .iter()
                    .filter(|(path, _)| !preview.contains_key(path.as_str()))
                    .map(|(path, _)| path.clone()),
            )
            .collect()
    }

    /// Byte-for-byte copies of the touched files as they are right now, for
    /// [`Self::unwind_merge`].
    ///
    /// Copied into the caller's [`TempWorkspace`] (dropped with the call) rather than the
    /// shared temp root so nothing outlives a crash between here and the rollback, and on
    /// disk rather than in memory because "the paths this patch touches" includes
    /// multi-hundred-megabyte binaries on real repositories. A path that does not exist
    /// yet (a create the reversal will make) gets no backup file; the rollback removes it
    /// if the apply wrote one before failing.
    fn snapshot_worktree(
        &self,
        workspace: &TempWorkspace,
        touched: &[String],
    ) -> Result<Vec<WorktreeSnapshot>, GitError> {
        let mut snapshots = Vec::with_capacity(touched.len());
        for path in touched {
            let repo_path =
                RepoPath::new(path.clone()).map_err(|_| GitError::invalid_path(path.as_str()))?;
            let fs_path = worktree_path(&self.root, &repo_path)?;
            if !fs_path.exists() {
                snapshots.push(WorktreeSnapshot {
                    path: fs_path,
                    backup: None,
                    permissions: None,
                });
                continue;
            }
            // Two hex digits per byte of the repo-relative path keeps names unique
            // without depending on the repository's own characters being legal in a file
            // name — the paths here are the user's, verbatim.
            let backup = workspace.reserve(&format!(
                "wt-{}",
                path.bytes()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
            ));
            let permissions = fs::metadata(&fs_path)
                .map_err(|error| GitError::io(format!("{}: {error}", fs_path.display())))?
                .permissions();
            fs::copy(&fs_path, Path::new(&backup.argv))
                .map_err(|error| GitError::io(format!("{}: {error}", fs_path.display())))?;
            snapshots.push(WorktreeSnapshot {
                path: fs_path,
                backup: Some(backup),
                permissions: Some(permissions),
            });
        }
        Ok(snapshots)
    }

    /// Put the repository back exactly as it was before a failed merge apply.
    ///
    /// The 3-way apply is the only spawn in this lane that is *expected* to be able to
    /// write something and then fail — the conflict case is a refusal, not a crash —
    /// and a subset revert parks no `REVERT_HEAD`, so there is no `--abort` to lean on
    /// (`.tmp/r41-3wayprobe/scratch.sh`: markers in the file plus `UU` in the index).
    /// Two half-merges are worse than one refusal, so the index is restored from the
    /// pristine copy the mergeability check was run against and each work-tree file from
    /// its own snapshot (a path that had no snapshot — a create — is removed if the
    /// apply left one behind). Both are unconditional rather than "only if it looks
    /// touched": a restore that no-ops is free, and a conditional one is a bet about
    /// which paths git reached before it failed.
    ///
    /// Failures here are reported, not swallowed: the caller is already returning a
    /// refusal, and "could not revert, and could not put it back" is the one message
    /// the user must see verbatim.
    fn unwind_merge(
        &self,
        pristine: &TempFile,
        snapshots: &[WorktreeSnapshot],
        problem: &mut Vec<String>,
    ) {
        if let Err(error) = self.restore_index_from(pristine) {
            problem.push(format!("index: {error:?}"));
        }
        for snap in snapshots {
            let outcome = match (&snap.backup, &snap.permissions) {
                (Some(backup), Some(permissions)) => fs::copy(&backup.argv, &snap.path)
                    .and_then(|_| fs::set_permissions(&snap.path, permissions.clone()))
                    .map(|_| ()),
                (None, None) => match fs::remove_file(&snap.path) {
                    // A create that never landed leaves nothing to remove.
                    Ok(()) => Ok(()),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(error) => Err(error),
                },
                // Unreachable: the two fields are always both-None or both-Some.
                _ => Ok(()),
            };
            if let Err(error) = outcome {
                problem.push(format!("{}: {error}", snap.path.display()));
            }
        }
    }

    /// Overwrite the real index with a previously taken copy and reload the cached one.
    fn restore_index_from(&self, copy: &TempFile) -> Result<(), GitError> {
        let index_path = self
            .repo
            .index()
            .ok()
            .and_then(|index| index.path().map(|path| path.to_path_buf()))
            .ok_or_else(|| GitError::io("repository has no index path"))?;
        let index_path = if index_path.is_absolute() {
            index_path
        } else {
            self.root.join(index_path)
        };
        fs::copy(Path::new(&copy.argv), &index_path)
            .map_err(|error| GitError::io(format!("{}: {error}", index_path.display())))?;
        self.refresh_index()
    }

    /// The error returned when a successful merge apply disagrees with the preview.
    ///
    /// [`Self::probe_merge`] proved the reversal mergeable against the pristine index, and
    /// `guard2.sh` U4 measured the real `--index --3way` landing the *same* stage-0 oids
    /// as that preview. Any difference means the repository changed between the two
    /// spawns — a concurrent `git add`, a checkout, a background indexer — which the
    /// atomic revert cannot honour. This is not a user error, so it is not a classified
    /// git refusal; it is an I/O-shaped failure carrying the diverging paths as context,
    /// reported after [`Self::unwind_merge`] has put the repository back.
    fn merge_divergence(
        &self,
        preview: &BTreeMap<String, String>,
        touched: &[String],
    ) -> Result<(), GitError> {
        let live = self.load_index()?;
        let mut live_map: BTreeMap<String, String> = BTreeMap::new();
        for entry in live.iter() {
            if (entry.flags >> 12) & 0x3 != 0 {
                continue;
            }
            let path = String::from_utf8_lossy(&entry.path).replace('\\', "/");
            live_map.insert(path, entry.id.to_string());
        }
        let diverged: Vec<&String> = touched
            .iter()
            .filter(|path| {
                let want = preview.get(path.as_str());
                let got = live_map.get(path.as_str());
                want != got
            })
            .collect();
        if diverged.is_empty() {
            return Ok(());
        }
        Err(GitError::io(format!(
            "repository changed during revert of {} path(s): {}",
            diverged.len(),
            diverged
                .iter()
                .map(|path| path.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )))
    }

    /// `path -> staged blob oid` for `paths`, read straight from the index.
    ///
    /// This pair of reads is the "did the reversal actually do anything?" oracle, and
    /// it has to be git's own answer rather than a cached status: `apply --index`
    /// rewrites `.git/index` behind libgit2's back, and the difference decides whether
    /// the caller is told "reverted, staged" or "nothing changed" — a wrong `Ok` here
    /// means an empty commit or a phantom revert.
    ///
    /// Not `git diff --cached --quiet -- <paths>`, whose exit code is measured
    /// (probe21 D1–D5, probe22 E1/E2): rc 0 for a clean index on those paths (D1), rc 1
    /// once a path is staged (D2, E1 `after_apply`), rc 0 when only *other* paths are
    /// staged (D3, E1 `other_path`), rc 0 for an unstaged-only work-tree edit (D4: the
    /// work-tree lane returns 1 where `--cached` returns 0), and rc 0 — never 128 — for
    /// a pathspec that matches nothing (D5). Scoping to the reverted paths already
    /// answers the "only our lane" half, but a single 0/1 cannot separate "this
    /// reversal staged something" from "the user had staged this before clicking",
    /// which is the false positive that produces an empty commit. Comparing blob ids
    /// either side of the apply separates them.
    ///
    /// Also not `GitRead::status`: the write lane holds no read adapter, and a status
    /// snapshot taken before the apply would answer the wrong question. Two full index
    /// loads per subset revert is the honest cost of never guessing about a write the
    /// user cannot undo cheaply; the lane is a deliberate click, not a keystroke path
    /// (the 20–40 ms index read measured during the M8 status-budget work is invisible
    /// here).
    fn staged_state(&self, paths: &[RepoPath]) -> Result<BTreeSet<(String, String)>, GitError> {
        let index = self.load_index()?;
        let wanted = paths
            .iter()
            .map(|path| path.display().to_string())
            .collect::<BTreeSet<_>>();
        let mut state = BTreeSet::new();
        for entry in index.iter() {
            let path = String::from_utf8_lossy(&entry.path).replace('\\', "/");
            if wanted.contains(&path) {
                state.insert((path, entry.id.to_string()));
            }
        }
        Ok(state)
    }

    /// The uncommitted state [`crate::domain::history::rewrite_refusal`] decides on,
    /// measured live — the input half of the drop/reword pre-flight.
    ///
    /// The dirty flags are `git diff --cached --quiet` / `git diff --quiet`, branch on
    /// `code == 1` (probe101 CASE A/B: both oracles answer correctly on an *unborn* HEAD —
    /// rc 0 with nothing staged, rc 1 with `A  a.txt` — while `git diff --name-only HEAD`
    /// dies rc 128 there, which is why neither spawn names HEAD). Untracked files
    /// deliberately do **not** set a flag: probe100 CASE B measured `rebase -i` succeeding
    /// with `?? junk.txt` present, so a status listing is never consulted here.
    ///
    /// Conflicts come from the index itself (`index_conflict_count`), not from the diffs:
    /// probe100 CASE F measured a conflicted index tripping *both* diff oracles, and only
    /// the stage entries can name the state the refusal copy needs. The live-operation
    /// flag is the same five `.git` markers [`GitWrite::continue_operation`] dispatches on —
    /// that set is the definition of "a sequencer owns HEAD", and probe102 CASE B is the
    /// measured cost of missing one of them (a clean-index `edit` stop where
    /// `commit --amend` exits 0 and rewrites the *other* operation's commit).
    ///
    /// Any exit code outside `{0, 1}` is propagated as an error rather than read as
    /// clean-or-dirty: 128 (`bad revision`, `unable to read .git/index`) says nothing
    /// about either flag, and guessing from it is the coin flip the pre-flight exists to
    /// remove.
    fn rewrite_state(&self) -> Result<RewriteState, GitError> {
        let staged = self.git(&["diff", "--cached", "--quiet"])?;
        if !matches!(staged.code, 0 | 1) {
            return Err(staged.failure(crate::ports::E_STATUS_FAILED, "status.failed"));
        }
        let unstaged = self.git(&["diff", "--quiet"])?;
        if !matches!(unstaged.code, 0 | 1) {
            return Err(unstaged.failure(crate::ports::E_STATUS_FAILED, "status.failed"));
        }
        let git_dir = self.repo.path();
        let operation_live = git_dir.join("rebase-merge").exists()
            || git_dir.join("rebase-apply").exists()
            || git_dir.join("MERGE_HEAD").exists()
            || git_dir.join("CHERRY_PICK_HEAD").exists()
            || git_dir.join("REVERT_HEAD").exists();
        Ok(RewriteState::replay(
            staged.code == 1,
            unstaged.code == 1,
            self.index_conflict_count()? > 0,
            operation_live,
        ))
    }

    /// A pre-flight refusal as the [`GitError`] the failure dialog consumes.
    ///
    /// Code and key come verbatim from [`RewriteRefusal`] (that enum's docs own the
    /// taxonomy: history-shaped refusals carry `E_DROP_FAILED`, the dirty pair
    /// `E_CHECKOUT_BLOCKED`, conflicts `E_UNMERGED_FILES`, a live sequencer reuses the
    /// classifier's own `E_OPERATION_IN_PROGRESS`/`error.operation_in_progress` because
    /// that is the pair the dialog already pairs with 继续/中止). The recovery button
    /// mirrors `errorscan::Diagnosis::recovery` for the same underlying states —
    /// `OpenOperationStatus` for a live sequencer, `OpenConflictResolution` for an
    /// unmerged index — so a pre-flight refusal offers the same click git's own refusal
    /// would, and the history-shaped ones carry no recovery because no single click
    /// fixes "this commit is not in history".
    fn rewrite_refusal_error(refusal: RewriteRefusal) -> GitError {
        let error = GitError::new(refusal.error_code(), refusal.message_key());
        match refusal {
            RewriteRefusal::OperationInProgress => {
                error.with_recovery(errorscan::Recovery::OpenOperationStatus)
            }
            RewriteRefusal::Conflicts => {
                error.with_recovery(errorscan::Recovery::OpenConflictResolution)
            }
            _ => error,
        }
    }

    /// libgit2's parent count narrowed to the domain's fact width.
    ///
    /// [`ChainEntry::parent_count`] is a `u8` because the domain asks it exactly two
    /// questions — `== 0` (root) and `> 1` (merge) — and one byte keeps the chain `Copy`
    /// and cheap in a pre-flight that walks it per rewrite. Saturating at the type's own
    /// maximum preserves both answers for *every* `usize` (`u8::MAX > 1`), so an octopus
    /// commit still classifies as a merge instead of wrapping into a fake root; clamping
    /// to any smaller value would be a magic number with nothing behind it.
    fn parent_fact(count: usize) -> u8 {
        u8::try_from(count).unwrap_or(u8::MAX)
    }

    /// The replay chain [`crate::domain::history::rewrite_refusal`] decides on: the
    /// commits a rewrite would actually touch, oldest first, target flagged.
    ///
    /// Only *above-and-including* the target counts. A merge **below** the base is not
    /// replayed and must not refuse the operation — the history.rs module doc forbids
    /// blocking drops git performs fine — while a merge at or above it is flattened into
    /// a pick or destroyed by `--rebase-merges` (probe94 CASE H/I), so the parent counts
    /// are read per commit here rather than from a whole-branch walk.
    ///
    /// `head == target` yields the single-entry chain: the HeadAmend/reset lanes rewrite
    /// exactly one commit, and the entry's `parent_count` is what still lets
    /// [`RewriteRefusal::OnlyCommit`] catch the repo's-only-commit drop and
    /// [`RewriteRefusal::MergeInChain`] catch a merge tip (a `reset --hard` onto a merge's
    /// first parent would silently drop the merged branch — the drop lanes refuse it and
    /// say so instead of asking the user to rediscover it from `git log`).
    ///
    /// Takes the chain [`Self::ancestor_chain`] already resolved instead of walking
    /// again: every lane that asks this question also feeds the same oid list to
    /// `rewrite_todo`, and a second `revwalk` would re-read every object in the range
    /// a second time just to ask the same reachability question twice.
    fn replay_chain(
        &self,
        raw: &[git2::Oid],
        target: git2::Oid,
        code: &'static str,
        message_key: &'static str,
    ) -> Result<Vec<ChainEntry>, GitError> {
        raw.iter()
            .map(|id| {
                let commit = self
                    .repo
                    .find_commit(*id)
                    .map_err(|error| mapped(error, code, message_key))?;
                Ok(ChainEntry {
                    parent_count: Self::parent_fact(commit.parent_count()),
                    is_target: *id == target,
                })
            })
            .collect()
    }

    /// Whether an interactive rebase sequencer owns the repository right now.
    ///
    /// Only the two rebase markers, not the five of [`Self::rewrite_state`]: this asks
    /// "is *our* `rebase -i` parked", and a merge/cherry-pick marker here would mean
    /// something else was live when the pre-flight said clean — which cannot happen,
    /// and reading all five would paper that over instead of surfacing it.
    fn rebase_parked(&self) -> bool {
        let git_dir = self.repo.path();
        git_dir.join("rebase-merge").exists() || git_dir.join("rebase-apply").exists()
    }

    /// Abort, reload, and report a failed Drop Selected Changes sequence.
    ///
    /// `rebase --abort` is best-effort and first because probe99 measured it
    /// restorative at every reachable failure (CASE A: gpg refusal at `--continue`,
    /// then `abort rc=0` and `log=[c3 c2 c1 ]`; CASE B3: hook refusal at the stop) —
    /// and when the rebase never started (a refusal at `rebase -i` itself) it just
    /// fails again with nothing to undo, which is why its own result is discarded: the
    /// caller's error must describe the *user's* failed operation, not this cleanup.
    /// The index reload follows for the same reason it follows `apply --index`
    /// everywhere else — the spawn rewrote `.git/index` behind libgit2's back — and
    /// its own failure is likewise swallowed rather than replacing the diagnosis the
    /// user needs (the caller's next status read will surface a broken index on its
    /// own). The reported pair is `E_DROP_PARTIAL_FAILED`/`drop.partial_failed`, whose
    /// contract is exactly "the sequence was aborted and the repository restored".
    fn drop_rebase_refusal(&self, outcome: GitOutcome, context: &str) -> GitError {
        let _ = self.git(&["rebase", "--abort"]);
        let _ = self.refresh_index();
        self.spawn_refusal(
            outcome,
            context,
            crate::ports::E_DROP_PARTIAL_FAILED,
            "drop.partial_failed",
        )
    }
}

impl GitWrite for Git2Repo {
    fn attach_hook_policy(&mut self, policy: crate::domain::hooks::HookPolicy) {
        // Replaces the whole policy, request cell included. A session is attached while it
        // is being opened — before it can serve an operation — so there is no in-flight
        // answer to preserve, and keeping that rule is why this method is `&mut self`
        // rather than a method on the policy.
        self.hooks = policy;
    }

    fn staged_changes(&self) -> Result<Vec<Change>, GitError> {
        // The index is re-read from disk, not taken from the copy libgit2 loaded
        // first: an external `git add` (a terminal, a hook, a second window) moves
        // the staged half of the status without this session writing anything, and a
        // stale copy silently hides the file the user is about to commit.
        let index = self.load_index()?;
        let head_tree = self.head_tree()?;
        let mut options = DiffOptions::new();
        // File <-> symlink swaps surface as TypeChanged instead of a bare
        // delete plus add, which is what IDEA's status column shows.
        options.include_typechange(true);
        let mut diff = self
            .repo
            .diff_tree_to_index(head_tree.as_ref(), Some(&index), Some(&mut options))
            .map_err(|error| mapped(error, crate::ports::E_DIFF_FAILED, "diff.failed"))?;
        let mut find = DiffFindOptions::new();
        find.renames(true);
        diff.find_similar(Some(&mut find))
            .map_err(|error| mapped(error, crate::ports::E_DIFF_FAILED, "diff.failed"))?;

        let mut changes = Vec::new();
        for delta in diff.deltas() {
            let kind = match delta.status() {
                Delta::Added => ChangeKind::Added,
                Delta::Modified => ChangeKind::Modified,
                Delta::Deleted => ChangeKind::Deleted,
                Delta::Renamed => ChangeKind::Renamed,
                Delta::Typechange => ChangeKind::TypeChanged,
                // Copies have no dedicated kind; the new path is a new file.
                Delta::Copied => ChangeKind::Added,
                _ => continue,
            };
            // `DiffFile::path()` calls libgit2's byte-to-`Path` conversion, which on
            // Windows `unwrap()`s UTF-8 and panics on a legacy (e.g. CP936) index
            // name. Read the raw bytes and publish the documented lossy form
            // (U+FFFD) the way the gix status lane does; never panic on display.
            let side = match kind {
                ChangeKind::Deleted => delta.old_file().path_bytes(),
                _ => delta.new_file().path_bytes(),
            };
            let Some(side) = side else { continue };
            let mut change = Change::new(
                RepoPath::from_git_output(String::from_utf8_lossy(side).into_owned()),
                kind,
                Stage::Staged,
            );
            // A gitlink delta, not a blob. `diff_tree_to_index` reports a bump of a
            // submodule the same `Delta::Modified` as an edited file, so the mode is
            // the only place this lane can see the difference — the same fact the CLI
            // lane reads from the porcelain `sub` column, and the reason it must be
            // read here too is that this is the lane that produces the staged half of
            // the merged view (see [`Change::submodule`] for what git really refuses
            // to switch on: `.tmp/checkoutprobe-1213/matrix16.log` Q1).
            //
            // Both sides are consulted because either can be the `160000`: a staged
            // deletion keeps it on the old side and carries mode 0 on the new one
            // (measured `1 D. S... 160000 000000 000000 …`, `matrix17.log` R1).
            //
            // `FileMode::Commit` is libgit2's name for the gitlink mode, the same value
            // [`GITLINK_MODE`] carries for the domain and the reverse mapping used when
            // this adapter writes a tree back (see the `TreeUpdateBuilder` site below) —
            // the two spellings of one number, so neither site invents a literal.
            if delta.new_file().mode() == FileMode::Commit
                || delta.old_file().mode() == FileMode::Commit
            {
                change = change.with_submodule();
            }
            if kind == ChangeKind::Renamed {
                // `find_similar` above is what turns the delete+add pair into this
                // delta, so `old_file()` is git's own answer for the source path —
                // the one thing the destination-keyed row cannot recover later.
                if let Some(old) = delta.old_file().path_bytes() {
                    change = change.with_old_path(RepoPath::from_git_output(
                        String::from_utf8_lossy(old).into_owned(),
                    ));
                }
            }
            changes.push(change);
        }
        // Deterministic order by path (then kind) for the commit panel tree.
        changes.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.kind.cmp(&b.kind)));
        changes.dedup();
        Ok(changes)
    }

    /// The signature to author/committer a write with, resolved through git's own
    /// config layering (system → global/XDG → local → worktree, includes
    /// followed): `Repository::config` is libgit2's merged view, the same
    /// precedence `git commit` uses.
    ///
    /// Repository-local config alone would be the *narrowest* possible reading of
    /// 4.10, and it breaks the product: a fresh clone with only a global
    /// `user.name` — the state of nearly every developer machine — could not
    /// commit at all, and the identity wizard's documented 全局 target
    /// (DESIGN.md 2.10.3 / 2.11.1: “全局或本仓库”) would write to a file nothing
    /// reads, which is exactly the trust defect D32/D33 forbid. The security
    /// property 4.10 actually protects is *not executing untrusted repository
    /// config*, and that is enforced upstream: every write goes through
    /// `RepoRouter::with_trusted_session` → `RepoSession::ensure_trusted`, so this
    /// only ever runs for a repository the user allowed to run hooks. Reading two
    /// string keys is not execution (they are not among 4.10's executable keys).
    ///
    /// A value that is present but blank is still rejected: git refuses to sign
    /// with it, and a commit that silently carries `<>` is worse than an error the
    /// identity wizard can answer.
    fn identity(&self) -> Result<Signature, GitError> {
        let config = self.repo.config().map_err(|error| {
            identity_missing(format!(
                "{}: {}",
                self.repo.path().display(),
                error.message()
            ))
        })?;
        let name = config
            .get_string("user.name")
            .map_err(|error| identity_missing(format!("user.name: {}", error.message())))?;
        let email = config
            .get_string("user.email")
            .map_err(|error| identity_missing(format!("user.email: {}", error.message())))?;
        if name.trim().is_empty() || email.trim().is_empty() {
            return Err(identity_missing("empty user.name/user.email"));
        }
        // `git_signature_now` resolves the local UTC offset, so we do not need
        // a timezone database here.
        let now = git2::Signature::now(&name, &email)
            .map_err(|error| identity_missing(error.message().to_string()))?;
        let when = now.when();
        Ok(Signature::new(
            name,
            email,
            when.seconds(),
            when.offset_minutes(),
        ))
    }

    fn head_message(&self) -> Result<Option<String>, GitError> {
        match self.head_commit()? {
            Some(commit) => Ok(Some(
                String::from_utf8_lossy(commit.message_raw_bytes()).into_owned(),
            )),
            None => Ok(None),
        }
    }

    fn commit_paths(
        &mut self,
        request: &CommitRequest,
        author: &Signature,
        committer: &Signature,
    ) -> Result<Oid, GitError> {
        // Git runs pre-commit, commit-msg and post-commit around the commit;
        // libgit2 does not. The hooks execute through the system-git lane
        // (4.12.1): argument arrays, no shell, no console window. Restricted
        // repositories never reach here (writes are blocked upstream).
        let hooks_enabled = request.run_hooks && self.has_commit_hooks()?;
        let head = self.head_commit()?;
        if request.amend && head.is_none() {
            // Domain validation should have caught this; keep the write lane safe.
            return Err(GitError::new(
                crate::ports::E_AMEND_NO_HEAD,
                "commit.amend_no_head",
            ));
        }

        let baseline = self.baseline_tree()?;
        let workdir = self.workdir()?;
        // Fresh index: external git commands may have rewritten it since open.
        let mut index = self.load_index()?;

        // The tree is built over exactly these paths, so a commit is "the selected
        // rows and nothing else". A rename is one row but two index entries, which
        // is why the request carries the source as well as the destination: a tree
        // built from the destinations alone writes the new name and keeps the old one
        // in HEAD, so the file the user renamed reappears on the next commit.
        let mut paths: Vec<&RepoPath> = request.paths.iter().collect();
        paths.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        paths.dedup_by(|a, b| a.as_str() == b.as_str());
        // Rename sources that are *not* also selected in their own right. A source
        // the user selected is already in `paths` and follows the index like any
        // other path; a source that was not selected is removed only when HEAD has
        // it, because then it is the leaving half of the rename this commit makes.
        let selected: BTreeSet<&str> = paths.iter().map(|path| path.as_str()).collect();
        let removals: Vec<&RepoPath> = request
            .removals
            .iter()
            .filter(|path| !selected.contains(path.as_str()))
            .collect();

        let mut message = request.message.clone();
        // D1: a path the caller selected through its STAGED row only is committed
        // from the index entry exactly as it stands. Re-staging it from the work
        // tree would fold an unstaged same-path change (`MM a.txt`) into the commit
        // and, via `sync_index_paths` below, erase that change from status. Every
        // other selected path — an unstaged or untracked row — is still staged from
        // the work tree first, exactly as before.
        let stage_paths: Vec<&RepoPath> = paths
            .iter()
            .copied()
            .filter(|path| !request.staged_only.contains(*path))
            .collect();
        if !stage_paths.is_empty() {
            self.stage_request_paths(&mut index, workdir, &stage_paths)?;
        }
        if hooks_enabled {
            // pre-commit may rewrite the index (formatters), so persist the
            // staged state first and rebuild the tree from the hook's index.
            index
                .write()
                .map_err(|error| mapped(error, crate::ports::E_COMMIT_FAILED, "commit.failed"))?;
            self.run_commit_hook("pre-commit", None)?;
            index = self.load_index()?;
            let message_path = self.commit_message_path()?;
            fs::write(&message_path, &message)
                .map_err(|error| GitError::io(format!("{}: {error}", message_path.display())))?;
            self.run_commit_hook("commit-msg", Some(&message_path))?;
            message = fs::read_to_string(&message_path)
                .map_err(|error| GitError::io(format!("commit-msg: {error}")))?
                .trim_end()
                .to_string();
            if message.trim().is_empty() {
                return Err(GitError::new(
                    crate::ports::E_COMMIT_EMPTY_MESSAGE,
                    "commit.empty_message",
                ));
            }
        }

        let mut builder = TreeUpdateBuilder::new();
        for path in &paths {
            match index.get_path(Path::new(path.as_str()), 0) {
                Some(entry) => {
                    let mode = match entry.mode {
                        GITLINK_MODE => FileMode::Commit,
                        SYMLINK_BLOB_MODE => FileMode::Link,
                        EXECUTABLE_BLOB_MODE => FileMode::BlobExecutable,
                        _ => FileMode::Blob,
                    };
                    builder.upsert(path.as_str(), entry.id, mode);
                }
                None => {
                    // Deleted (or replaced by a directory): drop it from the tree.
                    if tree_contains(&baseline, path)? {
                        builder.remove(path.as_str());
                    }
                }
            }
        }
        for path in &removals {
            if tree_contains(&baseline, path)? {
                builder.remove(path.as_str());
            }
        }
        let new_tree_id = builder
            .create_updated(&self.repo, &baseline)
            .map_err(|error| {
                mapped(error, crate::ports::E_COMMIT_FAILED, "commit.failed")
                    .with_context(format!("tree update over {} path(s)", paths.len()))
            })?;
        let new_tree = self.repo.find_tree(new_tree_id).map_err(commit_error)?;

        // Parent set: amend replaces HEAD in place (all its parents), a regular
        // commit appends to HEAD.
        let head_parents: Vec<Commit<'_>> = match &head {
            Some(commit) => commit.parents().collect(),
            None => Vec::new(),
        };
        let parents: Vec<&Commit<'_>> = if request.amend {
            head_parents.iter().collect()
        } else {
            head.iter().collect()
        };

        let (author_signature, committer_signature) = if request.amend {
            let head_commit = head.as_ref().ok_or_else(|| {
                GitError::new(crate::ports::E_AMEND_NO_HEAD, "commit.amend_no_head")
            })?;
            let author_signature = if request.author_from_head() {
                signature_from_git(&head_commit.author())?
            } else {
                signature_to_git(author)?
            };
            let committer_signature = if request.amend_options.keep_committer {
                signature_from_git(&head_commit.committer())?
            } else {
                signature_to_git(committer)?
            };
            (author_signature, committer_signature)
        } else {
            (signature_to_git(author)?, signature_to_git(committer)?)
        };

        // Signing is the one commit shape libgit2 cannot produce: git2 0.21 has
        // `commit_signed(content, signature, field)` but no callback that would
        // *make* a signature, so the caller would have to run gpg itself (DESIGN
        // 4.12.1). 2.13.1 requires the user's own gpg with their own keyring and
        // 4.10 forbids us handling private key material, so the signature has to
        // come from the system gpg either way. DESIGN.md's lane table assigns
        // 「rebase / submodule / hooks / 签名」 to the system-git fallback for
        // exactly this reason — the tree, parents, message and identities were all
        // still resolved by the write lane above; only the object write and the
        // signing move to `git commit-tree`.
        let new_commit = if request.sign {
            self.signed_commit_oid(
                &new_tree,
                &parents,
                &message,
                &author_signature,
                &committer_signature,
            )?
        } else {
            self.repo
                .commit(
                    None,
                    &author_signature,
                    &committer_signature,
                    &message,
                    &new_tree,
                    &parents,
                )
                .map_err(commit_error)?
        };

        // Never leave HEAD on the old commit.
        self.move_head(new_commit)?;

        // Keep status consistent: only the selected paths follow the new tree.
        self.sync_index_paths(&new_tree, &paths)?;

        if hooks_enabled {
            // post-commit cannot veto the commit; surface its failure in logs.
            if let Err(error) = self.run_commit_hook("post-commit", None) {
                tracing::warn!(%error, "post-commit hook failed");
            }
        }

        Ok(git_oid_to_domain(new_commit))
    }

    fn stage_worktree(&mut self, paths: &[RepoPath]) -> Result<(), GitError> {
        let workdir = self.workdir()?;
        let mut index = self.repo.index().map_err(index_error)?;
        for path in paths {
            let fs_path = worktree_path(workdir, path)?;
            let exists = fs::symlink_metadata(&fs_path)
                .map(|metadata| metadata.file_type().is_file() || metadata.file_type().is_symlink())
                .unwrap_or(false);
            if exists {
                // libgit2 applies the repository's clean filters here, matching
                // `git add` (autocrlf, lfs, ...).
                index
                    .add_path(Path::new(path.as_str()))
                    .map_err(|error| mapped(error, crate::ports::E_STAGE_FAILED, "stage.failed"))?;
            } else {
                let git_path = Path::new(path.as_str());
                if index.get_path(git_path, 0).is_some() {
                    index.remove_path(git_path).map_err(|error| {
                        mapped(error, crate::ports::E_STAGE_FAILED, "stage.failed")
                    })?;
                }
            }
        }
        index
            .write()
            .map_err(|error| mapped(error, crate::ports::E_STAGE_FAILED, "stage.failed"))
    }

    fn reset_paths(&mut self, paths: &[RepoPath]) -> Result<(), GitError> {
        let head_tree = self.head_tree()?;
        let mut index = self.repo.index().map_err(index_error)?;
        let dirty = Self::reset_index_to_tree(&mut index, head_tree.as_ref(), paths)?;
        if dirty {
            index
                .write()
                .map_err(|error| mapped(error, crate::ports::E_RESET_FAILED, "reset.failed"))?;
        }
        Ok(())
    }

    fn checkout(&mut self, target: Oid) -> Result<(), GitError> {
        let oid = domain_oid_to_git(target);
        let object = self.repo.find_object(oid, None).map_err(|error| {
            GitError::not_found(format!("commit {}", target.to_hex()))
                .with_context(error.message().to_string())
        })?;
        // Check out against the current HEAD first, then detach: moving HEAD
        // before the checkout makes the worktree look dirty to the SAFE
        // strategy (same ordering rationale as `checkout_branch`).
        let mut options = CheckoutBuilder::new();
        options.safe();
        self.repo
            .checkout_tree(&object, Some(&mut options))
            .map_err(|error| mapped(error, crate::ports::E_CHECKOUT_FAILED, "checkout.failed"))?;
        self.repo
            .set_head_detached(oid)
            .map_err(|error| mapped(error, crate::ports::E_CHECKOUT_FAILED, "checkout.failed"))
    }

    fn checkout_branch(&mut self, name: &str) -> Result<(), GitError> {
        let branch = self
            .repo
            .find_branch(name, BranchType::Local)
            .map_err(|error| {
                GitError::not_found(format!("branch {name}"))
                    .with_context(error.message().to_string())
            })?;
        let commit = branch
            .get()
            .peel_to_commit()
            .map_err(|error| mapped(error, crate::ports::E_CHECKOUT_FAILED, "checkout.failed"))?;
        // Check out first, then move HEAD (same order as `git checkout`): a
        // failed checkout must not strand HEAD on the target branch.
        let mut options = CheckoutBuilder::new();
        options.safe();
        self.repo
            .checkout_tree(commit.as_object(), Some(&mut options))
            .map_err(|error| mapped(error, crate::ports::E_CHECKOUT_FAILED, "checkout.failed"))?;
        self.repo
            .set_head(&format!("refs/heads/{name}"))
            .map_err(|error| mapped(error, crate::ports::E_CHECKOUT_FAILED, "checkout.failed"))
    }

    fn rollback_paths(&mut self, request: &RollbackRequest) -> Result<(), GitError> {
        let head_tree = self.head_tree()?;
        let workdir = self.workdir()?;

        // Tracked paths: force-restore from HEAD, recreating files deleted on disk.
        if let (Some(tree), false) = (head_tree.as_ref(), request.tracked.is_empty()) {
            let mut options = CheckoutBuilder::new();
            options
                .force()
                .recreate_missing(true)
                .disable_pathspec_match(true);
            for path in &request.tracked {
                options.path(path.as_str());
            }
            self.repo
                .checkout_tree(tree.as_object(), Some(&mut options))
                .map_err(|error| {
                    mapped(error, crate::ports::E_ROLLBACK_FAILED, "rollback.failed")
                })?;
        }

        let mut index = self.repo.index().map_err(index_error)?;
        let mut dirty =
            Self::reset_index_to_tree(&mut index, head_tree.as_ref(), &request.tracked)?;
        for path in &request.added {
            let git_path = Path::new(path.as_str());
            if index.get_path(git_path, 0).is_some() {
                index.remove_path(git_path).map_err(|error| {
                    mapped(error, crate::ports::E_ROLLBACK_FAILED, "rollback.failed")
                })?;
                dirty = true;
            }
        }
        if dirty {
            index.write().map_err(|error| {
                mapped(error, crate::ports::E_ROLLBACK_FAILED, "rollback.failed")
            })?;
        }

        if request.delete_added {
            for path in &request.added {
                // Defense in depth: a path tracked in HEAD is restored, never
                // deleted, even if the caller misclassified it as added.
                if let Some(tree) = head_tree.as_ref() {
                    if tree_contains(tree, path)? {
                        continue;
                    }
                }
                remove_from_workdir(workdir, path)?;
            }
        }
        Ok(())
    }

    fn add_to_ignore(
        &mut self,
        patterns: &[RulePattern],
        target: IgnoreTarget,
    ) -> Result<(), GitError> {
        if patterns.is_empty() {
            return Ok(());
        }
        let path = self.ignore_file_path(target)?;
        let existing = match fs::read(&path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(GitError::io(format!("{}: {error}", path.display()))),
        };
        let mut content = existing;
        if !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        let mut seen: HashSet<String> = content.lines().map(str::to_string).collect();
        let mut changed = false;
        for pattern in patterns {
            let key = pattern.dedup_key();
            if !seen.insert(key.to_string()) {
                continue;
            }
            content.push_str(key);
            content.push('\n');
            changed = true;
        }
        if !changed {
            return Ok(());
        }
        write_atomic(&path, content.as_bytes())
            .map_err(|error| GitError::io(format!("{}: {error}", path.display())))
    }

    fn save_ignore_body(
        &mut self,
        address: &IgnoreAddress,
        body: &[u8],
        expected_token: Option<&str>,
    ) -> Result<(), GitError> {
        let path = self.ignore_address_path(address)?;
        // A body the read lane would have refused must not land either; the
        // editor cannot produce one through the UI, but the lane's promise is
        // about the file, not about the client.
        if (body.len() as u64) > crate::ports::WORKTREE_READ_LIMIT {
            return Err(
                GitError::new(crate::ports::E_IGNORE_TOO_LARGE, "ignore.save.too_large")
                    .with_context(format!("{}: {} bytes", address.display_path(), body.len())),
            );
        }
        // A directory-scoped `.gitignore` may only be created inside a
        // directory that already exists: the address names a file, and a save
        // that quietly grew `a/b/c/` to satisfy itself would leave a directory
        // full of meaning the user never asked for. (The root file and
        // `info/exclude` always have a parent; `write_atomic`'s `create_dir_all`
        // stays meaningful for the latter, matching the append lane.)
        if let IgnoreAddress::Gitignore { directory: Some(_) } = address {
            let parent_exists = path.parent().map(|parent| parent.is_dir()).unwrap_or(false);
            if !parent_exists {
                return Err(GitError::new(
                    crate::ports::E_IGNORE_ADDRESS_UNSUPPORTED,
                    "ignore.address.unsupported",
                )
                .with_context(address.display_path()));
            }
        }
        // Re-mint from disk *here*: any earlier check would leave a window in
        // which a concurrent writer's change is silently renamed away.
        // A disk file past the read limit cannot be hashed (the read lane would
        // have refused to show it either), and no editor can legitimately hold a
        // body for it — that is staleness by construction, reported as such.
        let current_token = match crate::adapters::fsread::read_ignore_file(&path)? {
            crate::adapters::fsread::IgnoreBytes::Present(bytes) => Some(blob_token(&bytes)?),
            crate::adapters::fsread::IgnoreBytes::Absent => None,
            crate::adapters::fsread::IgnoreBytes::TooLarge { .. } => {
                return Err(
                    GitError::new(crate::ports::E_IGNORE_STALE, "ignore.save.stale")
                        .with_context(address.display_path()),
                )
            }
        };
        if save_gate(expected_token, current_token.as_deref()) == IgnoreSaveDecision::Stale {
            return Err(
                GitError::new(crate::ports::E_IGNORE_STALE, "ignore.save.stale")
                    .with_context(address.display_path()),
            );
        }
        write_atomic(&path, body)
            .map_err(|error| GitError::io(format!("{}: {error}", path.display())))
    }

    /// The inline editor's save, structured exactly like [`GitWrite::save_ignore_body`]
    /// above because the gate sequence is the same for the same reasons; only
    /// two steps differ, and both differences are the worktree's.
    fn save_worktree_file_body(
        &mut self,
        path: &RepoPath,
        body: &[u8],
        expected_token: Option<&str>,
    ) -> Result<(), GitError> {
        // Same ceiling as the read lane: a body it would refuse to display must
        // not land either, or the save produces a file the product can never
        // show again (port contract; unreachable through the UI).
        if (body.len() as u64) > crate::ports::WORKTREE_READ_LIMIT {
            return Err(
                GitError::new(crate::ports::E_EDIT_TOO_LARGE, "edit.save.too_large")
                    .with_context(format!("{}: {} bytes", path.as_str(), body.len())),
            );
        }
        // The traversal guard protects the write too — the path arrives from the
        // same change list the read used, and a write lane that re-derived the
        // join by hand would be the second, weaker copy 2.13.2 forbids.
        let fs_path = worktree_path(&self.root, path)?;
        // Kind checked at *write* time, not trusted from the read: a symlink
        // that appeared after the read passes the token gate whenever the
        // link's bytes happen to equal the body, and `write_atomic`'s rename
        // would then replace the link itself (port contract, E_EDIT_NOT_FILE).
        // `NotFound` is the create-on-save case, not a kind violation; every
        // other stat failure is a failure to look and propagates, the same
        // split-on-error-kind discipline as the fsread lane.
        let is_editable_kind = match fs::symlink_metadata(&fs_path) {
            Ok(metadata) => metadata.file_type().is_file(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
            Err(error) => return Err(GitError::io(format!("{}: {error}", fs_path.display()))),
        };
        if !is_editable_kind {
            return Err(
                GitError::new(crate::ports::E_EDIT_NOT_FILE, "edit.save.not_file")
                    .with_context(fs_path.display().to_string()),
            );
        }
        // Re-mint from disk *here* — same last-moment-before-the-rename rule as
        // the ignore lane — through the shared editor read so the token and the
        // read lane's answer come from one reader. A disk file past the read
        // limit cannot be hashed and no editor can legitimately hold a body for
        // it: staleness by construction, reported as such, exactly like
        // `IgnoreBytes::TooLarge` in `save_ignore_body`.
        let current_token = match crate::adapters::fsread::read_one_editable(&self.root, path)? {
            crate::ports::WorktreeFileBody::Present(bytes) => Some(blob_token(&bytes)?),
            crate::ports::WorktreeFileBody::Absent => None,
            crate::ports::WorktreeFileBody::TooLarge { .. }
            | crate::ports::WorktreeFileBody::NotFile => {
                // `NotFile` re-checked above and raced into between stat and
                // re-mint: the disk no longer holds what either token means,
                // which is the definition of this refusal.
                return Err(GitError::new(crate::ports::E_EDIT_STALE, "edit.save.stale")
                    .with_context(path.as_str()));
            }
        };
        // The same decision function the ignore dialog uses — two staleness
        // gates with two implementations is two chances to be subtly wrong
        // about the absent/created flip (port contract).
        if save_gate(expected_token, current_token.as_deref()) == IgnoreSaveDecision::Stale {
            return Err(GitError::new(crate::ports::E_EDIT_STALE, "edit.save.stale")
                .with_context(path.as_str()));
        }
        // `write_atomic` creates missing parents — intended here, unlike a
        // directory-scoped ignore address (port contract: this path names a
        // file the change list already showed the user).
        write_atomic(&fs_path, body)
            .map_err(|error| GitError::io(format!("{}: {error}", fs_path.display())))
    }

    fn delete_untracked(&mut self, paths: &[RepoPath]) -> Result<(), GitError> {
        let workdir = self.workdir()?;
        for path in paths {
            remove_from_workdir(workdir, path)?;
        }
        Ok(())
    }

    fn rename_worktree_paths(&mut self, moves: &[(RepoPath, RepoPath)]) -> Result<(), GitError> {
        if moves.is_empty() {
            return Ok(());
        }
        let workdir = self.workdir()?;
        // Reloaded from disk through `load_index`, like the other write lanes
        // that ask "is this tracked?": a cached index would miss a `git add`
        // another window ran a second ago and move a file that is now tracked.
        let index = self.load_index()?;
        // Every pair is checked against three things the probe could not pin down:
        // the destination is in the source's own directory, the source is not in the
        // index, and both names still mean what the probe saw. Only then does the
        // first byte move, which is what lets the refusal claim that nothing moved.
        let mut sources: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(moves.len());
        for (from, to) in moves {
            let from_fs = worktree_path(workdir, from)?;
            let to_fs = worktree_path(workdir, to)?;
            if from.parent() != to.parent() {
                // Not a sibling: the domain never builds one, and a destination in a
                // directory that may not exist would need a `create_dir_all` this
                // method has ruled out (port contract). Refusing is honest about the
                // stale plan; growing a tree is not.
                return Err(rename_conflict(format!(
                    "{} is not a sibling of {}",
                    to.as_str(),
                    from.as_str()
                )));
            }
            if index.get_path(Path::new(from.as_str()), 0).is_some() {
                // A tracked file left its place in the change list when moved. The
                // dialog promises only to move something git never noticed, so the
                // stale claim is what gets reported: the path is not an untracked
                // blocker, and the caller's status read is what drifted.
                return Err(rename_conflict(from.as_str()));
            }
            match fs::symlink_metadata(&from_fs) {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err(rename_conflict(from.as_str()));
                }
                Err(error) => return Err(rename_failed(format!("{}: {error}", from.as_str()))),
            }
            // `symlink_metadata`, not `exists`: a dangling link is `exists() == false`
            // and renaming onto it would silently delete the link.
            if fs::symlink_metadata(&to_fs).is_ok() {
                return Err(rename_conflict(to.as_str()));
            }
            sources.push((from_fs, to_fs));
        }
        let mut done: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(sources.len());
        for (from_fs, to_fs) in sources {
            if let Err(error) = fs::rename(&from_fs, &to_fs) {
                // Reverse what already ran, newest first, so the tree returns to the
                // state the confirmation described. A failed undo is reported rather
                // than retried: the bytes are on disk under the new name and still
                // parked in the stash, so the user can act — a blind second rename
                // could land on something that appeared in between.
                let mut stranded: Vec<String> = Vec::new();
                for (done_from, done_to) in done.iter().rev() {
                    if let Err(undo) = fs::rename(done_to, done_from) {
                        stranded.push(format!("{}: {undo}", done_to.display()));
                    }
                }
                // One context string, not two `with_context` calls: that setter
                // replaces, and the name the user has to close is the first fact
                // while the names that stayed renamed are the second.
                let mut detail = format!("{}: {error}", from_fs.display());
                if !stranded.is_empty() {
                    detail.push_str(" | still renamed: ");
                    detail.push_str(&stranded.join(", "));
                }
                return Err(rename_failed(detail));
            }
            done.push((from_fs, to_fs));
        }
        Ok(())
    }

    // ---- M4/M5 branch, tag and config operations (2.11.3 / 2.14.1) ----

    fn create_branch(&mut self, name: &str, at: Oid, checkout: bool) -> Result<(), GitError> {
        validate_ref(name)?;
        let commit = self.find_commit(at)?;
        self.repo.branch(name, &commit, false).map_err(|error| {
            if error.code() == ErrorCode::Exists {
                branch_exists(name)
            } else {
                mapped(
                    error,
                    crate::ports::E_BRANCH_CREATE_FAILED,
                    "branch.create_failed",
                )
            }
        })?;
        if !checkout {
            return Ok(());
        }
        self.refresh_index()?;
        // Check out first, then move HEAD (same order as `git checkout`): a
        // failed checkout must not strand HEAD on a branch whose files are not
        // materialized yet.
        let mut options = CheckoutBuilder::new();
        options.safe();
        self.repo
            .checkout_tree(commit.as_object(), Some(&mut options))
            .map_err(|error| mapped(error, crate::ports::E_CHECKOUT_FAILED, "checkout.failed"))?;
        self.repo
            .set_head(&format!("refs/heads/{name}"))
            .map_err(|error| mapped(error, crate::ports::E_CHECKOUT_FAILED, "checkout.failed"))
    }

    fn rename_branch(&mut self, old: &str, new: &str) -> Result<(), GitError> {
        validate_ref(new)?;
        let mut branch = self.find_branch(old)?;
        // libgit2 re-points HEAD when the renamed branch is the current one,
        // which is the `git branch -m` behaviour.
        branch.rename(new, false).map_err(|error| {
            if error.code() == ErrorCode::Exists {
                branch_exists(new)
            } else {
                mapped(
                    error,
                    crate::ports::E_BRANCH_RENAME_FAILED,
                    "branch.rename_failed",
                )
            }
        })?;
        Ok(())
    }

    fn delete_branch(&mut self, name: &str, force: bool) -> Result<(), GitError> {
        let mut branch = self.find_branch(name)?;
        if branch.is_head() {
            return Err(
                GitError::new(crate::ports::E_BRANCH_CHECKED_OUT, "branch.checked_out")
                    .with_context(name.to_string()),
            );
        }
        if !force {
            let head = self.head_id()?.ok_or_else(|| {
                GitError::new(crate::ports::E_HEAD_FAILED, "head.failed")
                    .with_context("unborn HEAD")
            })?;
            let target = branch
                .get()
                .peel_to_commit()
                .map_err(|error| {
                    mapped(
                        error,
                        crate::ports::E_BRANCH_DELETE_FAILED,
                        "branch.delete_failed",
                    )
                })?
                .id();
            // `git branch -d` only removes fully merged branches: the tip must
            // already be reachable from HEAD.
            let merged = head == target
                || self
                    .repo
                    .graph_descendant_of(head, target)
                    .map_err(|error| {
                        mapped(
                            error,
                            crate::ports::E_BRANCH_DELETE_FAILED,
                            "branch.delete_failed",
                        )
                    })?;
            if !merged {
                return Err(
                    GitError::new(crate::ports::E_BRANCH_NOT_MERGED, "branch.not_merged")
                        .with_context(name.to_string()),
                );
            }
        }
        branch.delete().map_err(|error| {
            mapped(
                error,
                crate::ports::E_BRANCH_DELETE_FAILED,
                "branch.delete_failed",
            )
        })
    }

    fn set_upstream(&mut self, branch: &str, upstream: &str) -> Result<(), GitError> {
        validate_ref(branch)?;
        let (remote, merge) = parse_upstream(upstream)?;
        let mut config = self.local_config()?;
        config
            .set_str(&format!("branch.{branch}.remote"), &remote)
            .map_err(|error| mapped(error, crate::ports::E_CONFIG_FAILED, "config.failed"))?;
        config
            .set_str(&format!("branch.{branch}.merge"), &merge)
            .map_err(|error| mapped(error, crate::ports::E_CONFIG_FAILED, "config.failed"))
    }

    fn create_tag(&mut self, name: &str, at: Oid, message: Option<&str>) -> Result<(), GitError> {
        validate_ref(name)?;
        if self.tag_ref_exists(name) {
            return Err(tag_exists(name));
        }
        let object = self
            .repo
            .find_object(domain_oid_to_git(at), None)
            .map_err(|error| {
                GitError::not_found(format!("commit {}", at.to_hex()))
                    .with_context(error.message().to_string())
            })?;
        let result = match message {
            Some(message) => {
                let tagger = signature_to_git(&self.identity()?)?;
                self.repo.tag(name, &object, &tagger, message, false)
            }
            None => self.repo.tag_lightweight(name, &object, false),
        };
        result.map(|_| ()).map_err(|error| {
            if error.code() == ErrorCode::Exists {
                tag_exists(name)
            } else {
                mapped(
                    error,
                    crate::ports::E_TAG_CREATE_FAILED,
                    "tag.create_failed",
                )
            }
        })
    }

    fn delete_tag(&mut self, name: &str) -> Result<(), GitError> {
        let mut reference = self
            .repo
            .find_reference(&format!("refs/tags/{name}"))
            .map_err(|error| {
                if error.code() == ErrorCode::NotFound {
                    GitError::new(crate::ports::E_TAG_NOT_FOUND, "tag.not_found")
                        .with_context(name.to_string())
                } else {
                    mapped(
                        error,
                        crate::ports::E_TAG_DELETE_FAILED,
                        "tag.delete_failed",
                    )
                }
            })?;
        reference.delete().map_err(|error| {
            mapped(
                error,
                crate::ports::E_TAG_DELETE_FAILED,
                "tag.delete_failed",
            )
        })
    }

    // ---- M4/M5 stash operations (2.14.1) ----

    fn stash_push(&mut self, message: &str, include_untracked: bool) -> Result<Oid, GitError> {
        // Pre-check so an empty stash gets the dedicated code instead of
        // libgit2's generic "nothing to stash" error. The key says what is
        // missing rather than reusing `stash.empty`, which is the list pane's
        // "no entries" label — an error toast reading "No stash entries" is a
        // different sentence from "you have nothing to shelve".
        if !self.worktree_has_changes(include_untracked)? {
            return Err(GitError::new(
                crate::ports::E_STASH_EMPTY,
                "stash.nothing_to_stash",
            ));
        }
        self.refresh_index()?;
        let stasher = signature_to_git(&self.identity()?)?;
        let flags = include_untracked.then_some(git2::StashFlags::INCLUDE_UNTRACKED);
        self.repo
            .stash_save(&stasher, message, flags)
            .map_err(|error| mapped(error, crate::ports::E_STASH_FAILED, "stash.failed"))?;
        let reference = self
            .repo
            .find_reference("refs/stash")
            .map_err(|error| mapped(error, crate::ports::E_STASH_FAILED, "stash.failed"))?;
        let target = reference.target().ok_or_else(|| {
            GitError::new(crate::ports::E_STASH_FAILED, "stash.failed")
                .with_context("refs/stash is symbolic")
        })?;
        Ok(git_oid_to_domain(target))
    }

    /// System-git fallback lane (4.12.1): libgit2's `stash_save` cannot take a
    /// pathspec, so the 2.14.1 进阶 push runs through the same argv-only child
    /// lane as `reset --keep`. libgit2 does model `--keep-index`
    /// (`StashFlags::KEEP_INDEX`), but a keep-index request without paths would
    /// then take a different lane than the same request with paths; routing
    /// every scoped/keep-index shape through one argv path keeps the measured
    /// git semantics (exit codes, partial-state refusal) identical across the
    /// matrix. The request is expected to have passed
    /// `StashPushRequest::validate` and the session's scope pre-check already;
    /// the argument array is built by the pure lane (`stash::push_argv`), never
    /// from a shell string (4.10).
    fn stash_push_scoped(&mut self, request: &stash::StashPushRequest) -> Result<Oid, GitError> {
        self.refresh_index()?;
        // Measured (git 2.56.0.windows.2), a scoped push does not tell you
        // whether it captured anything. A scope covering only already-committed
        // paths exits 0 and writes NO entry; a pathspec naming a file git does not
        // know is refused with exit 128 ("did not match any file(s) known to
        // git"). The first case is the one a user can reach by selecting a
        // directory row whose files are unchanged, so the entry count around the
        // spawn turns "git was happy" into "an entry exists". The second is a race
        // (the file vanished between the session's status read and this spawn —
        // the session refuses an empty selection up front) and stays
        // `stash.failed` with git's sentence in `context`, because classifying it
        // would mean matching stderr text, which is locale-dependent.
        let before = self.stash_entry_count()?;
        let argv = stash::push_argv(request);
        self.run_git_process(&argv, &[], None)?
            .into_result(crate::ports::E_STASH_FAILED, "stash.failed")?;
        let after = self.stash_entry_count()?;
        if after <= before {
            return Err(
                GitError::new(crate::ports::E_STASH_EMPTY_SCOPE, "stash.empty_scope")
                    .with_context(request.scope_description()),
            );
        }
        self.stash_tip()
    }

    /// Apply or pop an entry (2.14.1 操作 / 冲突路由): system-git lane.
    ///
    /// Measured against git 2.56.0.windows.2, and libgit2 is not an
    /// acceptable substitute for three separate reasons, all of them
    /// user-visible:
    /// - libgit2 refuses `stash apply` onto a *staged* change ("N uncommitted
    ///   changes exist in the index"), which is exactly the state the advertised
    ///   `--keep-index` push leaves behind; real git applies it with exit 0. A
    ///   P2 feature that errors on its own round trip is worse than the shell lane.
    /// - when a stashed *untracked* file collides with a file the target branch
    ///   tracks, libgit2 marker-merges them as a plain modification with no
    ///   stages and still drops the entry on `pop` — the user's only copy is gone.
    ///   git refuses with exit 128 ("already exists, no checkout") and keeps the
    ///   entry.
    /// - libgit2's exit signal carries no wording, so a refusal cannot be shown
    ///   in the 2.10.4 "show details" affordance.
    ///
    /// What the shell lane answers (entry = whether the stash entry survives):
    ///
    /// | situation                                            | exit | entry | state                          |
    /// |------------------------------------------------------|------|-------|--------------------------------|
    /// | clean apply / pop                                    | 0    | kept / dropped | worktree (and index) written |
    /// | `--keep-index` entry, index still holds that content  | 0    | kept  | unchanged, nothing to redo     |
    /// | same path dirty *differently*, or path gone from HEAD  | 1    | kept  | markers + unmerged stages      |
    /// | only an unrelated path is dirty                        | 0    | as above | both halves present         |
    /// | competing change on a path the entry rewrites          | 128  | kept  | untouched                      |
    /// | untracked entry collides with a live file              | 128  | kept  | untouched                      |
    /// | index already unmerged (re-running pop/apply)          | 128  | kept  | untouched                      |
    ///
    /// Exit 1 is therefore a *state* (2.10.2) and exit 128 a refusal — but the
    /// code alone cannot tell them apart, because a refusal happens while an
    /// older conflict is already parked in the index. The stage set decides
    /// instead: this command counts as a conflicted success only when it wrote
    /// stages it did not already own (see `succeed_if_new_conflicts`). Anything
    /// else is reported as a failure with git's sentence in `context`, and the
    /// entry survives either way — git's own guarantee ("The stash entry is kept")
    /// means a refusal never costs the user work, which is 2.14.1's rule stated
    /// as an implementation constraint.
    fn stash_apply(&mut self, selector: &str, pop: bool) -> Result<(), GitError> {
        let reference = stash_reference(selector)?;
        // Probe before spawning (measured): a repository without `refs/stash`
        // exits 1 with "stash@{0} is not a valid reference" and an out-of-range
        // index exits 128 with "log for 'stash' only has N entries". One
        // user-facing condition deserves one message, so the engine settles both
        // on `stash.not_found` instead of forwarding either sentence. It also
        // removes the revision-rule fallback: a bare `stash@{N}` can resolve
        // through the HEAD reflog when no stash ref exists, which would apply an
        // unrelated commit (the read lane qualifies for the same reason).
        let probe = self.git(&["rev-parse", "--verify", "--quiet", &reference])?;
        if !probe.success {
            return Err(
                GitError::new(crate::ports::E_STASH_NOT_FOUND, "stash.not_found")
                    .with_context(reference),
            );
        }
        let before = self.conflict_paths()?;
        let verb = if pop { "pop" } else { "apply" };
        // `-q` because git's success chatter ("Already up to date." plus a full
        // status dump after a clean apply) is not user-facing — the snapshot is
        // the feedback (2.10.4). Refusals still write their sentence to stderr.
        // The reflog-qualified spelling is what git itself prints and resolves
        // identically for apply, pop and drop (measured), so probe and command
        // cannot disagree about which entry is meant.
        let outcome = self.git(&["stash", verb, "-q", &reference])?;
        // `-q` was verified not to suppress the refusal: `.tmp/r82e-quiet.log` re-drove the
        // file and directory collisions with the *exact* argv used here and git still
        // wrote `new.txt already exists, no checkout` / `fatal: cannot create directory
        // at 'x': File exists` plus the companion line to stderr (rc 128, entry kept,
        // user bytes intact) — so the classifier below has something to read in
        // production, not only in a probe.
        let Err(error) = self.succeed_if_new_conflicts(
            outcome,
            &before,
            crate::ports::E_STASH_FAILED,
            "stash.failed",
        ) else {
            return Ok(());
        };
        let Some(collision) = error.restore_collision.clone() else {
            return Err(error);
        };
        // A partial restore is a different failure from `stash.failed`, whose whole
        // contract is "nothing was touched": the tracked half is in the worktree right
        // now (measured unstaged) and the entry is still in the list. The sentence is
        // chosen per shape in the domain layer, where `check-i18n` can see it.
        let paths = match &collision {
            stash::StashRestoreCollision::File { paths }
            | stash::StashRestoreCollision::Directory { paths } => paths.clone(),
            stash::StashRestoreCollision::Unnamed => Vec::new(),
        };
        let message_key = stash::restore_partial_message_key(&collision);
        // The paths ride in `context` because the generic error path prints it verbatim,
        // which is what a path list needs (the `stash.rename_no_room` precedent). The
        // obstacle is never re-derived from the entry here: git named these from the tree
        // it actually tried to write.
        let mut partial = GitError::new(crate::ports::E_STASH_RESTORE_PARTIAL, message_key)
            .with_restore_collision(collision);
        if !paths.is_empty() {
            partial = partial.with_context(
                paths
                    .iter()
                    .map(|path| path.as_str().to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        tracing::warn!(
            selector,
            verb,
            code = %error.code,
            "stash restore applied its tracked half and refused its untracked half"
        );
        Err(partial)
    }

    /// libgit2 stays for the plain drop: it is a ref/reflog write with no
    /// worktree side effect, so none of the reasons listed on `stash_apply`
    /// apply, and libgit2 indexes the stash reflog exactly like `stash@{N}`. An
    /// out-of-range index maps to `stash.not_found`, matching the shell lane.
    fn stash_drop(&mut self, selector: &str) -> Result<(), GitError> {
        let index = parse_stash_index(selector)?;
        self.repo.stash_drop(index).map_err(|error| {
            if error.code() == ErrorCode::NotFound {
                GitError::new(crate::ports::E_STASH_NOT_FOUND, "stash.not_found")
                    .with_context(stash::selector(index))
            } else {
                mapped(error, crate::ports::E_STASH_FAILED, "stash.failed")
            }
        })
    }

    // ---- M4/M5 history operations (2.11.4) ----

    fn reset_to(&mut self, target: Oid, mode: ResetMode) -> Result<(), GitError> {
        let object = self
            .repo
            .find_object(domain_oid_to_git(target), None)
            .map_err(|error| {
                GitError::not_found(format!("commit {}", target.to_hex()))
                    .with_context(error.message().to_string())
            })?;
        self.refresh_index()?;
        match mode {
            // `git reset --keep` refuses when local changes would be lost and
            // keeps overlapping ones; libgit2 has no equivalent.
            ResetMode::Keep => {
                let hex = target.to_hex();
                self.git(&["reset", "--keep", &hex])?
                    .into_result(crate::ports::E_RESET_FAILED, "reset.failed")
            }
            ResetMode::Soft => self
                .repo
                .reset(&object, ResetType::Soft, None)
                .map_err(|error| mapped(error, crate::ports::E_RESET_FAILED, "reset.failed")),
            ResetMode::Mixed => self
                .repo
                .reset(&object, ResetType::Mixed, None)
                .map_err(|error| mapped(error, crate::ports::E_RESET_FAILED, "reset.failed")),
            ResetMode::Hard => self
                .repo
                .reset(&object, ResetType::Hard, None)
                .map_err(|error| mapped(error, crate::ports::E_RESET_FAILED, "reset.failed")),
        }
    }

    fn revert_commit(
        &mut self,
        id: Oid,
        no_commit: bool,
        mainline: Option<usize>,
    ) -> Result<(), GitError> {
        let hex = id.to_hex();
        // Parent count read from the object database, before the spawn (D87 ④): the
        // alternative is to send `git revert` a merge commit with no `-m` and translate
        // its rc 128 afterwards, which both parks a sequencer we cannot reason about and
        // loses the parent count the refusal has to carry.
        let parents = self.parent_count(id)?;
        let plan = Plan::decide(parents, mainline);
        if let Some(refusal) = plan.refusal() {
            return Err(refusal.to_git_error());
        }
        let mut args = vec!["revert".to_string(), "--no-edit".to_string()];
        if no_commit {
            args.push("--no-commit".to_string());
        }
        args.extend(plan.mainline_argv());
        args.push(hex);
        let args = self.policy_argv(args);
        let outcome = self.run_git_process(&args, &[], None)?;
        self.succeed_or_conflict(outcome, crate::ports::E_REVERT_FAILED, "revert.failed")
    }

    /// Reverse one commit restricted to `paths`, stopping at the index.
    ///
    /// The spawns are ordered so each one answers a question the previous one cannot:
    ///
    /// 1. **Is this a commit at all?** A libgit2 lookup, before any spawn: a tag or
    ///    blob oid must fail as `revision.unknown`, not as a confusing diff failure two
    ///    spawns later.
    /// 2. **What did the commit touch — including the partner of every rename?** The
    ///    listing is deliberately *unfiltered* ([`revert::listing_argv`]): a
    ///    pathspec-limited listing reports a rename as a bare `A`/`D` row, and that row
    ///    is the only thing that keeps the patch from being a one-sided rename — which
    ///    passes `apply --check` (measured rc=0) and then **deletes content** when
    ///    applied (probe19 R1).
    /// 3. **Does the reversal apply cleanly?** `--check` before the index is touched:
    ///    a subset revert parks no `REVERT_HEAD`, so a conflict written here could be
    ///    neither continued nor aborted.
    /// 4. **Apply, and prove it did something.** The commit itself belongs to the
    ///    session's commit lane (identity, hooks, `commit-msg`, signing, scope
    ///    validation) — this method stages and reports.
    fn revert_paths(&mut self, id: Oid, paths: &[RepoPath]) -> Result<RevertStaged, GitError> {
        // Defence in depth: the session answers "nothing selected" before it gets here.
        // Repeated at the last holder of the payload because an empty pathspec in this
        // lane means "the whole commit" — the exact opposite of the request (same
        // reasoning as `restore_from_commit`).
        if paths.is_empty() {
            return Err(GitError::new(
                crate::ports::E_PATHSPEC_NO_MATCH,
                "revert.no_file_changes",
            ));
        }
        let hex = id.to_hex();
        self.repo.find_commit(domain_oid_to_git(id)).map_err(|_| {
            GitError::new(crate::ports::E_UNKNOWN_REVISION, "revision.unknown")
                .with_context(hex.clone())
        })?;
        // The scratch directory must outlive every spawn *and* every read: git writes
        // these files, we read them back as bytes. Kept out of the work tree because a
        // patch left inside the repository would appear in `git status`, which is both
        // the user's list and this lane's atomicity signal.
        let workspace = TempWorkspace::new()?;
        let listing_file = workspace.reserve("listing");
        let patch_file = workspace.reserve("patch");
        let subject_file = workspace.reserve("subject");
        let outcome =
            self.run_git_process(&revert::listing_argv(&hex, &listing_file.argv), &[], None)?;
        if !outcome.success {
            return Err(outcome.failure(crate::ports::E_PATCH_FAILED, "patch.failed"));
        }
        // An empty listing is git's own answer for "this commit has no diff" (an empty
        // commit; a merge before `--first-parent` existed). Reverting *these* paths
        // against it has no meaning, and the copy is `revert.no_file_changes`: the
        // files exist, this commit never touched them (D49 ②).
        let listing = listing_file.read()?;
        if listing.is_empty() {
            return Err(
                GitError::new(crate::ports::E_PATHSPEC_NO_MATCH, "revert.no_file_changes")
                    .with_context(hex.clone()),
            );
        }
        let expanded = revert::expand_selection(&listing, paths).map_err(|missing| {
            GitError::new(crate::ports::E_PATHSPEC_NO_MATCH, "revert.no_file_changes")
                .with_context(format!("{hex}: {}", missing.display()))
        })?;
        let outcome = self.run_git_process(
            &revert::show_argv(&hex, &expanded, &patch_file.argv),
            &[],
            None,
        )?;
        if !outcome.success {
            return Err(outcome.failure(crate::ports::E_PATCH_FAILED, "patch.failed"));
        }
        // `git show --format= <id> -- <untouched>` is 0 bytes with rc=0, while those 0
        // bytes fed to `git apply` are rc=128 `No valid patches in input`. The first is
        // a business answer, the second a syntax complaint: judged here, not by apply.
        if patch_file.read()?.is_empty() {
            return Err(
                GitError::new(crate::ports::E_PATHSPEC_NO_MATCH, "revert.no_file_changes")
                    .with_context(hex.clone()),
            );
        }
        // Measured refusals, all rc=1 with the index and work tree untouched:
        // `error: <path>: does not exist in index` (a later commit deleted it, probe22
        // E3), `error: <path>: does not match index` (uncommitted work-tree edit,
        // probe20 W1), `error: patch failed: <path>:1` + `error: <path>: patch does not
        // apply` (a later commit edited it). Refusing here is what keeps the promise
        // the confirm dialog makes: nothing partially applied.
        //
        // One rc=1 is not yet a refusal. The third shape — a later commit edited the
        // same file — is also what a perfectly revertible merge looks like, and
        // `git revert` handles it through git's merge machinery while a context patch
        // cannot (measured: same repository, plain `--check` rc=1 vs
        // `git revert --no-commit` rc=0 `Auto-merging`, `.tmp/r41-3wayprobe`). So a
        // refusal here is re-questioned as a mergeability check on a scratch index,
        // and only a patch that fails *both* is refused.
        let gate = self.run_git_process(&revert::gate_argv(&patch_file.argv), &[], None)?;
        let before = self.staged_state(&expanded)?;
        if gate.success {
            // Context-apply path: no merge, no snapshot, no rollback needed.
            let applied = self.run_git_process(&revert::apply_argv(&patch_file.argv), &[], None)?;
            if !applied.success {
                return Err(self.apply_refusal(applied, &hex));
            }
        } else {
            // The gate refused. Ask git whether the reversal is still mergeable, on a
            // scratch copy of the index so a conflicting answer costs nothing.
            let probe = match self.probe_merge(&workspace, &patch_file)? {
                Some(probe) => probe,
                None => return Err(self.apply_refusal(gate, &hex)),
            };
            let pristine = self.index_stage0_map(&probe.pristine)?;
            let preview = self.index_stage0_map(&probe.preview)?;
            let touched = Self::touched_paths(&pristine, &preview);
            // Refuse a resurrection before it can succeed (see `refuse_resurrection`);
            // every other hazard self-refuses at the apply.
            self.refuse_resurrection(&pristine, &preview, &touched)?;
            let snapshots = self.snapshot_worktree(&workspace, &touched)?;
            let applied =
                self.run_git_process(&revert::merge_apply_argv(&patch_file.argv), &[], None)?;
            if !applied.success {
                // The check said mergeable and the real apply disagreed — the repository
                // changed underneath us. Roll back, then report the plain gate's answer,
                // which is the diagnosis the user can act on.
                let mut problem = Vec::new();
                self.unwind_merge(&probe.pristine, &snapshots, &mut problem);
                if !problem.is_empty() {
                    return Err(GitError::io(format!(
                        "revert merge rollback failed for {hex}: {}",
                        problem.join("; ")
                    )));
                }
                return Err(self.apply_refusal(gate, &hex));
            }
            self.refresh_index()?;
            // The preview is a proven oracle for the real apply (`guard2.sh` U4); if the
            // index it left disagrees file-for-file, the state changed mid-call and the
            // atomic revert cannot be trusted. Roll back and say so.
            if let Err(error) = self.merge_divergence(&preview, &touched) {
                let mut problem = Vec::new();
                self.unwind_merge(&probe.pristine, &snapshots, &mut problem);
                if !problem.is_empty() {
                    return Err(GitError::io(format!(
                        "{error}; rollback also failed for {hex}: {}",
                        problem.join("; ")
                    )));
                }
                return Err(error);
            }
        }
        // `apply --index` rewrites `.git/index` directly, so the cached libgit2 index
        // is now a snapshot of the past. Reloaded unconditionally: the caller's very
        // next step is the commit lane, which reads this same index.
        self.refresh_index()?;
        if self.staged_state(&expanded)? == before {
            // Clean apply that changed nothing: the current content already equals the
            // pre-image git recorded. Reporting success would let the caller create an
            // empty commit or announce a revert that never happened.
            return Err(GitError::new(crate::ports::E_PATCH_FAILED, "patch.failed")
                .with_context(hex.clone()));
        }
        let outcome =
            self.run_git_process(&revert::subject_argv(&hex, &subject_file.argv), &[], None)?;
        if !outcome.success {
            return Err(outcome.failure(crate::ports::E_PATCH_FAILED, "patch.failed"));
        }
        // The file is the raw subject plus one `\n` — 18 bytes for a tab-prefixed
        // subject, 1 byte for a commit whose message is empty (probe19 S1/S3), which is
        // why this is a byte read rather than the trimmed stdout lane.
        let subject = revert::subject_line_from_bytes(&subject_file.read()?);
        Ok(RevertStaged {
            paths: expanded,
            subject,
        })
    }

    /// The trait doc on [`GitWrite::drop_commit_paths`] owns the specification and
    /// every probe citation; this is the git2 realisation of it. The order below is
    /// measured, not stylistic: reads first (chain, state, listing), the shared
    /// pre-flight second, and only then anything that can move HEAD — so every
    /// refusal in the error contract is delivered with the repository untouched.
    fn drop_commit_paths(&mut self, id: Oid, paths: &[RepoPath]) -> Result<DropChanges, GitError> {
        // Same defence in depth as `revert_paths`: an empty pathspec here would mean
        // "the whole commit" in every spawn below — the exact opposite of the request.
        if paths.is_empty() {
            return Err(GitError::new(
                crate::ports::E_PATHSPEC_NO_MATCH,
                "revert.no_file_changes",
            ));
        }
        let hex = id.to_hex();
        let target = domain_oid_to_git(id);
        self.repo.find_commit(target).map_err(|_| {
            GitError::new(crate::ports::E_UNKNOWN_REVISION, "revision.unknown")
                .with_context(hex.clone())
        })?;
        // Pre-flight first, exactly as `drop_commit` and `reword` now run it: no
        // spawn before every refusal the probes measured has been answered. One
        // `revwalk` serves both consumers — the pre-flight needs the `ChainEntry`
        // facts and the RebaseAmend route's todo needs the same oids, so the walk
        // runs once here and `rewrite_todo` below reads from it.
        let head = self.head_id()?;
        let raw = match head {
            Some(head) => {
                self.ancestor_chain(head, target, crate::ports::E_DROP_FAILED, "drop.failed")?
            }
            None => Vec::new(),
        };
        let chain = match head {
            Some(_) => {
                self.replay_chain(&raw, target, crate::ports::E_DROP_FAILED, "drop.failed")?
            }
            None => Vec::new(),
        };
        if let Some(refusal) = rewrite_refusal(
            RewriteKind::Drop,
            head.is_some(),
            &chain,
            self.rewrite_state()?,
        ) {
            return Err(Self::rewrite_refusal_error(refusal));
        }
        // The pre-flight refused an unborn HEAD (`RewriteRefusal::Unborn`), so this
        // line is only reached when a chain exists — and `raw`, its oid twin, is
        // what the RebaseAmend route feeds to `rewrite_todo` below.
        let _ = head.expect("`rewrite_refusal` returned Unborn for an unborn HEAD above");
        // What the commit actually touched — the unfiltered listing, because the
        // *selection* cannot answer "did the selection cover everything" (D49 ② again:
        // the question is about the commit, and only `git show --name-only` is the
        // commit's own answer).
        let workspace = TempWorkspace::new()?;
        let listing_file = workspace.reserve("listing");
        let patch_file = workspace.reserve("patch");
        let outcome =
            self.run_git_process(&revert::listing_argv(&hex, &listing_file.argv), &[], None)?;
        if !outcome.success {
            return Err(outcome.failure(crate::ports::E_PATCH_FAILED, "patch.failed"));
        }
        let listing = listing_file.read()?;
        if listing.is_empty() {
            // An empty commit touched nothing, so it touched none of `paths` —
            // the revert lane's answer for the same fact.
            return Err(
                GitError::new(crate::ports::E_PATHSPEC_NO_MATCH, "revert.no_file_changes")
                    .with_context(hex.clone()),
            );
        }
        let touched = revert::listing_paths(&listing);
        let expanded = revert::expand_selection(&listing, paths).map_err(|missing| {
            GitError::new(crate::ports::E_PATHSPEC_NO_MATCH, "revert.no_file_changes")
                .with_context(format!("{hex}: {}", missing.display()))
        })?;
        // The decision layer routes; nothing below re-derives scope or tail.
        let scope = subset_scope(&expanded, &touched);
        let tail = ReplayTail::from_chain(&chain)
            .expect("`replay_chain` flags exactly one entry as the target");
        match drop_route(scope, tail) {
            DropRoute::WholeCommit => {
                // Selection == everything the commit did: this *is* Drop Commit, and
                // the report says so (`route` on `DropChanges` exists for this case —
                // the dialog promised "these files", the user gets "the commit").
                self.drop_commit(id)?;
                Ok(DropChanges {
                    route: DropRoute::WholeCommit,
                    paths: expanded,
                    replayed: tail.above,
                })
            }
            DropRoute::HeadAmend => {
                let outcome = self.run_git_process(
                    &revert::show_argv(&hex, &expanded, &patch_file.argv),
                    &[],
                    None,
                )?;
                if !outcome.success {
                    return Err(outcome.failure(crate::ports::E_PATCH_FAILED, "patch.failed"));
                }
                if patch_file.read()?.is_empty() {
                    return Err(GitError::new(
                        crate::ports::E_PATHSPEC_NO_MATCH,
                        "revert.no_file_changes",
                    )
                    .with_context(hex.clone()));
                }
                let gate = self.run_git_process(&revert::gate_argv(&patch_file.argv), &[], None)?;
                if !gate.success {
                    // Nothing has spawned yet on this route (no rebase started), so the
                    // revert lane's refusal — which already classifies `does not match
                    // index` and friends — applies verbatim and restores nothing
                    // because nothing moved.
                    return Err(self.apply_refusal(gate, &hex));
                }
                let before = self.staged_state(&expanded)?;
                let applied =
                    self.run_git_process(&revert::apply_argv(&patch_file.argv), &[], None)?;
                if !applied.success {
                    return Err(self.apply_refusal(applied, &hex));
                }
                self.refresh_index()?;
                if self.staged_state(&expanded)? == before {
                    // Gate passed and apply changed nothing: unreachable given the
                    // pre-flight (clean index matching the patch post-image), and if it
                    // ever fires, amending would rewrite HEAD into itself. Reported
                    // directly rather than through `spawn_refusal` because there is no
                    // stderr to classify — the failure is "rc 0 meant nothing happened".
                    return Err(GitError::new(
                        crate::ports::E_DROP_PARTIAL_FAILED,
                        "drop.partial_failed",
                    )
                    .with_context(hex));
                }
                // Identity policy and signing run inside this amend; the hooks are the one
                // thing this lane *can* answer, and it does answer them (trait doc,
                // `domain::hooks`). Before this, 「运行 Git 提交钩子」 had no effect on this
                // spawn (out4 E1/E2 measured the amend firing five hooks either way).
                // GIT_EDITOR=true is not an override of anything: `--no-edit` keeps the
                // message, the env var only guarantees no editor can block the spawn if git
                // ever revisits that.
                let amended = self.hooked_git_with_env(
                    &["commit", "--amend", "--no-edit"],
                    &[("GIT_EDITOR", OsString::from("true"))],
                )?;
                if !amended.success {
                    // The reversal stays staged (probe99 CASE B3: a hook refusal at an
                    // amend leaves the index holding the prepared content); the user
                    // can unstage or fix the hook and finish by hand.
                    return Err(self.spawn_refusal(
                        amended,
                        &hex,
                        crate::ports::E_DROP_FAILED,
                        "drop.failed",
                    ));
                }
                self.refresh_index()?;
                Ok(DropChanges {
                    route: DropRoute::HeadAmend,
                    paths: expanded,
                    // HEAD was rewritten in place; nothing above it existed to replay.
                    replayed: 0,
                })
            }
            DropRoute::RebaseAmend => {
                // `edit` at the target, `pick` above it (probe97 CASE D: stop, reverse,
                // amend, continue — every rc 0, HEAD back on the branch, per-commit
                // trees correct). Never `--rebase-merges` (probe94 CASE H destroys the
                // merges a hand-injected todo cannot re-express) and never `--skip`
                // (probe97 CASE A: exits 0 while silently replaying the *original*
                // commit).
                let commit = self.find_commit(id)?;
                // The pre-flight's single walk, replay order, target last-position
                // flagged — the same list the ChainEntry facts came from.
                let todo = rewrite_todo(&raw, target, "edit");
                let start = rebase_start(&commit, crate::ports::E_DROP_FAILED, "drop.failed")?;
                let started = self.run_interactive_rebase(start, None, &todo, None)?;
                // An `edit` stop exits 0 with the sequencer parked. rc != 0 means the
                // target's own replay failed, and rc 0 without the markers means the
                // sequence ran to completion without ever stopping — both are the
                // abort-and-restore case (probe99: `abort` is restorative at every
                // reachable failure; when nothing started, the abort fails harmlessly).
                if !started.success || !self.rebase_parked() {
                    return Err(self.drop_rebase_refusal(started, &hex));
                }
                // At the stop: HEAD is the re-created target, its content identical to
                // the original commit's (a linear chain replays onto its own parent),
                // so the same reverse patch the revert lane uses applies cleanly —
                // gate proved it in probe97 CASE D (rc 0 at exactly this position).
                let outcome = self.run_git_process(
                    &revert::show_argv(&hex, &expanded, &patch_file.argv),
                    &[],
                    None,
                )?;
                if !outcome.success {
                    return Err(self.drop_rebase_refusal(outcome, &hex));
                }
                if patch_file.read()?.is_empty() {
                    // Unreachable through the route decision (a Partial selection on a
                    // non-empty listing always covers ≥1 touched path); the abort is the
                    // only way back to the user's branch.
                    return Err(self.drop_rebase_refusal(outcome, &hex));
                }
                let gate = self.run_git_process(&revert::gate_argv(&patch_file.argv), &[], None)?;
                if !gate.success {
                    return Err(self.drop_rebase_refusal(gate, &hex));
                }
                let before = self.staged_state(&expanded)?;
                let applied =
                    self.run_git_process(&revert::apply_argv(&patch_file.argv), &[], None)?;
                if !applied.success {
                    return Err(self.drop_rebase_refusal(applied, &hex));
                }
                self.refresh_index()?;
                if self.staged_state(&expanded)? == before {
                    let _ = self.git(&["rebase", "--abort"]);
                    let _ = self.refresh_index();
                    return Err(GitError::new(
                        crate::ports::E_DROP_PARTIAL_FAILED,
                        "drop.partial_failed",
                    )
                    .with_context(hex));
                }
                let amended = self.hooked_git_with_env(
                    &["commit", "--amend", "--no-edit"],
                    &[("GIT_EDITOR", OsString::from("true"))],
                )?;
                if !amended.success {
                    // probe99 CASE B3: hook refusal at the stop — abort restores.
                    return Err(self.drop_rebase_refusal(amended, &hex));
                }
                // The one failure that is a *success* answer: replaying the picks above
                // can conflict (probe97 CASE C parks a modify/delete conflict at
                // `--continue`, rc 1, sequencer still parked). The banner and the
                // Continue/Skip/Abort row own that state from here — same contract
                // `drop_commit` already has via `succeed_or_conflict`. The pre-flight
                // proved the index had no conflicts before any spawn, so any conflict
                // now is the replay's own.
                let continued = self.hooked_git_with_env(
                    &["rebase", "--continue"],
                    &[("GIT_EDITOR", OsString::from("true"))],
                )?;
                // rc != 0 with a *fresh* conflict set is the parked-replay answer (the
                // pre-flight proved the index had no conflicts before any spawn, so any
                // conflict now is the replay's own). The `rebase_parked()` half of the
                // failure condition covers the mirror anomaly — rc 0 while the
                // sequencer still owns HEAD and nothing conflicts: `--continue` cannot
                // honestly exit 0 mid-sequence, and reporting success would strand the
                // user inside a sequencer the UI was told had finished.
                let replay_conflicted = self.index_conflict_count()? > 0;
                if !replay_conflicted && (!continued.success || self.rebase_parked()) {
                    return Err(self.drop_rebase_refusal(continued, &hex));
                }
                self.refresh_index()?;
                Ok(DropChanges {
                    route: DropRoute::RebaseAmend,
                    paths: expanded,
                    // `above` commits sat on top of the target; all of them got new
                    // ids whether the sequence finished or parked mid-replay (the
                    // banner reports the parked one).
                    replayed: tail.above,
                })
            }
        }
    }

    fn cherry_pick(
        &mut self,
        id: Oid,
        no_commit: bool,
        mainline: Option<usize>,
    ) -> Result<(), GitError> {
        // Same shape as `revert_commit`, and for the same measured reason (D87 ②):
        // `git cherry-pick <merge>` refuses with rc 128 unless `-m` names a parent,
        // and the parent it would have needed is a fact about the repository, not a
        // preference we may guess. `--no-edit` is deliberately absent — unlike revert,
        // cherry-pick edits only when asked (`-e`), so there is nothing to suppress.
        let hex = id.to_hex();
        let parents = self.parent_count(id)?;
        let plan = Plan::decide(parents, mainline);
        if let Some(refusal) = plan.refusal() {
            return Err(refusal.to_git_error());
        }
        let mut args = vec!["cherry-pick".to_string()];
        if no_commit {
            args.push("--no-commit".to_string());
        }
        args.extend(plan.mainline_argv());
        args.push(hex);
        let args = self.policy_argv(args);
        let outcome = self.run_git_process(&args, &[], None)?;
        self.succeed_or_conflict(
            outcome,
            crate::ports::E_CHERRY_PICK_FAILED,
            "cherry_pick.failed",
        )
    }

    fn merge(
        &mut self,
        target: Oid,
        no_ff: bool,
        message: Option<&str>,
    ) -> Result<MergeOutcome, GitError> {
        let target_oid = domain_oid_to_git(target);
        let before = self.head_id()?;
        let hex = target.to_hex();
        let mut args = vec!["merge"];
        if no_ff {
            args.push("--no-ff");
        }
        match message {
            Some(message) => {
                args.push("-m");
                args.push(message);
            }
            None => args.push("--no-edit"),
        }
        args.push(&hex);
        let args = self.policy_args(&args);
        let outcome = self.git(&args)?;
        if outcome.success {
            let head = self.head_id()?.ok_or_else(|| {
                GitError::new(crate::ports::E_MERGE_FAILED, "merge.failed")
                    .with_context("unborn HEAD")
            })?;
            if head == target_oid {
                return Ok(MergeOutcome::FastForward { head: target });
            }
            // Nothing moved: "Already up to date" is a fast-forward to here.
            if Some(head) == before {
                return Ok(MergeOutcome::FastForward {
                    head: git_oid_to_domain(head),
                });
            }
            return Ok(MergeOutcome::Merged {
                commit: git_oid_to_domain(head),
            });
        }
        if self.index_has_conflicts()? {
            return Ok(MergeOutcome::Conflicts {
                count: self.index_conflict_count()?,
            });
        }
        Err(outcome.failure(crate::ports::E_MERGE_FAILED, "merge.failed"))
    }

    fn rebase_onto(
        &mut self,
        upstream: Oid,
        new_base: Option<Oid>,
        todo: Option<&str>,
    ) -> Result<(), GitError> {
        let outcome = match todo {
            Some(todo) => self.run_interactive_rebase(
                RebaseStart::Parent(domain_oid_to_git(upstream)),
                new_base.map(domain_oid_to_git),
                todo,
                None,
            )?,
            None => {
                let mut args = vec!["rebase".to_string()];
                if let Some(base) = new_base {
                    args.push("--onto".to_string());
                    args.push(base.to_hex());
                }
                args.push(upstream.to_hex());
                let args = self.policy_argv(args);
                self.run_git_process(&args, &[("GIT_EDITOR", OsString::from("true"))], None)?
            }
        };
        self.succeed_or_conflict(outcome, crate::ports::E_REBASE_FAILED, "rebase.failed")
    }

    fn rebase_continue(&mut self) -> Result<(), GitError> {
        self.rebase_step("--continue")
    }

    fn rebase_skip(&mut self) -> Result<(), GitError> {
        self.rebase_step("--skip")
    }

    fn rebase_abort(&mut self) -> Result<(), GitError> {
        let outcome = self.git_with_env(
            &["rebase", "--abort"],
            &[("GIT_EDITOR", OsString::from("true"))],
        )?;
        outcome.into_result(crate::ports::E_REBASE_FAILED, "rebase.failed")
    }

    /// Resolve conflicts by removing the path — the removal twin of
    /// [`Self::mark_resolved`], and deliberately not a flag on it.
    ///
    /// Three decisions, each resting on a measurement rather than on git's docs:
    ///
    /// 1. **Plain `git rm`, never `git rm -f`.** On the two states this lane
    ///    accepts, the forms are indistinguishable — `.tmp/rmlane-1212/out7.log`,
    ///    fresh repo per case, surviving copy carrying extra uncommitted edits:
    ///    `UD` (stages 1+2) and `DU` (stages 1+3) both give `rc=0`, then
    ///    `ls-files -u` empty, `ls-files -s` empty, worktree `gone`, and
    ///    `MERGE_HEAD` still present so the merge continues to need a continue.
    ///    The difference appears on a path that is *not* conflicted: with an
    ///    unstaged edit, plain `rm` refuses `rc=1` ("the following file has
    ///    local modifications … use -f to force removal") and the file is
    ///    `PRESENT` afterwards, while `-f` returns `rc=0` and the file is
    ///    `gone` (`.tmp/rmlane-1212/out6.log`, D2-plain / D2-forced). Both forms
    ///    satisfy the contract on the allowed inputs, so the choice is made on
    ///    behaviour under a *guard failure*, and "refused, data intact" is the
    ///    only acceptable answer there. An earlier note in
    ///    [`crate::domain::change::RemoveAction`] recorded `-f` as "measured
    ///    identical anyway"; that was true of the conflicted arms it had probed
    ///    and is not true in general — see the ⑥ clause of the DESIGN discussion
    ///    entry for this round.
    /// 2. **`--` plus the D38 literal prefix**, exactly as in
    ///    [`Self::mark_resolved`]: a widened pathspec here would delete a
    ///    neighbouring file, which is worse than staging one.
    /// 3. **One spawn for all paths**, matching `mark_resolved`; `git rm` prints
    ///    one `rm '<path>'` line per path and reports the first problem, and
    ///    partial application is not a thing on this command (a refusal leaves
    ///    every path untouched, which is what D2 above measures).
    ///
    /// The gate itself lives in [`Self::unmerged_stage_set`] and in the session;
    /// this method refuses before spawning because the refusal is about the
    /// repository's state, not about the caller's trustworthiness.
    fn resolve_by_removal(&mut self, paths: &[RepoPath]) -> Result<(), GitError> {
        if paths.is_empty() {
            return Ok(());
        }
        let workdir = self.workdir()?;
        let stages = self.unmerged_stage_states()?;
        let mut args = vec!["rm".to_string(), "--".to_string()];
        for path in paths {
            // Same hostile-path guard as every other write that reaches git.
            worktree_path(workdir, path)?;
            let state = stages
                .get(path.as_str().as_bytes())
                .copied()
                .ok_or_else(|| {
                    GitError::new(
                        crate::ports::E_STAGE_FAILED,
                        "conflict.removal_not_unmerged",
                    )
                    .with_context(path.as_str())
                })?;
            if state.removal_policy()
                != crate::domain::change::RemoveAction::RemovesWithWorktreeDelete
            {
                return Err(GitError::new(
                    crate::ports::E_STAGE_FAILED,
                    "conflict.removal_blocked",
                )
                .with_context(format!("{} ({})", path.as_str(), state.code())));
            }
            args.push(format!("{PATHSPEC_LITERAL}{}", path.as_str()));
        }
        self.run_git_process(&args, &[], None)?
            .into_result(crate::ports::E_STAGE_FAILED, "stage.failed")
    }

    fn mark_resolved(&mut self, paths: &[RepoPath]) -> Result<(), GitError> {
        if paths.is_empty() {
            return Ok(());
        }
        let workdir = self.workdir()?;
        // `-A` also stages the deletion of a delete/delete or delete/modify
        // conflict, where plain `git add` would reject the missing path.
        let mut args = vec!["add".to_string(), "-A".to_string(), "--".to_string()];
        for path in paths {
            // Reuse the worktree guard so a hostile path never reaches git.
            worktree_path(workdir, path)?;
            // The D38 prefix, because `-A` turns a widened pathspec into a *staged*
            // change: measured on git 2.56.0.windows.2 (`.tmp/verget/probe20.log` W3),
            // `add -A -- a[1].txt` staged `a1.txt` as well, while
            // `add -A -- ':(literal)a[1].txt'` staged only the one path. Without the
            // prefix, marking one conflict resolved would silently stage a neighbouring
            // file the user never touched — and this is the one lane whose whole job is
            // to say "this path, and only this path, is settled now".
            args.push(format!("{PATHSPEC_LITERAL}{}", path.as_str()));
        }
        self.run_git_process(&args, &[], None)?
            .into_result(crate::ports::E_STAGE_FAILED, "stage.failed")
    }

    /// Refuses paths the repository does not own before spawning, from the same
    /// oracle the preview uses ([`patch::path_outside_repository`]) — otherwise
    /// Preview would promise a refusal while Apply asks git, whose own answer
    /// both depends on what already exists on disk and can be switched off by
    /// configuration the repository itself controls.
    fn apply_patch(&mut self, patch: &str, cached: bool, three_way: bool) -> Result<(), GitError> {
        let kinds = patch_path_kinds(patch);
        let outside = patch::outside_repository_paths(kinds.keys().map(String::as_str));
        if !outside.is_empty() {
            return Err(GitError::new(
                crate::ports::E_PATCH_OUTSIDE_REPOSITORY,
                "patch.outside_repository",
            )
            .with_context(outside.join(", ")));
        }
        let mut args = vec!["apply".to_string()];
        if cached {
            args.push("--cached".to_string());
        }
        if three_way {
            args.push("--3way".to_string());
        }
        args.push("-".to_string());
        // The patch goes over stdin: an argument array cannot carry arbitrary
        // patch text reliably and a temp file would race with worktree watchers.
        self.run_git_process(&args, &[], Some(patch.as_bytes()))?
            .into_result(crate::ports::E_PATCH_FAILED, "patch.failed")
    }

    /// Read-only preview of `apply_patch` (DESIGN.md 2.14.3 "预览"). Hard
    /// requirement, not a convention: every spawn below passes a check-only
    /// flag (`--check`/`--numstat`/`--summary`), so nothing can touch the
    /// worktree or the index — the UI shows this verdict right before asking
    /// to write. Spawn plan (all behaviors verified by the tests in this
    /// module against git 2.56):
    ///
    /// 0. paths the repository does not own are refused from the patch text
    ///    alone, before any spawn — see [`patch::path_outside_repository`] for
    ///    why the engine, not git, answers that question;
    /// 1. one combined `apply --numstat -z --summary --check` run (plus the
    ///    caller's `--cached`/`--3way`) carries the whole-patch verdict, the
    ///    per-file counts and the summary block at the price of a single
    ///    spawn;
    /// 2. exit 1 (refusal) re-reads the file rows with `--numstat -z --summary`
    ///    without `--check`, because a refused `--check` run prints *no* numstat
    ///    at all (verified on 2.56), and adds `--reverse --check`; if that
    ///    passes the patch is already applied;
    /// 3. only when the caller did *not* tick 3-way, a `--check --3way` probe
    ///    decides `NeedsThreeWay`. The happy path pays neither extra spawn.
    ///
    /// The empty probe is deliberately *not* `--allow-empty` (see
    /// [`crate::domain::patch::NO_VALID_PATCHES_MARK`]).
    fn preview_patch(
        &mut self,
        patch: &str,
        cached: bool,
        three_way: bool,
    ) -> Result<PatchPreview, GitError> {
        // Rename old paths survive only in the patch headers (`-z` numstat rows
        // carry the new path alone), so the kinds map is the single source.
        let kinds = patch_path_kinds(patch);
        let outside = patch::outside_repository_paths(kinds.keys().map(String::as_str));
        if !outside.is_empty() {
            return Ok(PatchPreview {
                verdict: PatchVerdict::Rejected,
                files: rejected_files(&kinds, &outside),
                cached,
                summary: Vec::new(),
            });
        }
        let mut args = vec![
            "apply".to_string(),
            "--numstat".to_string(),
            "-z".to_string(),
            "--summary".to_string(),
            "--check".to_string(),
        ];
        if cached {
            args.push("--cached".to_string());
        }
        if three_way {
            args.push("--3way".to_string());
        }
        args.push("-".to_string());
        let outcome = self.run_git_process(&args, &[], Some(patch.as_bytes()))?;
        let (records, summary) = split_z_numstat_summary(&outcome.stdout);
        // `--check --3way` exits 0 even when the merge will leave conflict
        // markers ("Applied patch to 'x' with conflicts."), so `success`
        // alone is not enough for Clean even on this lane (verified on 2.56).
        let clean = outcome.success && !three_way_reports_conflicts(&outcome.stderr);
        if clean {
            return Ok(PatchPreview {
                verdict: PatchVerdict::Clean,
                files: preview_files(&kinds, &records, PatchFileStatus::Applies, &[]),
                cached,
                summary,
            });
        }
        if !outcome.success && outcome.stderr.contains(patch::NO_VALID_PATCHES_MARK) {
            // git prints this mark for input with no patch text at all (and,
            // indistinguishably for git, for text it never recognised as a
            // diff); either way there is nothing to apply.
            return Ok(PatchPreview {
                verdict: PatchVerdict::Empty,
                files: Vec::new(),
                cached,
                summary: Vec::new(),
            });
        }
        // A successful run that still reported "with conflicts." only happens
        // with --3way ticked (exit 0 despite the markers, verified on 2.56):
        // the merge resolves to conflict *content*, which plain applying
        // would refuse — this is a Conflict, never Clean, and never the
        // Rejected lane (exit code 0 is not fatal).
        if outcome.success {
            let conflicts = three_way_conflict_paths(&outcome.stderr);
            return Ok(PatchPreview {
                verdict: PatchVerdict::Conflict,
                files: preview_files(&kinds, &records, PatchFileStatus::Unknown, &conflicts),
                cached,
                summary,
            });
        }
        // The exit-code distinction `GitOutcome::code` exists for: exit 1 is a
        // refusal ("patch does not apply", possibly a conflict), every other
        // non-zero status is fatal input trouble. Measured on git 2.56 with the
        // flags above: a corrupt hunk count exits 128 (`error: corrupt patch at
        // <stdin>:N`), as does every path git itself considers unsafe
        // (`error: invalid path '…'`) — the shapes step 0 already claims, so
        // reaching this arm with 128 means text git could not parse at all.
        // Out-of-repo paths are *not* reliably 128: an escaping path whose
        // external target is absent exits 1 instead, which is exactly why the
        // refusal arm tests for the patch text first rather than on the code.
        if outcome.code != 1 {
            return Ok(PatchPreview {
                verdict: PatchVerdict::Rejected,
                files: preview_files(&kinds, &records, PatchFileStatus::Unknown, &[]),
                cached,
                summary,
            });
        }
        let conflicts = conflict_paths_from_stderr(&outcome.stderr);
        // A *refused* `--check` run prints no numstat at all (verified on 2.56):
        // stdout is empty whatever the patch touches. `--numstat` without
        // `--check` parses the patch against the same target and prints the
        // rows — and it is itself a read-only lane (the tests below assert
        // `git status --porcelain` byte-identity around this exact call).
        let mut rows = vec![
            "apply".to_string(),
            "--numstat".to_string(),
            "-z".to_string(),
            "--summary".to_string(),
        ];
        if cached {
            rows.push("--cached".to_string());
        }
        let refilled = self.run_git_process(&rows, &[], Some(patch.as_bytes()))?;
        let (records, summary) = split_z_numstat_summary(&refilled.stdout);
        // "Is the change already in the target?" is worth one spawn on this
        // refusal lane (never on the happy path), and the answer is useful
        // whether or not 3-way was ticked. `--3way` stays out of it: reversing
        // is a plain-text question, and git's 3-way reverse asks a different
        // one.
        let mut reverse = vec![
            "apply".to_string(),
            "--reverse".to_string(),
            "--check".to_string(),
        ];
        if cached {
            reverse.push("--cached".to_string());
        }
        if self
            .run_git_process(&reverse, &[], Some(patch.as_bytes()))?
            .success
        {
            return Ok(PatchPreview {
                verdict: PatchVerdict::Conflict,
                files: preview_files(&kinds, &records, PatchFileStatus::AlreadyApplied, &[]),
                cached,
                summary,
            });
        }
        // 3-way was already inside the first run when the caller ticked the
        // box, so the "enabling 3-way would fix this" offer only exists for
        // the unticked case — and only when the probe really resolves the
        // patch *without* leaving conflict markers.
        if !three_way {
            let mut probe = vec![
                "apply".to_string(),
                "--check".to_string(),
                "--3way".to_string(),
            ];
            if cached {
                probe.push("--cached".to_string());
            }
            let rescue = self.run_git_process(&probe, &[], Some(patch.as_bytes()))?;
            if rescue.success && !three_way_reports_conflicts(&rescue.stderr) {
                return Ok(PatchPreview {
                    verdict: PatchVerdict::NeedsThreeWay,
                    files: preview_files(&kinds, &records, PatchFileStatus::Unknown, &conflicts),
                    cached,
                    summary,
                });
            }
        }
        Ok(PatchPreview {
            verdict: PatchVerdict::Conflict,
            files: preview_files(&kinds, &records, PatchFileStatus::Unknown, &conflicts),
            cached,
            summary,
        })
    }

    fn reword(&mut self, id: Oid, message: &str) -> Result<(), GitError> {
        let target = domain_oid_to_git(id);
        let commit = self.find_commit(id)?;
        // The same pre-flight `drop_commit_paths` documents: a non-HEAD reword spawns
        // `rebase -i`, and every state the sequencer damages (dirty index, dirty work
        // tree, conflicts, merges in range, a live sequencer at whose stop
        // `commit --amend` rewrites somebody else's commit — probe102 CASE B) is
        // refused before any spawn. One decision in `domain::history` serves all three
        // lanes so no dialog can promise what the next click cannot deliver. The one
        // walk doubles as the reword todo's oid list below.
        let head = self.head_id()?;
        let raw = match head {
            Some(head) => {
                self.ancestor_chain(head, target, crate::ports::E_REWORD_FAILED, "reword.failed")?
            }
            None => Vec::new(),
        };
        let chain = match head {
            Some(_) => {
                self.replay_chain(&raw, target, crate::ports::E_REWORD_FAILED, "reword.failed")?
            }
            None => Vec::new(),
        };
        let state = self.rewrite_state()?;
        // A HEAD reword rebuilds the commit through libgit2 and reads or writes
        // neither index nor work tree, so uncommitted content is not this lane's
        // business — exactly the exemption `RewriteState::head_reword` encodes.
        let head_reword = head == Some(target);
        let state = if head_reword {
            RewriteState::head_reword(state.operation_live)
        } else {
            state
        };
        if let Some(refusal) = rewrite_refusal(RewriteKind::Reword, head.is_some(), &chain, state) {
            return Err(Self::rewrite_refusal_error(refusal));
        }
        if head_reword {
            let tree = commit.tree().map_err(commit_error)?;
            let parents: Vec<Commit<'_>> = commit.parents().collect();
            let parent_refs: Vec<&Commit<'_>> = parents.iter().collect();
            let author = signature_from_git(&commit.author())?;
            // Reword keeps the author line but stamps the committer with the
            // current identity, matching `git commit --amend` (2.11.4).
            let committer = signature_to_git(&self.identity()?)?;
            let rewritten = self
                .repo
                .commit(None, &author, &committer, message, &tree, &parent_refs)
                .map_err(commit_error)?;
            return self.move_head(rewritten);
        }
        // The pre-flight refused an unborn HEAD (`RewriteRefusal::Unborn`), so this
        // line is only reached when a chain exists — and `raw`, its oid twin, is
        // the walk the todo below reads instead of a second `revwalk`.
        let _ = head.expect("`rewrite_refusal` returned Unborn for an unborn HEAD above");
        let todo = rewrite_todo(&raw, target, "reword");
        let start = rebase_start(&commit, crate::ports::E_REWORD_FAILED, "reword.failed")?;
        let outcome = self.run_interactive_rebase(start, None, &todo, Some(message))?;
        self.succeed_or_conflict(outcome, crate::ports::E_REWORD_FAILED, "reword.failed")
    }

    fn drop_commit(&mut self, id: Oid) -> Result<(), GitError> {
        let target = domain_oid_to_git(id);
        let commit = self.find_commit(id)?;
        // The shared pre-flight (see `drop_commit_paths` for the probes behind each
        // answer). It replaces the earlier context-only "cannot drop the root commit"
        // line: the repository's only commit is now `RewriteRefusal::OnlyCommit`
        // (`drop.only_commit`), a merge anywhere in the replay range — the HEAD tip
        // included, where `reset --hard` onto the first parent would silently drop the
        // merged branch — is `drop.merge_in_history`, and dirty/conflicted/live states
        // refuse before any writer spawns. One walk serves both consumers — the
        // `ChainEntry` facts here and the drop todo's oid list below — so the
        // range is read once, not once per question.
        let head = self.head_id()?;
        let raw = match head {
            Some(head) => {
                self.ancestor_chain(head, target, crate::ports::E_DROP_FAILED, "drop.failed")?
            }
            None => Vec::new(),
        };
        let chain = match head {
            Some(_) => {
                self.replay_chain(&raw, target, crate::ports::E_DROP_FAILED, "drop.failed")?
            }
            None => Vec::new(),
        };
        if let Some(refusal) = rewrite_refusal(
            RewriteKind::Drop,
            head.is_some(),
            &chain,
            self.rewrite_state()?,
        ) {
            return Err(Self::rewrite_refusal_error(refusal));
        }
        // The pre-flight refused an unborn HEAD (`RewriteRefusal::Unborn`), so this
        // line is only reached when a chain exists.
        let head = head.expect("`rewrite_refusal` returned Unborn for an unborn HEAD above");
        if head == target {
            let parent = commit
                .parent_id(0)
                .map_err(|error| mapped(error, crate::ports::E_DROP_FAILED, "drop.failed"))?;
            // Dropping HEAD needs no rebase: a hard reset to HEAD^ is exact. The
            // parent exists because `OnlyCommit` refused the parentless case above.
            let parent_hex = parent.to_string();
            return self
                .git(&["reset", "--hard", &parent_hex])?
                .into_result(crate::ports::E_DROP_FAILED, "drop.failed");
        }
        let todo = rewrite_todo(&raw, target, "drop");
        let start = rebase_start(&commit, crate::ports::E_DROP_FAILED, "drop.failed")?;
        let outcome = self.run_interactive_rebase(start, None, &todo, None)?;
        self.succeed_or_conflict(outcome, crate::ports::E_DROP_FAILED, "drop.failed")
    }

    fn set_identity(
        &mut self,
        name: &str,
        email: &str,
        scope: crate::ports::IdentityScope,
    ) -> Result<(), GitError> {
        let path = match scope {
            crate::ports::IdentityScope::Repository => self.repo.commondir().join("config"),
            crate::ports::IdentityScope::Global => global_config_path()?,
        };
        if !path.exists() {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| GitError::io(format!("config dir: {error}")))?;
            }
            std::fs::write(&path, b"")
                .map_err(|error| GitError::io(format!("config file: {error}")))?;
        }
        let mut config = git2::Config::open(&path)
            .map_err(|error| mapped(error, crate::ports::E_CONFIG_FAILED, "config.failed"))?;
        config
            .set_str("user.name", name)
            .map_err(|error| mapped(error, crate::ports::E_CONFIG_FAILED, "config.failed"))?;
        config
            .set_str("user.email", email)
            .map_err(|error| mapped(error, crate::ports::E_CONFIG_FAILED, "config.failed"))?;
        Ok(())
    }

    fn set_branch_target(&mut self, name: &str, target: Oid) -> Result<(), GitError> {
        let reference_name = format!("refs/heads/{name}");
        let mut reference = self.repo.find_reference(&reference_name).map_err(|error| {
            GitError::new(crate::ports::E_BRANCH_NOT_FOUND, "branch.not_found")
                .with_context(format!("{name}: {}", error.message()))
        })?;
        reference
            .set_target(domain_oid_to_git(target), "ai-git: undo")
            .map_err(|error| mapped(error, crate::ports::E_UNDO_FAILED, "undo.failed"))?;
        Ok(())
    }

    fn continue_operation(&mut self, message: Option<&str>) -> Result<Oid, GitError> {
        if self.index_conflict_count()? > 0 {
            return Err(GitError::new(
                crate::ports::E_CONFLICTS_REMAIN,
                "operation.conflicts_remaining",
            ));
        }
        let git_dir = self.repo.path();
        // Every arm below makes a commit, so every one is a hook-bearing verb and goes
        // through the policy helpers. This is the generic 继续 button, i.e. the lane that
        // finishes whatever operation the user is parked in — the four arms are the four
        // sequencer states, measured one by one in out2/out3 (each silenced to an empty
        // marker list by `-c core.hooksPath=` at rc 0).
        let outcome =
            if git_dir.join("rebase-merge").exists() || git_dir.join("rebase-apply").exists() {
                self.hooked_git_with_env(
                    &["rebase", "--continue"],
                    &[("GIT_EDITOR", OsString::from("true"))],
                )?
            } else if git_dir.join("MERGE_HEAD").exists() {
                match message {
                    Some(message) if !message.trim().is_empty() => {
                        self.hooked_git(&["commit", "-m", message])?
                    }
                    _ => self.hooked_git(&["commit", "--no-edit"])?,
                }
            } else if git_dir.join("CHERRY_PICK_HEAD").exists() {
                self.hooked_git_with_env(
                    &["cherry-pick", "--continue"],
                    &[("GIT_EDITOR", OsString::from("true"))],
                )?
            } else if git_dir.join("REVERT_HEAD").exists() {
                self.hooked_git_with_env(
                    &["revert", "--continue"],
                    &[("GIT_EDITOR", OsString::from("true"))],
                )?
            } else {
                return Err(GitError::new(
                    crate::ports::E_NO_OPERATION,
                    "operation.none",
                ));
            };
        if !outcome.success {
            return Err(
                outcome.failure(crate::ports::E_CONTINUE_FAILED, "operation.continue_failed")
            );
        }
        let head = self.git(&["rev-parse", "HEAD"])?;
        if !head.success {
            return Err(head.failure(crate::ports::E_CONTINUE_FAILED, "operation.continue_failed"));
        }
        Oid::from_hex(head.stdout.trim())
            .map_err(|_| GitError::io(format!("unexpected git output: {}", head.stdout)))
    }

    /// 「取得此版本」 (2.11.4): the one system-git spawn this lane needs, and the
    /// only place in this file that classifies a failure rather than reporting it.
    ///
    /// The argv and the stdin payload are built by the pure lane
    /// ([`restore::restore_argv`] / [`restore::pathspec_input`]), which carries the
    /// measured reasons for `--worktree`, `-c core.hooksPath=`, stdin pathspecs and
    /// the `:(literal)` prefix; this method adds no flags of its own. What is
    /// decided *here* is only what a non-zero exit means, because the port contract
    /// ([`crate::ports::GitWrite::restore_from_commit`]) forbids two things an
    /// exit-code branch would naturally say: that nothing was written, and that the
    /// write can be undone.
    ///
    /// Measured on git 2.56.0.windows.2 (`.tmp/verget/probe*.log`), the exit codes
    /// do not partition by class, so the classifier runs first and an oracle
    /// resolves the rest:
    ///
    /// | situation                                       | exit | answer                    |
    /// |-------------------------------------------------|------|---------------------------|
    /// | batch written                                   | 0    | `Ok(())`                  |
    /// | a pathspec the source commit does not hold      | 1    | `E_PATHSPEC_NO_MATCH`     |
    /// | `--source` resolves to nothing                  | 128  | `E_UNKNOWN_REVISION`      |
    /// | another process holds `.git/index.lock`         | 128  | `E_INDEX_LOCK`            |
    /// | a blob vanished from the object store           | 255  | `E_RESTORE_INCOMPLETE`    |
    ///
    /// Exit 128 is shared by the revision failure (probe23 X3) and the index lock
    /// (probe34 Z4), which is why [`errorscan::classify`] — command-neutral, and the
    /// only classifier in this project that knows git's lock wording — gets the
    /// first look. Anything it cannot name is settled by asking git a question that
    /// has no wording to misread: `cat-file -e <oid>^{commit}` (probe34 O1/O2/O3:
    /// exit 0 for a commit, non-zero for a tree, a garbage oid and a commit that
    /// does not exist in this repository). If the commit is there, the batch's
    /// pathspecs are what git objected to; if it is not, the row the user clicked no
    /// longer names a commit. Matching git's sentence for either answer is not an
    /// option (4.10: stderr is locale-dependent and user-visible text is i18n keys).
    ///
    /// Everything else — probe35 P1's exit 255 above all — is reported as an
    /// *incomplete* write rather than a refusal, because that is what was measured:
    /// the neighbours of the unreadable blob had already been rewritten. Nothing in
    /// this method may claim the worktree is unchanged, and nothing offers a way
    /// back: the lane moves no refs, so there is no reflog entry to undo (2.9.4),
    /// which the message states as a limit rather than hiding.
    fn restore_from_commit(&mut self, request: &restore::RestoreRequest) -> Result<(), GitError> {
        if request.paths.is_empty() {
            // Defence in depth, not the user's path. The session answers
            // `RestoreDecision::EmptySelection` before it calls here, and git's own guard
            // is a crash message (`fatal: you must specify path(s) to restore`, probe23
            // X2, exit 128 with nothing written). The reason to repeat the check *here*
            // is that this is the last place holding the payload: an empty pathspec file
            // is the one input whose wrong answer means "every path in the repository",
            // and a future caller that forgets the pre-flight must not inherit that
            // meaning. Checked before building argv so a refusal cannot leave a
            // half-spawned child.
            return Err(GitError::new(
                crate::ports::E_RESTORE_EMPTY_SCOPE,
                "restore.nothing_selected",
            ));
        }
        let argv = restore::restore_argv(request);
        let payload = restore::pathspec_input(&request.paths);
        let outcome = self.run_git_process(&argv, &[], Some(&payload))?;
        if outcome.success {
            // No index reload. probe36 compared `.git/index` before and after a
            // successful `restore --worktree`: byte-identical, mtime unchanged. A
            // reload here would cost a full index read on the common path and would
            // imply the write may have invalidated it, which the measurement
            // disproves. (The stale-status rows users notice afterwards — a size or
            // mtime the kernel still reports — are a refresh problem for the read
            // lane, not a corruption problem for this one.)
            return Ok(());
        }
        let context = outcome.context();
        let diagnosis = errorscan::classify(
            &GitFailure::new(outcome.code, outcome.stderr.as_bytes())
                .with_stdout(outcome.stdout.as_bytes()),
        );
        if diagnosis == errorscan::Diagnosis::IndexLock {
            // The one failure that *proves* another process had the repository open, so
            // the cached in-memory index is stale by construction (probe34 Z4). Reloaded
            // before returning: the next read the app serves must not be the snapshot
            // that predates the other writer.
            self.refresh_index()?;
        }
        if !matches!(diagnosis, errorscan::Diagnosis::Unknown { .. }) {
            // The `E_OK`/`E_GIT_FAILED` substitution that
            // [`crate::adapters::cli`]’s `GitOutput::failure` needs is not needed here:
            // `Success` is unreachable because this branch only runs on a non-zero exit
            // (errorscan rule 1), and `Unknown` is excluded above.
            return Err(
                GitError::new(diagnosis.error_code(), diagnosis.message_key())
                    .with_context(context)
                    .with_recovery(diagnosis.recovery()),
            );
        }
        // Unnamed failure: ask git whether the source commit exists instead of
        // reading its prose. Only reachable after the classifier declined, so the
        // index-lock and long-path cases never spend this spawn.
        let probe = self.git(&[
            "cat-file",
            "-e",
            &format!("{}^{{commit}}", request.commit.to_hex()),
        ])?;
        if !probe.success {
            return Err(
                GitError::new(crate::ports::E_UNKNOWN_REVISION, "revision.unknown")
                    .with_context(format!("{}: {context}", request.commit.to_hex())),
            );
        }
        if outcome.code == 1 {
            // Commit present, classifier silent, git's own pathspec-shaped exit: the
            // batch names a path the pre-flight no longer agrees about (a race with a
            // prune, or a selection that outlived the commit it came from). Safe —
            // measured all-or-nothing (probe23 X1, probe24 Y3) — and actionable: the
            // caller re-runs the read lane and shows what is missing.
            return Err(
                GitError::new(crate::ports::E_PATHSPEC_NO_MATCH, "pathspec.no_match")
                    .with_context(context),
            );
        }
        Err(
            GitError::new(crate::ports::E_RESTORE_INCOMPLETE, "restore.incomplete")
                .with_context(context),
        )
    }

    fn abort_operation(&mut self) -> Result<(), GitError> {
        let git_dir = self.repo.path();
        let args: &[&str] =
            if git_dir.join("rebase-merge").exists() || git_dir.join("rebase-apply").exists() {
                &["rebase", "--abort"]
            } else if git_dir.join("MERGE_HEAD").exists() {
                &["merge", "--abort"]
            } else if git_dir.join("CHERRY_PICK_HEAD").exists() {
                &["cherry-pick", "--abort"]
            } else if git_dir.join("REVERT_HEAD").exists() {
                &["revert", "--abort"]
            } else {
                return Err(GitError::new(
                    crate::ports::E_NO_OPERATION,
                    "operation.none",
                ));
            };
        self.git(args)?
            .into_result(crate::ports::E_ABORT_FAILED, "operation.abort_failed")
    }
}

/// Drain one child pipe to end on its own thread and hand back everything it read.
///
/// Every deadline spawn in this adapter uses this instead of collecting output after
/// `wait`, and it lives at module level so there is one such rule rather than one per
/// spawn: a bounded child whose output nobody drains cannot be bounded, because the
/// child blocks writing as soon as the pipe is full and the deadline then fires on a
/// process that was merely waiting for room. Reading to end is also the only way to
/// keep the output at all — what a killed child leaves in a full pipe is lost.
///
/// A read error is a truncated report, not a failed command: the exit status stays the
/// authority on whether the child succeeded, so nothing here propagates it.
fn drain_pipe<R>(pipe: Option<R>) -> std::thread::JoinHandle<Vec<u8>>
where
    R: std::io::Read + Send + 'static,
{
    std::thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = std::io::Read::read_to_end(&mut pipe, &mut buffer);
        }
        buffer
    })
}

/// The report for a hook that outlived [`HOOK_DEADLINE`].
///
/// A different key from a refusal on purpose: a hook that ran and objected needs "read
/// what it said and fix the work", while a hook that never finished needs "wait longer
/// or stop running hooks" — and its output may be empty, so advice pointing at it would
/// send the user to look for something that isn't there
/// ([`crate::ports::E_HOOK_TIMEOUT`] records the split).
///
/// The bound travels in `context` rather than in the sentence: the generic error surface
/// interpolates only `{{context}}`, so a `{{seconds}}` placeholder would render
/// literally in one of the two locales. The user-facing copy stays free of the number
/// because a deadline is a fact about this product, not something the user can act on
/// differently once they know it.
fn hook_timeout_error(args: &[String], outcome: &GitOutcome) -> GitError {
    GitError::new(crate::ports::E_HOOK_TIMEOUT, "commit.hook_timeout").with_context(format!(
        "git {} did not finish within {}s: {}",
        args.join(" "),
        HOOK_DEADLINE.as_secs(),
        outcome.context()
    ))
}

fn global_config_path() -> Result<std::path::PathBuf, GitError> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from)
        .ok_or_else(|| {
            GitError::new(crate::ports::E_CONFIG_FAILED, "config.failed")
                .with_context("no HOME/USERPROFILE")
        })?;
    let standard = home.join(".gitconfig");
    if standard.exists() {
        return Ok(standard);
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        let xdg_path = std::path::PathBuf::from(xdg).join("git").join("config");
        if xdg_path.exists() {
            return Ok(xdg_path);
        }
    }
    Ok(standard)
}

/// git launches the sequence/message editor through its own `sh` on Windows, so
/// a POSIX script that copies our prepared file over `$1` is portable: the
/// executable bit only matters on Unix, where the same script is chmod 0755.
const SEQUENCE_EDITOR_SCRIPT: &str = "#!/bin/sh\ncat \"$AI_GIT_TODO\" > \"$1\"\n";
const MESSAGE_EDITOR_SCRIPT: &str = "#!/bin/sh\ncat \"$AI_GIT_MSG\" > \"$1\"\n";

/// The numstat rows and the summary block of a `-z` `apply --numstat --summary`
/// run. Measured on git 2.56 the layout is *not* the record layout
/// [`patch::parse_numstat_pairs`] expects (`<adds>\t<dels>\0<path>\0`): every
/// row arrives as one NUL-terminated `<adds>\t<dels>\t<path>` (the rename row
/// carries only the new path), and the summary block follows as ordinary
/// newline-separated lines after the last NUL. Splitting on NUL and feeding
/// each row to [`patch::parse_numstat_line`] handles that layout, and it also
/// handles the documented one, whose combined counts field would fail the
/// numeric parse there and drop the row — so a future git that changes layout
/// degrades to "no rows", never to mislabelled paths.
fn split_z_numstat_summary(stdout: &str) -> (Vec<patch::NumstatRow>, Vec<String>) {
    let mut records = Vec::new();
    let mut tail = String::new();
    for chunk in stdout.split('\0') {
        if let Some((adds, dels, path, old)) = patch::parse_numstat_line(chunk) {
            records.push((adds, dels, path, old));
        } else if !chunk.trim().is_empty() {
            // The `--summary` block: NUL splitting leaves its leading-space
            // indentation (what `split_summary` keys on) inside `tail`.
            tail.push_str(chunk);
        }
    }
    let (_, summary) = patch::split_summary(&tail);
    let summary = summary
        .into_iter()
        .take(patch::PREVIEW_SUMMARY_MAX_LINES)
        .collect();
    (records, summary)
}

/// `true` when a `--3way` run reported that the merge leaves conflict markers
/// (`Applied patch to 'x' with conflicts.`) instead of resolving cleanly —
/// git exits 0 for both outcomes (verified on 2.56), so exit status alone
/// cannot distinguish "3-way fixes it" from "3-way merges with markers".
fn three_way_reports_conflicts(stderr: &str) -> bool {
    stderr.contains(" with conflicts.")
}

/// The paths a `--3way` run named as left with conflict markers, from the line
/// shape `Applied patch to '<path>' with conflicts.` (verified on 2.56; the
/// non-conflicting sibling line ends `cleanly.` and never matches).
fn three_way_conflict_paths(stderr: &str) -> Vec<String> {
    const PREFIX: &str = "Applied patch to '";
    const SUFFIX: &str = "' with conflicts.";
    stderr
        .lines()
        .filter_map(|line| line.strip_prefix(PREFIX))
        .filter_map(|line| line.strip_suffix(SUFFIX))
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect()
}

/// The paths git named as refusing in `--check` stderr, from the line shape
/// `error: <path>: patch does not apply` (verified on 2.56, one line per
/// failing file). The companion line `error: patch failed: <path>:<line>`
/// names the same files but cannot be confused with this shape because it does
/// not end in the suffix below.
fn conflict_paths_from_stderr(stderr: &str) -> Vec<String> {
    const PREFIX: &str = "error: ";
    const SUFFIX: &str = ": patch does not apply";
    stderr
        .lines()
        .filter_map(|line| line.strip_prefix(PREFIX))
        .filter_map(|line| line.strip_suffix(SUFFIX))
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect()
}

/// Header facts one `diff --git` section carries, collected line by line and
/// never past the first hunk (`@@`): the rename pair (`rename from`/`rename to`
/// or the brace form of the header line — on the `-z` numstat lane the old
/// path survives nowhere else) and the `--- /dev/null` / `+++ /dev/null`
/// marker lines [`patch::classify_patch_kind`] reads. Git writes `new file
/// mode` *before* `--- /dev/null`, so the markers must be tracked as signals,
/// not searched for in a truncated header buffer.
#[derive(Default)]
struct PatchSection {
    names: Vec<String>,
    rename_from: Option<String>,
    rename_to: Option<String>,
    markers: String,
}

/// Per-path patch metadata read straight from the `diff --git` sections: the
/// change kind the header markers imply and, for renames, the old path. Keyed
/// by every path a section names, so lookups by new path *and* old path hit.
fn patch_path_kinds(
    patch_text: &str,
) -> std::collections::HashMap<String, (patch::PatchChangeKind, Option<String>)> {
    let mut out = std::collections::HashMap::new();
    let mut section: Option<PatchSection> = None;
    let mut record = |section: Option<PatchSection>| {
        let Some(section) = section else { return };
        if section.names.is_empty() {
            return;
        }
        let rename = match (&section.rename_from, &section.rename_to) {
            (Some(from), Some(to)) if from != to => Some((from.clone(), to.clone())),
            _ => brace_rename_pair(&section.names),
        };
        let kind = match &rename {
            Some(_) => patch::PatchChangeKind::Renamed,
            None => patch::classify_patch_kind(&section.markers, None),
        };
        let old_path = rename.as_ref().map(|(from, _)| from.clone());
        for path in section.names {
            out.entry(path).or_insert((kind, old_path.clone()));
        }
    };
    for line in patch_text.lines() {
        if let Some(rest) = line.strip_prefix("diff --git a/") {
            record(section.take());
            // Every spelling a section header can take: plain `a/x b/y` names
            // both sides, the brace form additionally its two expansions.
            section = Some(PatchSection {
                names: section_path_names(rest),
                ..Default::default()
            });
            continue;
        }
        let Some(current) = section.as_mut() else {
            continue;
        };
        if line.starts_with("@@") {
            // Header over; hunk bodies carry no kind or path facts.
            record(section.take());
            continue;
        }
        if let Some(rest) = line.strip_prefix("rename from ") {
            current.rename_from = Some(rest.to_string());
            current.names.push(rest.to_string());
        } else if let Some(rest) = line.strip_prefix("rename to ") {
            current.rename_to = Some(rest.to_string());
            current.names.push(rest.to_string());
        } else if let Some(rest) = line.strip_prefix("--- ") {
            if rest != "/dev/null" {
                current
                    .names
                    .push(rest.strip_prefix("a/").unwrap_or(rest).to_string());
            }
            current.markers.push_str(line);
            current.markers.push('\n');
        } else if let Some(rest) = line.strip_prefix("+++ ") {
            if rest != "/dev/null" {
                current
                    .names
                    .push(rest.strip_prefix("b/").unwrap_or(rest).to_string());
            }
            current.markers.push_str(line);
            current.markers.push('\n');
        }
    }
    record(section.take());
    out
}

/// The `(old, new)` pair the brace form `dir/{old => new}/f` expands to, read
/// off the paths [`section_path_names`] produced. (The `rename from`/`rename
/// to` lines are the primary source; this covers brace headers written without
/// them.) A plain header names one path twice and yields `None`.
fn brace_rename_pair(names: &[String]) -> Option<(String, String)> {
    // The brace expansions are appended after the two raw header sides (which
    // are the *same* string for `diff --git a/P b/P`), so a brace form shows
    // four names whose last two differ; a plain header repeats one path.
    if names.len() >= 4 && names[2] != names[3] {
        Some((names[2].clone(), names[3].clone()))
    } else {
        None
    }
}

/// Every path a `diff --git a/...` tail names: the plain `a/x b/y` form yields
/// both sides; the brace form `dir/{old => new}/f` yields the two expanded
/// full paths (appended, in old/new order).
fn section_path_names(rest: &str) -> Vec<String> {
    let (left, right) = match rest.split_once(" b/") {
        Some(pair) => pair,
        None => return vec![rest.to_string()],
    };
    let mut names = vec![left.to_string(), right.to_string()];
    if let (Some(open), Some(close)) = (left.find('{'), left.find('}')) {
        let prefix = &left[..open];
        let inner = &left[open + 1..close];
        if let Some((old, new)) = inner.split_once(" => ") {
            let suffix = left[close + 1..].trim_start_matches('/');
            let join = |name: &str| -> String {
                let mut out = String::from(prefix);
                out.push_str(name.trim());
                if !suffix.is_empty() {
                    out.push('/');
                    out.push_str(suffix);
                }
                out
            };
            names.push(join(old));
            names.push(join(new));
        }
    }
    names
}

/// Build the per-file rows: one per numstat record (git's own order), with the
/// header-derived change kind and old path, and the fallback status unless git
/// named the path as refusing. When git showed no rows at all (a refused
/// `--check` prints no numstat) but did name refusing files, those files
/// become the rows so a conflict report never silently loses a file.
fn preview_files(
    kinds: &std::collections::HashMap<String, (patch::PatchChangeKind, Option<String>)>,
    records: &[patch::NumstatRow],
    fallback: PatchFileStatus,
    conflicts: &[String],
) -> Vec<PatchFilePreview> {
    let status_for = |path: &str, old: Option<&str>| {
        if conflicts
            .iter()
            .any(|c| c == path || Some(c.as_str()) == old)
        {
            PatchFileStatus::Conflict
        } else if conflicts.is_empty() {
            fallback
        } else {
            PatchFileStatus::Unknown
        }
    };
    let mut files: Vec<PatchFilePreview> = records
        .iter()
        .map(|(adds, dels, path, old)| {
            let (kind, header_old) = kinds
                .get(path)
                .cloned()
                .unwrap_or((patch::PatchChangeKind::Modified, None));
            let old_path = old.clone().or(header_old);
            PatchFilePreview {
                path: path.clone(),
                status: status_for(path, old_path.as_deref()),
                kind: if old_path.is_some() {
                    patch::PatchChangeKind::Renamed
                } else {
                    kind
                },
                old_path,
                additions: *adds,
                deletions: *dels,
            }
        })
        .collect();
    if files.is_empty() {
        files = conflicts
            .iter()
            .map(|path| {
                let (kind, old) = kinds
                    .get(path)
                    .cloned()
                    .unwrap_or((patch::PatchChangeKind::Modified, None));
                PatchFilePreview {
                    path: path.clone(),
                    status: PatchFileStatus::Conflict,
                    kind,
                    old_path: old,
                    additions: None,
                    deletions: None,
                }
            })
            .collect();
    }
    files
}

/// Rows for a patch refused because it targets paths the repository does not
/// own (see [`patch::path_outside_repository`]).
///
/// Different from [`preview_files`] in two ways that matter: there are no
/// `--numstat` rows to hang the verdict on (git never parses the hunks once a
/// path is unsafe, and the engine refuses before asking), and a rename whose
/// both sides escape appears in the map twice — so the side that is only ever an
/// *old* path is dropped rather than rendered as `x → x`, and the surviving row
/// shows the pair like any other rename row.
fn rejected_files(
    kinds: &std::collections::HashMap<String, (patch::PatchChangeKind, Option<String>)>,
    outside: &[String],
) -> Vec<PatchFilePreview> {
    outside
        .iter()
        .filter_map(|path| {
            let (kind, old) = kinds
                .get(path)
                .cloned()
                .unwrap_or((patch::PatchChangeKind::Modified, None));
            if old.as_deref() == Some(path.as_str()) {
                return None;
            }
            Some(PatchFilePreview {
                path: path.clone(),
                kind,
                status: PatchFileStatus::Rejected,
                old_path: old,
                additions: None,
                deletions: None,
            })
        })
        .collect()
}

/// Result of one system-git invocation; stderr is kept for the "show details"
/// affordance only (2.10.4).
struct GitOutcome {
    success: bool,
    /// Raw exit status. `success` alone cannot tell a refusal (exit 1) from a
    /// fatal input error (exit 128), and `preview_patch` needs that difference;
    /// other callers keep using `success`/`into_result` unchanged.
    code: i32,
    stdout: String,
    stderr: String,
    command: String,
}

impl GitOutcome {
    fn context(&self) -> String {
        if self.stderr.is_empty() {
            self.command.clone()
        } else {
            format!("{}: {}", self.command, self.stderr)
        }
    }

    fn failure(self, code: &'static str, message_key: &'static str) -> GitError {
        let context = self.context();
        GitError::new(code, message_key).with_context(context)
    }

    fn into_result(self, code: &'static str, message_key: &'static str) -> Result<(), GitError> {
        if self.success {
            Ok(())
        } else {
            Err(self.failure(code, message_key))
        }
    }
}

/// Where the interactive rebase starts: a parent commit, or the root commit.
enum RebaseStart {
    Parent(git2::Oid),
    Root,
}

/// Scratch directory deleted as soon as the git child has finished with it.
struct TempWorkspace {
    dir: PathBuf,
}

/// Distinguishes the scratch directories one process creates. See
/// [`TempWorkspace::new`] for why the timestamp alone is not enough.
static SCRATCH_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The directory name [`TempWorkspace::new`] creates, split out so the uniqueness
/// rule can be asserted without touching the filesystem.
fn scratch_dir_name(nanos: u128, seq: u64) -> PathBuf {
    PathBuf::from(format!("ai-git-{}-{nanos}-{seq}", std::process::id()))
}

impl TempWorkspace {
    /// Create a directory no other live workspace can name.
    ///
    /// The name carries three parts because each one closes a different collision:
    /// the pid separates processes, the epoch nanoseconds separate the calls one
    /// process makes minutes apart, and the per-process sequence separates the calls
    /// it makes close enough together that the clock reads the same twice. That third
    /// part is the one that matters here. Two callers can be inside this lane at the
    /// same instant: the mutation pool runs `MUTATION_LANE_THREADS` workers
    /// (`app/executors.rs`) so that two *different* repositories can act at once
    /// (4.12.3 「跨仓库可并行」 — same-repo writes are already serialised by the session
    /// mutex), and the test harness runs one thread per core. A shared directory is not merely
    /// untidy: `Drop` calls `remove_dir_all`, so whichever workspace finishes first
    /// deletes the other's `--output=` patch mid-flight (`E_PATCH_FAILED` / 「could not
    /// open … for writing: No such file or directory」, measured as the single
    /// `cargo test` failure of the round-91 full run — unreproducible in isolation,
    /// which is what identified it as a race rather than a wrong assertion).
    ///
    /// `create_dir` rather than `create_dir_all`, for the same reason: `create_dir_all`
    /// succeeds when the name is already taken, which is precisely the sharing this is
    /// meant to forbid. A name that exists now surfaces as an I/O error instead of a
    /// silent handover. Nothing is retried, because the sequence makes the name unique
    /// by construction — a retry budget would only convert a visible failure into a
    /// slow one.
    fn new() -> Result<Self, GitError> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let seq = SCRATCH_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(scratch_dir_name(nanos, seq));
        fs::create_dir(&dir)
            .map_err(|error| GitError::io(format!("{}: {error}", dir.display())))?;
        Ok(Self { dir })
    }

    /// Returns the path in the forward-slash form git's bundled sh resolves on
    /// Windows.
    fn write_file(&self, name: &str, contents: &str) -> Result<String, GitError> {
        let path = self.dir.join(name);
        fs::write(&path, contents)
            .map_err(|error| GitError::io(format!("{}: {error}", path.display())))?;
        Ok(sh_path(&path))
    }

    /// A path inside this workspace that **git** will create.
    ///
    /// Reserved rather than written because the producer is a `--output=<file>`
    /// redirect: the file exists only after the child has finished, so the handle has
    /// to survive across the spawn and be read as bytes (`run_git_process` decodes
    /// stdout lossily *and trims it*, which is exactly wrong for a patch and for a
    /// subject that is empty or tab-prefixed — probe19 S1/S3). Deleting the directory
    /// on `Drop` is what keeps a produced patch from outliving the call.
    fn reserve(&self, name: &str) -> TempFile {
        let path = self.dir.join(name);
        TempFile {
            argv: sh_path(&path),
        }
    }

    fn write_script(&self, name: &str, body: &str) -> Result<String, GitError> {
        let path = self.dir.join(name);
        fs::write(&path, body)
            .map_err(|error| GitError::io(format!("{}: {error}", path.display())))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
                .map_err(|error| GitError::io(format!("{}: {error}", path.display())))?;
        }
        Ok(sh_path(&path))
    }
}

/// One file inside a [`TempWorkspace`] that git's `--output=` will create.
///
/// Its `argv` field is what goes on the command line (forward slashes, the form
/// git's bundled sh resolves on Windows); `read` is only valid after the child
/// that produced it has exited. Bytes, not `String`, because a patch's trailing
/// newline and an empty commit's subject are both load-bearing.
struct TempFile {
    argv: String,
}

impl TempFile {
    fn read(&self) -> Result<Vec<u8>, GitError> {
        fs::read(&self.argv).map_err(|error| GitError::io(format!("{}: {error}", self.argv)))
    }
}

/// The two scratch indexes [`Git2Repo::probe_merge`] leaves behind.
///
/// Both are needed, and they are not interchangeable: `preview` is the one `GIT_INDEX_FILE`
/// pointed at during the 3-way check, so its entries are git's *predicted* result (the
/// touch-set and the post-apply oracle); `pristine` is a byte copy of the real index taken
/// before that run, so it is both the pre-state the guard compares against and the file the
/// rollback writes back. Restoring the preview would "roll back" into the merge.
struct MergeProbe {
    pristine: TempFile,
    preview: TempFile,
}

/// One work-tree file captured before the merge apply, for [`Git2Repo::unwind_merge`].
///
/// `backup`/`permissions` are `None` together for a path that does not exist yet — a file
/// the reversal is about to *create*, which is a legitimate revert shape (undoing a
/// deletion, measured `.tmp/r41-consistencyprobe/dirs2.sh` case 3). For those, undoing is
/// removing whatever the apply wrote rather than restoring bytes that never existed.
struct WorktreeSnapshot {
    path: PathBuf,
    backup: Option<TempFile>,
    permissions: Option<std::fs::Permissions>,
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn sh_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// git appends the file to edit, so the editor value must survive git's
/// `sh -c "<editor> \"$@\""` on both platforms; quoting keeps temp paths with
/// spaces intact.
fn editor_command(script: &str) -> OsString {
    OsString::from(format!("\"{script}\""))
}

fn validate_ref(name: &str) -> Result<(), GitError> {
    refname::validate_ref_name(name).map_err(|error| {
        GitError::new(crate::ports::E_INVALID_REF, "refname.invalid")
            .with_context(format!("{}: {name}", error.message_key()))
    })
}

fn branch_exists(name: &str) -> GitError {
    GitError::new(crate::ports::E_BRANCH_EXISTS, "branch.exists").with_context(name.to_string())
}

fn tag_exists(name: &str) -> GitError {
    GitError::new(crate::ports::E_TAG_EXISTS, "tag.exists").with_context(name.to_string())
}

/// `origin/main` is a remote-tracking target; a full `refs/...` names no remote,
/// so git records the local repository (".") as the remote.
fn parse_upstream(upstream: &str) -> Result<(String, String), GitError> {
    let upstream = upstream.trim();
    if let Some(full_ref) = upstream.strip_prefix("refs/") {
        return Ok((".".to_string(), format!("refs/{full_ref}")));
    }
    match upstream.split_once('/') {
        Some((remote, branch)) if !remote.is_empty() && !branch.is_empty() => {
            Ok((remote.to_string(), format!("refs/heads/{branch}")))
        }
        _ => Err(
            GitError::new(crate::ports::E_INVALID_UPSTREAM, "upstream.invalid")
                .with_context(upstream.to_string()),
        ),
    }
}

fn parse_stash_index(selector: &str) -> Result<usize, GitError> {
    stash::parse_selector(selector).map_err(|error| {
        GitError::new(crate::ports::E_STASH_INVALID_SELECTOR, error.message_key())
            .with_context(selector.to_string())
    })
}

/// The reflog-qualified ref a selector names (`refs/stash@{N}`), used by every
/// stash write lane so probes, argv and error contexts agree on one spelling.
/// An unusable selector is the caller's bug (the session parses it first), so it
/// keeps the dedicated `stash.invalid_selector` code rather than being reported
/// as a missing entry.
fn stash_reference(selector: &str) -> Result<String, GitError> {
    stash::qualified_selector(selector).map_err(|error| {
        GitError::new(crate::ports::E_STASH_INVALID_SELECTOR, error.message_key())
            .with_context(selector.to_string())
    })
}

/// Todo that keeps every commit in `chain` as `pick` except `target`.
fn rewrite_todo(chain: &[git2::Oid], target: git2::Oid, action: &str) -> String {
    let mut todo = String::new();
    for id in chain {
        todo.push_str(if *id == target { action } else { "pick" });
        todo.push(' ');
        todo.push_str(&id.to_string());
        todo.push('\n');
    }
    todo
}

fn rebase_start(
    commit: &Commit<'_>,
    code: &'static str,
    message_key: &'static str,
) -> Result<RebaseStart, GitError> {
    if commit.parent_count() == 0 {
        return Ok(RebaseStart::Root);
    }
    commit
        .parent_id(0)
        .map(RebaseStart::Parent)
        .map_err(|error| mapped(error, code, message_key))
}

fn is_unborn(error: &git2::Error) -> bool {
    matches!(error.code(), ErrorCode::UnbornBranch | ErrorCode::NotFound)
}

fn commit_error(error: git2::Error) -> GitError {
    mapped(error, crate::ports::E_COMMIT_FAILED, "commit.failed")
}

fn index_error(error: git2::Error) -> GitError {
    // 2.10.4 distinguishes a held `index.lock` (retryable) from other index I/O.
    if error.code() == ErrorCode::Locked {
        mapped(error, crate::ports::E_INDEX_LOCK, "error.index_lock")
    } else {
        mapped(error, crate::ports::E_INDEX_FAILED, "index.failed")
    }
}

fn mapped(error: git2::Error, code: &'static str, message_key: &'static str) -> GitError {
    GitError::new(code, message_key).with_context(error.message().to_string())
}

fn identity_missing(context: impl Into<String>) -> GitError {
    GitError::new(crate::ports::E_AUTHOR_IDENTITY, "identity.missing").with_context(context)
}

fn open_error(root: &Path, error: git2::Error) -> GitError {
    match error.code() {
        ErrorCode::NotFound => GitError::not_a_repository(root),
        _ => GitError::new(crate::ports::E_OPEN_FAILED, "error.open_failed").with_context(format!(
            "{}: {}",
            root.display(),
            error.message()
        )),
    }
}

/// Push the three `GIT_*_{NAME,EMAIL,DATE}` variables for one identity, for the
/// spawn whose command line has no author/committer flags (`commit-tree`).
///
/// The date is written in git's numeric form — `<epoch> <+|->hhmm` — because that
/// form is *verbatim*: git stores both numbers in the object without interpreting
/// them, which is exactly what the unsigned branch does with the same `Signature`
/// (libgit2’s `git_signature__writebuf` prints `name <email> <epoch> <+|->%02d%02d`).
/// Both lanes therefore agree on the byte content of the two signature lines for any
/// input they both accept.
///
/// The accepted band is measured (git 2.56.0.windows.2, `.tmp/sgv2/`) rather than
/// assumed, and it is narrower than the `i64` this crate carries:
/// - epoch must land in `1e8 ..= GIT_ENV_DATE_MAX_EPOCH` (1973-03-03 .. 2100-01-01).
///   `99999999 +0800` and `4102444800 +0800` exit 128 with `fatal: invalid date
///   format`; the neighbours either side are stored, including `2147483648` (past the
///   2038 boundary) and `3000000000`.
/// - `|offset|` must stay under [`GIT_ENV_DATE_MAX_OFFSET_MINUTES`]. `+2359` is
///   honoured; `+2400` is *silently replaced by the local zone* (measured: `+2400`
///   came back as `+0800`, this machine’s zone), which is the failure this check
///   exists for — a wrong zone is wrong history, and unlike a refusal it cannot be
///   noticed after the commit is pushed.
///
/// Out-of-band values are refused here, before the spawn. Two alternatives were
/// measured and rejected:
/// - *letting git reject it* — the child would exit 128 with `fatal: invalid date
///   format`, which `domain::gpg::classify` cannot attribute to a date and would
///   report as a signing problem, sending the user to look for a key;
/// - *re-encoding as ISO-8601*, which widens the epoch band down to 0 but changes
///   the offset into something git parses. Measured: `1999-12-31T23:59:59 -1345`
///   came back with an epoch 5 h 40 min away from what the zone implies, while the
///   same zone in numeric form round-trips exactly. Trading a loud refusal for a
///   silently shifted timestamp is the wrong direction for immutable history.
///
/// Such values are rare but real: libgit2 writes any `i64` it is handed, so a
/// repository created by another tool can hold them, and amend replays the signature
/// it read. The unsigned lane can still write them; this lane declines instead.
///
/// The name and email are read through git2 rather than re-derived from the domain
/// [`Signature`], so the identity comes from the same place both branches would use.
/// A read failure is reported as the identity problem it is instead of being written
/// as an empty value: measured, git then exits 128 with `fatal: empty ident name …
/// not allowed`, which would again be misread as a signing failure.
fn push_identity_env(
    envs: &mut Vec<(&'static str, OsString)>,
    keys: (&'static str, &'static str, &'static str),
    signature: &git2::Signature<'_>,
) -> Result<(), GitError> {
    let (name_key, email_key, date_key) = keys;
    let name = signature
        .name()
        .map_err(|error| identity_missing(error.message().to_string()))?;
    let email = signature
        .email()
        .map_err(|error| identity_missing(error.message().to_string()))?;
    let when = signature.when();
    let seconds = when.seconds();
    let offset = when.offset_minutes();
    if !(GIT_ENV_DATE_MIN_EPOCH..=GIT_ENV_DATE_MAX_EPOCH).contains(&seconds)
        || offset.abs() >= GIT_ENV_DATE_MAX_OFFSET_MINUTES
    {
        return Err(
            GitError::new(crate::ports::E_COMMIT_FAILED, "commit.failed").with_context(format!(
                "{date_key}={seconds} {offset} is outside the range git accepts \
             (epoch {GIT_ENV_DATE_MIN_EPOCH}..={GIT_ENV_DATE_MAX_EPOCH}, \
             |offset| < {GIT_ENV_DATE_MAX_OFFSET_MINUTES} minutes)"
            )),
        );
    }
    // The sign/absolute-minute split is the same one libgit2 uses when it writes the
    // object, so an offset read out of a repository comes back as the bytes it came
    // from — including a negative zero, which is not the same thing as `+0000` in a
    // signature line and must not be silently flipped.
    let sign = if offset < 0 { '-' } else { '+' };
    let magnitude = offset.unsigned_abs();
    // Nothing reaches `envs` until every value is known good, so a refusal cannot
    // leave a half-written identity for a caller that ignores the `Err`.
    envs.push((name_key, name.to_owned().into()));
    envs.push((email_key, email.to_owned().into()));
    envs.push((
        date_key,
        format!("{seconds} {sign}{:02}{:02}", magnitude / 60, magnitude % 60).into(),
    ));
    Ok(())
}

fn signature_to_git(signature: &Signature) -> Result<git2::Signature<'static>, GitError> {
    let time = git2::Time::new(signature.time_seconds, signature.offset_minutes);
    git2::Signature::new(&signature.name, &signature.email, &time)
        .map_err(|error| identity_missing(error.message().to_string()))
}

fn signature_from_git(
    signature: &git2::Signature<'_>,
) -> Result<git2::Signature<'static>, GitError> {
    let name = signature
        .name()
        .map_err(|error| identity_missing(error.message().to_string()))?;
    let email = signature
        .email()
        .map_err(|error| identity_missing(error.message().to_string()))?;
    let when = signature.when();
    git2::Signature::new(name, email, &when)
        .map_err(|error| identity_missing(error.message().to_string()))
}

/// Index entry with zeroed stat data: the content hash is authoritative, so
/// git re-hashes the file on the next status instead of trusting stale stat
/// information (`should_trust_stat` is false for a zeroed entry).
fn index_entry(path: &str, mode: u32, id: git2::Oid) -> IndexEntry {
    IndexEntry {
        ctime: IndexTime::new(0, 0),
        mtime: IndexTime::new(0, 0),
        dev: 0,
        ino: 0,
        mode,
        uid: 0,
        gid: 0,
        file_size: 0,
        id,
        flags: 0,
        flags_extended: 0,
        path: path.as_bytes().to_vec(),
    }
}

fn tree_contains(tree: &Tree<'_>, path: &RepoPath) -> Result<bool, GitError> {
    match tree.get_path(Path::new(path.as_str())) {
        Ok(_) => Ok(true),
        Err(error) if error.code() == ErrorCode::NotFound => Ok(false),
        Err(error) => Err(mapped(
            error,
            crate::ports::E_COMMIT_FAILED,
            "commit.failed",
        )),
    }
}

/// The 「改名」 plan no longer matches the disk. One code for the three ways that
/// happens (source gone, destination taken, source actually tracked) because the
/// consumer's action is identical for all three: re-read the blockade and show the
/// new list. Which path broke is carried in the context, never in the code — the
/// code routes the UI, the context tells the user what to look at.
fn rename_conflict(detail: impl Into<String>) -> GitError {
    GitError::new(
        crate::ports::E_STASH_RENAME_CONFLICT,
        "stash.rename_conflict",
    )
    .with_context(detail)
}

/// The OS refused a rename. Kept distinct from [`rename_conflict`] because the
/// fix is outside the repository — close the program holding the file, clear the
/// read-only bit, free the volume — so the copy must not tell the user to look at
/// the file list again.
fn rename_failed(detail: impl Into<String>) -> GitError {
    GitError::new(crate::ports::E_STASH_RENAME_FAILED, "stash.rename_failed").with_context(detail)
}

/// Removes an untracked file or directory; missing paths are a no-op.
fn remove_from_workdir(workdir: &Path, path: &RepoPath) -> Result<(), GitError> {
    let fs_path = worktree_path(workdir, path)?;
    let metadata = match fs::symlink_metadata(&fs_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(GitError::io(format!("{}: {error}", fs_path.display()))),
    };
    // `symlink_metadata` does not follow links, so `is_dir` here is a real
    // directory; a directory symlink is removed as a link, never recursed into.
    let result = if metadata.file_type().is_dir() {
        fs::remove_dir_all(&fs_path)
    } else {
        fs::remove_file(&fs_path)
    };
    match result {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(GitError::io(format!("{}: {error}", fs_path.display()))),
    }
}

/// Temp-file + rename in the same directory: a crash never leaves a truncated
/// `.gitignore`, and the worktree watcher sees one atomic replace.
fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "ignore file has no parent directory",
        )
    })?;
    fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "ignore".to_string());
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let temp = parent.join(format!(".{file_name}.{}.{unique}.tmp", std::process::id()));

    let written = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&temp)?;
        file.write_all(data)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    match fs::rename(&temp, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&temp);
            Err(error)
        }
    }
}

/// Width conversion only: [`Oid`] is always a 20-byte SHA-1, so `from_bytes` cannot
/// fail for it. A zero fallback here would silently look up the all-zero object
/// instead of the commit the caller named, so prove the invariant instead.
fn domain_oid_to_git(oid: Oid) -> git2::Oid {
    git2::Oid::from_bytes(oid.as_bytes()).expect("domain Oid is exactly 20 bytes")
}

/// Content hash used as the ignore-body staleness token (DESIGN.md gap ④): the
/// git blob object id of the given bytes, byte-identical to
/// `git hash-object -t blob` (measured against git 2.56.0.windows.2 on empty
/// input, no-trailing-newline input, CRLF content and glob content — the
/// `blob_token_*` tests below re-assert the values, one of them against live
/// `git hash-object`). `Oid::hash_object` is stateless — no repository, no
/// config — so the session mints every token through this one function
/// regardless of which lane produced the bytes, keeping "what the editor saw"
/// and "what the disk holds" comparable by construction. The `Result` is not
/// decoration: hashing bytes is expected to be infallible, but a lane that
/// fabricated a token on failure would silently disable the staleness gate, so
/// the failure propagates and the gate fails closed.
pub(crate) fn blob_token(bytes: &[u8]) -> Result<String, GitError> {
    git2::Oid::hash_object(git2::ObjectType::Blob, bytes)
        .map(|oid| oid.to_string())
        .map_err(|error| GitError::io(format!("hash blob: {error}")))
}

fn git_oid_to_domain(oid: git2::Oid) -> Oid {
    let mut bytes = [0u8; crate::domain::ids::OID_LEN];
    bytes.copy_from_slice(oid.as_bytes());
    Oid::from_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::commit::AmendOptions;
    use std::process::Command;
    use tempfile::TempDir;

    fn run_git(dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap_or_else(|error| panic!("spawn git {args:?}: {error}"));
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    struct Fixture {
        dir: TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            run_git(dir.path(), &["init", "-q", "-b", "main"]);
            run_git(dir.path(), &["config", "user.name", "Ada Lovelace"]);
            run_git(dir.path(), &["config", "user.email", "ada@example.com"]);
            // The host's system config enables autocrlf; fixtures compare raw
            // worktree bytes with committed blobs, so pin it off.
            run_git(dir.path(), &["config", "core.autocrlf", "false"]);
            Self { dir }
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }

        fn write(&self, rel: &str, content: &str) {
            let path = self.path().join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create parent");
            }
            fs::write(path, content).expect("write fixture file");
        }

        fn remove(&self, rel: &str) {
            fs::remove_file(self.path().join(rel)).expect("remove fixture file");
        }

        fn git(&self, args: &[&str]) -> String {
            run_git(self.path(), args)
        }

        fn commit_all(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
            self.git(&["rev-parse", "HEAD"])
        }

        fn repo(&self) -> Git2Repo {
            Git2Repo::open(self.path()).expect("open repo")
        }

        fn request(&self, message: &str, paths: &[&str], amend: bool) -> CommitRequest {
            CommitRequest {
                message: message.to_string(),
                amend,
                amend_options: AmendOptions::default(),
                paths: paths
                    .iter()
                    .map(|path| RepoPath::new(*path).expect("repo path"))
                    .collect(),
                removals: Vec::new(),
                staged_only: Vec::new(),
                sign_off: false,
                author_override: None,
                run_hooks: false,
                sign: false,
            }
        }

        /// Same request with the signing branch selected (2.13.1). A separate
        /// constructor rather than a `bool` parameter: every existing commit test
        /// asserts unsigned behaviour, and making the signing case explicit keeps
        /// that guarantee visible instead of hiding it behind a positional `false`.
        fn signing_request(&self, message: &str, paths: &[&str]) -> CommitRequest {
            let mut request = self.request(message, paths, false);
            request.sign = true;
            request
        }
    }

    fn signature(name: &str, email: &str, seconds: i64) -> Signature {
        Signature::new(name, email, seconds, 0)
    }

    fn staged_paths(repo: &Git2Repo) -> Vec<(String, ChangeKind)> {
        repo.staged_changes()
            .expect("staged changes")
            .into_iter()
            .map(|change| (change.path.to_string(), change.kind))
            .collect()
    }

    #[test]
    fn open_rejects_non_repository() {
        let dir = tempfile::tempdir().expect("tempdir");
        let error = Git2Repo::open(dir.path())
            .map(|_| ())
            .expect_err("must fail");
        assert_eq!(error.code, "E_NOT_A_REPOSITORY");
        assert_eq!(error.message_key, "error.not_a_repository");
    }

    #[test]
    fn staged_changes_reports_all_kinds_in_path_order() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.write("b.txt", "b\n");
        fixture.write("gone.txt", "gone\n");
        fixture.commit_all("base");

        fixture.write("a.txt", "a changed\n");
        fixture.git(&["mv", "b.txt", "renamed.txt"]);
        fixture.remove("gone.txt");
        fixture.write("new.txt", "new\n");
        fixture.git(&["add", "-A"]);

        let repo = fixture.repo();
        assert_eq!(
            staged_paths(&repo),
            vec![
                ("a.txt".to_string(), ChangeKind::Modified),
                ("gone.txt".to_string(), ChangeKind::Deleted),
                ("new.txt".to_string(), ChangeKind::Added),
                ("renamed.txt".to_string(), ChangeKind::Renamed),
            ]
        );
        let changes = repo.staged_changes().expect("staged");
        assert!(changes.iter().all(|change| change.stage == Stage::Staged));
    }

    #[test]
    fn staged_changes_uses_empty_tree_for_unborn_head() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.git(&["add", "a.txt"]);
        let repo = fixture.repo();
        assert_eq!(
            staged_paths(&repo),
            vec![("a.txt".to_string(), ChangeKind::Added)]
        );
    }

    #[test]
    fn identity_resolves_git_config_layering_not_just_the_local_file() {
        // The write lane must resolve git's layering: a repository whose identity
        // comes from a higher layer (a developer's global config, or a
        // fleet-provisioned system config) commits with it, and a higher layer
        // overrides the repository's own value — otherwise a fresh clone could not
        // commit and the identity wizard's 全局 target would write a file nothing
        // reads.
        //
        // `config.worktree` is the layer used to prove this: it sits directly
        // above `local` (libgit2's `GIT_CONFIG_LEVEL_WORKTREE`), so the assertion
        // is independent of whatever global/system config the test host happens to
        // have — a local-only reading of `.git/config` returns "Ada Lovelace" and
        // fails, a layered reading returns the worktree value.
        let fixture = Fixture::new();
        assert_eq!(
            fixture.repo().identity().expect("identity").name,
            "Ada Lovelace"
        );

        fixture.git(&["config", "extensions.worktreeConfig", "true"]);
        std::fs::write(
            fixture.path().join(".git").join("config.worktree"),
            "[user]\n\tname = Worktree Name\n\temail = worktree@example.com\n",
        )
        .expect("write worktree config");

        let identity = fixture.repo().identity().expect("layered identity");
        assert_eq!(identity.name, "Worktree Name");
        assert_eq!(identity.email, "worktree@example.com");
    }

    #[test]
    fn identity_rejects_a_blank_value() {
        // Blank wins the layer race (it is the last definition) and is then
        // refused, because git would sign with an empty identity.
        let fixture = Fixture::new();
        fixture.git(&["config", "user.name", "   "]);
        let error = fixture.repo().identity().expect_err("identity must fail");
        assert_eq!(error.code, "E_AUTHOR_IDENTITY");
        assert_eq!(error.message_key, "identity.missing");
    }

    #[test]
    fn commit_projects_only_selected_paths_and_keeps_other_staging() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.write("b.txt", "b\n");
        fixture.commit_all("base");

        fixture.write("a.txt", "a changed\n");
        fixture.write("b.txt", "b changed\n");
        fixture.git(&["add", "-A"]);

        let mut repo = fixture.repo();
        let author = signature("Grace Hopper", "grace@example.com", 1_700_000_000);
        let request = fixture.request("only a", &["a.txt"], false);
        let new_id = repo
            .commit_paths(&request, &author, &author)
            .expect("commit");

        // HEAD moved to the new commit and the branch ref followed.
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), new_id.to_hex());
        assert_eq!(fixture.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "main");
        assert_eq!(
            fixture.git(&["show", "-s", "--format=%s", "HEAD"]),
            "only a"
        );
        assert_eq!(fixture.git(&["show", "HEAD:a.txt"]), "a changed");
        assert_eq!(fixture.git(&["show", "HEAD:b.txt"]), "b");

        // b.txt is still staged with its new content. Porcelain v2 keeps the
        // XY columns in field 2: "1 M. N... <modes> <hashes> b.txt".
        let status = fixture.git(&["status", "--porcelain=v2"]);
        assert!(
            status.starts_with("1 M. ") && status.ends_with(" b.txt"),
            "status was {status:?}"
        );
        assert_eq!(fixture.git(&["diff", "--cached", "--name-only"]), "b.txt");
    }

    #[test]
    fn commit_on_unborn_head_creates_root_and_stages_untracked_bytes() {
        let fixture = Fixture::new();
        fixture.write("docs/readme.md", "hello\n");
        let mut repo = fixture.repo();
        let author = signature("Ada", "ada@example.com", 1_700_000_000);
        let request = fixture.request("root", &["docs/readme.md"], false);
        let id = repo
            .commit_paths(&request, &author, &author)
            .expect("commit");
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), id.to_hex());
        assert_eq!(fixture.git(&["rev-list", "--count", "HEAD"]), "1");
        assert_eq!(fixture.git(&["show", "HEAD:docs/readme.md"]), "hello");
        assert_eq!(fixture.git(&["status", "--porcelain=v2"]), "");
        assert!(repo.head_message().expect("head message").is_some());
    }

    /// D1: a file with a staged edit and a further unstaged edit shows two rows
    /// (`MM a.txt`). Tick the staged row only: the commit must carry the index
    /// content exactly as staged, the unstaged work-tree change must survive, and
    /// the index must equal the new tree again (status ` M`, not `M ` or `MM`).
    #[test]
    fn commit_of_staged_only_path_uses_the_index_and_keeps_the_unstaged_half() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.write("b.txt", "b\n");
        fixture.commit_all("base");

        // Stage the first edit, then edit the work tree again without staging it.
        fixture.write("a.txt", "a staged\n");
        fixture.git(&["add", "a.txt"]);
        fixture.write("a.txt", "a staged\nline five unstaged\n");
        assert_eq!(
            fixture.git(&["status", "--porcelain"]).trim(),
            "MM a.txt",
            "precondition: the path has a staged and an unstaged change"
        );

        let mut repo = fixture.repo();
        let author = signature("Grace Hopper", "grace@example.com", 1_700_000_000);
        let mut request = fixture.request("staged only", &["a.txt"], false);
        request.staged_only = vec![RepoPath::new("a.txt").expect("repo path")];
        repo.commit_paths(&request, &author, &author)
            .expect("commit");

        // The committed blob is the index blob, not the work-tree file.
        assert_eq!(fixture.git(&["show", "HEAD:a.txt"]), "a staged");
        assert_eq!(fixture.git(&["show", ":a.txt"]), "a staged");
        // The unstaged half was not swallowed: it is still the work-tree content
        // and git reports it as an unstaged modification only.
        // run_git trims surrounding whitespace, so use porcelain v2's XY columns
        // explicitly: `1 .M ... a.txt` = index clean, worktree modified.
        assert!(
            fixture
                .git(&["status", "--porcelain=v2"])
                .starts_with("1 .M "),
            "the unstaged change must survive the commit, got {:?}",
            fixture.git(&["status", "--porcelain=v2"])
        );
        assert_eq!(fixture.git(&["diff", "--cached", "--name-only"]), "");
        assert_eq!(fixture.git(&["diff", "--name-only"]), "a.txt");
        assert!(std::fs::read_to_string(fixture.path().join("a.txt"))
            .expect("worktree file")
            .contains("line five unstaged"));
    }

    /// A signing failure must be invisible in the repository. Everything before
    /// the spawn (the new tree, the staged index) is kept, and everything after it
    /// (HEAD, the branch ref, the index sync) must not have happened — otherwise a
    /// refused signature would leave a commit nobody asked for, or a worktree that
    /// no longer matches its own index.
    ///
    /// The refusal is produced by pointing `gpg.program` at a binary that cannot
    /// exist, which is the only signing failure this machine can demonstrate:
    /// DESIGN 2.13.1 requires the user's own keyring and this project must never
    /// create GPG keys, so the *success* path is untested here by construction and
    /// every claim about it in this file rests on the measurements, not on a test.
    #[test]
    fn signed_commit_refusal_leaves_no_trace_and_still_allows_unsigned_retry() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.write("b.txt", "b\n");
        fixture.commit_all("base");
        let base = fixture.git(&["rev-parse", "HEAD"]);
        let base_count = fixture.git(&["rev-list", "--count", "HEAD"]);

        fixture.write("a.txt", "a signed\n");
        fixture.write("b.txt", "b staged\n");
        fixture.git(&["add", "-A"]);

        // Locally scoped so nothing leaks into the user's config or other fixtures.
        // The name is ours, so the diagnosis can be asserted without depending on
        // git's (localizable) wording.
        fixture.git(&["config", "gpg.program", "ai-git-signing-probe-missing"]);

        let mut repo = fixture.repo();
        let author = signature("Grace Hopper", "grace@example.com", 1_700_000_000);
        let request = fixture.signing_request("signed attempt", &["a.txt"]);
        let error = repo
            .commit_paths(&request, &author, &author)
            .expect_err("signing must fail without gpg");

        // The specific cause, not a generic commit failure (2.13.1: the answer must
        // name the program the user has to fix).
        assert_eq!(error.code, "E_GPG_FAILED");
        assert_eq!(error.message_key, "commit.sign.gpg_not_found");
        let context = error.context.unwrap_or_default();
        assert!(
            context.contains("ai-git-signing-probe-missing"),
            "diagnosis must name the configured program, got {context:?}"
        );

        // Nothing moved.
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), base);
        assert_eq!(fixture.git(&["rev-list", "--count", "HEAD"]), base_count);
        assert_eq!(fixture.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "main");
        assert_eq!(fixture.git(&["show", "HEAD:a.txt"]), "a");
        // The staging the user had before the attempt is exactly as it was: both
        // files still staged, the worktree untouched.
        assert_eq!(
            fixture
                .git(&["diff", "--cached", "--name-only"])
                .replace('\\', "/"),
            "a.txt\nb.txt"
        );
        assert_eq!(fixture.git(&["show", ":a.txt"]), "a signed");

        // And the repository is still usable: the identical request without
        // signing goes through on the same handle, with the same staging.
        let plain = fixture.request("unsigned retry", &["a.txt"], false);
        let id = repo
            .commit_paths(&plain, &author, &author)
            .expect("retry after signing refusal");
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), id.to_hex());
        assert_eq!(fixture.git(&["show", "HEAD:a.txt"]), "a signed");
        assert_eq!(fixture.git(&["show", "HEAD:b.txt"]), "b");
    }

    /// A signature git cannot be told about through the environment is refused
    /// *before* the spawn, so the user is told "this timestamp" instead of being
    /// sent to look for a GPG key. The distinction is proven by the error identity:
    /// with the same missing-`gpg.program` config, an in-band timestamp produces
    /// `commit.sign.gpg_not_found` (spawn happened) while an out-of-band one
    /// produces a commit failure naming the date variable (spawn did not).
    #[test]
    fn signed_commit_refuses_timestamp_git_cannot_be_told_about_before_spawning() {
        for (seconds, offset, label) in [
            (1_i64, 0_i32, "pre-1970"),
            (99_999_999, 0, "below the accepted epoch"),
            (4_102_444_800, 0, "past the accepted epoch"),
            (1_700_000_000, 1_440, "offset git silently replaces"),
            (1_700_000_000, -1_500, "negative out-of-band offset"),
        ] {
            let fixture = Fixture::new();
            fixture.write("a.txt", "a\n");
            fixture.commit_all("base");
            fixture.write("a.txt", "a signed\n");
            fixture.git(&["add", "-A"]);
            fixture.git(&["config", "gpg.program", "ai-git-signing-probe-missing"]);

            let mut repo = fixture.repo();
            let author = Signature::new("Grace Hopper", "grace@example.com", seconds, offset);
            let request = fixture.signing_request("signed attempt", &["a.txt"]);
            let error = repo
                .commit_paths(&request, &author, &author)
                .err()
                .unwrap_or_else(|| panic!("{label} timestamp must be refused"));
            assert_eq!(
                (error.code, error.message_key),
                ("E_COMMIT_FAILED", "commit.failed"),
                "{label}: expected a pre-spawn refusal, got {error:?}"
            );
            let context = error.context.unwrap_or_default();
            assert!(
                context.contains("GIT_AUTHOR_DATE"),
                "{label}: refusal must name the variable, got {context:?}"
            );
            assert_eq!(
                fixture.git(&["show", "HEAD:a.txt"]),
                "a",
                "{label}: nothing may be committed"
            );
        }
    }

    /// The date is written verbatim, in the same shape libgit2 writes it, because
    /// that is what makes the signed and unsigned branches agree on the bytes of the
    /// two signature lines. The offsets below include the ones a repository can
    /// legitimately contain after a replay (`-0530`, a real historical zone) and the
    /// boundary values whose behaviour was measured.
    #[test]
    fn push_identity_env_writes_verbatim_numeric_signatures() {
        let cases = [
            (1_700_000_000_i64, 0_i32, "1700000000 +0000"),
            (1_700_000_000, 480, "1700000000 +0800"),
            (1_700_000_000, -330, "1700000000 -0530"),
            (100_000_000, -1_439, "100000000 -2359"),
            (4_102_444_799, 1_439, "4102444799 +2359"),
        ];
        for (seconds, offset, expected) in cases {
            let time = git2::Time::new(seconds, offset);
            let signature = git2::Signature::new("Ada", "ada@example.com", &time).expect("sig");
            let mut envs: Vec<(&'static str, OsString)> = Vec::new();
            push_identity_env(&mut envs, GIT_AUTHOR_ENV, &signature).expect("in-band signature");
            assert_eq!(
                envs,
                vec![
                    ("GIT_AUTHOR_NAME", OsString::from("Ada")),
                    ("GIT_AUTHOR_EMAIL", OsString::from("ada@example.com")),
                    ("GIT_AUTHOR_DATE", OsString::from(expected)),
                ],
                "seconds {seconds} offset {offset}"
            );
        }
    }

    #[test]
    fn amend_keeps_author_and_parents_and_refreshes_committer() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.git(&["add", "-A"]);
        fixture.git(&[
            "-c",
            "user.name=Original Author",
            "-c",
            "user.email=original@example.com",
            "-c",
            "user.date=1700000000",
            "commit",
            "-q",
            "-m",
            "original",
        ]);
        let original = fixture.git(&["rev-parse", "HEAD"]);

        fixture.write("a.txt", "a fixed\n");
        fixture.git(&["add", "-A"]);

        let mut repo = fixture.repo();
        let author = signature("Grace Hopper", "grace@example.com", 1_700_000_100);
        let request = fixture.request("amended", &["a.txt"], true);
        let id = repo
            .commit_paths(&request, &author, &author)
            .expect("amend");

        assert_ne!(id.to_hex(), original);
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), id.to_hex());
        assert_eq!(
            fixture.git(&["show", "-s", "--format=%an", "HEAD"]),
            "Original Author"
        );
        assert_eq!(
            fixture.git(&["show", "-s", "--format=%cn", "HEAD"]),
            "Grace Hopper"
        );
        assert_eq!(fixture.git(&["show", "-s", "--format=%P", "HEAD"]), "");
        // The message is stored verbatim; the write lane does not add a
        // trailing newline on the caller's behalf.
        assert_eq!(
            repo.head_message().expect("message").as_deref(),
            Some("amended")
        );
    }

    /// The regression D66 records, proven against the object git actually wrote:
    /// an author picked in ⚙ during an Amend must survive 「按上次作者提交」, which
    /// is *checked* by default (`AmendOptions::default()`). Before
    /// [`CommitRequest::author_from_head`] this lane read only `keep_author`, so
    /// the dialog showed a chosen author and the repository silently kept HEAD's
    /// — the worst shape of the bug, because nothing looks wrong afterwards.
    /// The committer stays the configured identity, since history must still
    /// record who performed the commit (see `CommitRequest::author_override`).
    /// Measured counterpart: `.tmp/probe110/probe110.log` U1 keeps inheritance
    /// when no author is chosen (the test above) and U2 shows git itself ranks an
    /// explicit author above `GIT_AUTHOR_*` inheritance.
    #[test]
    fn amend_with_a_chosen_author_overrides_the_inherited_one() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.git(&["add", "-A"]);
        fixture.git(&[
            "-c",
            "user.name=Original Author",
            "-c",
            "user.email=original@example.com",
            "-c",
            "user.date=1700000000",
            "commit",
            "-q",
            "-m",
            "original",
        ]);

        fixture.write("a.txt", "a fixed\n");
        fixture.git(&["add", "-A"]);

        let mut repo = fixture.repo();
        let committer = signature("Grace Hopper", "grace@example.com", 1_700_000_200);
        let chosen = signature("Guest Worker", "guest@example.com", 1_700_000_100);
        let mut request = fixture.request("amended", &["a.txt"], true);
        request.author_override = Some(chosen.clone());
        assert!(
            request.amend_options.keep_author,
            "the regression needs the switch's default (checked)"
        );
        assert!(!request.author_from_head());

        repo.commit_paths(&request, &chosen, &committer)
            .expect("amend with a chosen author");
        assert_eq!(
            fixture.git(&["show", "-s", "--format=%an <%ae>", "HEAD"]),
            "Guest Worker <guest@example.com>"
        );
        assert_eq!(
            fixture.git(&["show", "-s", "--format=%cn <%ce>", "HEAD"]),
            "Grace Hopper <grace@example.com>"
        );
    }

    #[test]
    fn stage_and_reset_paths_roundtrip() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.write("b.txt", "b\n");
        fixture.commit_all("base");

        fixture.write("a.txt", "a changed\n");
        fixture.write("b.txt", "b changed\n");
        fixture.write("new.txt", "new\n");
        let mut repo = fixture.repo();

        let paths: Vec<RepoPath> = ["a.txt", "new.txt"]
            .iter()
            .map(|path| RepoPath::new(*path).expect("path"))
            .collect();
        repo.stage_worktree(&paths).expect("stage");
        assert_eq!(
            staged_paths(&repo),
            vec![
                ("a.txt".to_string(), ChangeKind::Modified),
                ("new.txt".to_string(), ChangeKind::Added),
            ]
        );

        repo.reset_paths(&paths).expect("reset");
        assert!(repo.staged_changes().expect("staged").is_empty());
        // b.txt keeps its unstaged edit and a.txt was restored in the index but
        // the worktree still holds the edit (git reset -- paths semantics).
        assert_eq!(fixture.git(&["diff", "--name-only"]), "a.txt\nb.txt");
        assert_eq!(fixture.git(&["diff", "--cached", "--name-only"]), "");
    }

    #[test]
    fn checkout_detached_then_branch_updates_head() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let first = fixture.commit_all("first");
        fixture.write("a.txt", "two\n");
        fixture.commit_all("second");

        let mut repo = fixture.repo();
        let first_oid = Oid::from_hex(&first).expect("oid");
        repo.checkout(first_oid).expect("checkout commit");
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), first);
        assert_eq!(fixture.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "HEAD");
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "one\n"
        );

        repo.checkout_branch("main").expect("checkout branch");
        assert_eq!(fixture.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "main");
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "two\n"
        );

        let missing = repo.checkout_branch("nope").expect_err("missing branch");
        assert_eq!(missing.code, "E_NOT_FOUND");
    }

    #[test]
    fn rollback_restores_tracked_and_removes_added() {
        let fixture = Fixture::new();
        fixture.write("keep.txt", "base\n");
        fixture.write("delete-me.txt", "base\n");
        fixture.commit_all("base");

        fixture.write("keep.txt", "dirty\n");
        fixture.remove("delete-me.txt");
        fixture.write("added.txt", "added\n");
        fixture.git(&["add", "-A"]);

        let mut repo = fixture.repo();
        let request = RollbackRequest {
            tracked: vec![
                RepoPath::new("delete-me.txt").expect("path"),
                RepoPath::new("keep.txt").expect("path"),
            ],
            added: vec![RepoPath::new("added.txt").expect("path")],
            delete_added: true,
        };
        repo.rollback_paths(&request).expect("rollback");

        assert_eq!(
            fs::read_to_string(fixture.path().join("keep.txt")).expect("read"),
            "base\n"
        );
        assert_eq!(
            fs::read_to_string(fixture.path().join("delete-me.txt")).expect("read"),
            "base\n"
        );
        assert!(!fixture.path().join("added.txt").exists());
        assert_eq!(fixture.git(&["status", "--porcelain=v2"]), "");
    }

    #[test]
    fn rollback_keeps_added_file_when_delete_added_is_false() {
        let fixture = Fixture::new();
        fixture.write("base.txt", "base\n");
        fixture.commit_all("base");
        fixture.write("added.txt", "added\n");
        fixture.git(&["add", "-A"]);

        let mut repo = fixture.repo();
        let request = RollbackRequest {
            tracked: Vec::new(),
            added: vec![RepoPath::new("added.txt").expect("path")],
            delete_added: false,
        };
        repo.rollback_paths(&request).expect("rollback");
        assert!(fixture.path().join("added.txt").exists());
        // File is untracked again, not staged.
        let status = fixture.git(&["status", "--porcelain=v2"]);
        assert!(status.contains("? added.txt"), "status was {status:?}");
    }

    #[test]
    fn add_to_ignore_appends_once_and_keeps_trailing_newline() {
        let fixture = Fixture::new();
        fixture.write(".gitignore", "/target");
        let mut repo = fixture.repo();
        let patterns = vec![
            RulePattern::escape("target"),
            RulePattern::escape("a b.txt"),
            RulePattern::escape("a b.txt"),
        ];
        repo.add_to_ignore(&patterns, IgnoreTarget::Gitignore)
            .expect("ignore");
        repo.add_to_ignore(&patterns, IgnoreTarget::Gitignore)
            .expect("ignore again");

        let content = fs::read_to_string(fixture.path().join(".gitignore")).expect("read");
        assert_eq!(content, "/target\ntarget\na b.txt\n");
        assert!(content.ends_with('\n'));

        repo.add_to_ignore(&[RulePattern::escape("local.cfg")], IgnoreTarget::Exclude)
            .expect("exclude");
        let exclude =
            fs::read_to_string(fixture.path().join(".git/info/exclude")).expect("read exclude");
        assert!(exclude.contains("local.cfg\n"));
    }

    /// The staleness token is only a contract if it is what *git* computes.
    /// These literals were measured on this machine (git 2.56.0.windows.2,
    /// `git hash-object` with global/system config nulled and `LC_ALL=C`);
    /// the live cross-check test keeps the claim honest as git evolves.
    const KNOWN_BLOB_TOKENS: &[(&[u8], &str)] = &[
        // The empty blob — also what `git hash-object` gives an empty file.
        (b"", "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"),
        // Typical glob body with a terminating newline.
        (
            b"build/\ntarget/\n",
            "237ede120c79c583d7292bd0e94832d2b863ce18",
        ),
        // No trailing newline: rule files written by other tools end this way.
        (
            b"no trailing newline",
            "69db55d99f68896760e56c209fbd5823dae98e66",
        ),
        // CRLF content: the token covers the raw bytes, not a normalized form.
        (b"a\r\nb\r\n", "c30dea8a3641ea99b125d04d599d843712292759"),
    ];

    #[test]
    fn blob_token_matches_known_git_hashes() {
        for (bytes, expected) in KNOWN_BLOB_TOKENS {
            assert_eq!(
                blob_token(bytes).expect("hash"),
                *expected,
                "token drifted for {bytes:?}"
            );
        }
    }

    #[test]
    fn blob_token_matches_live_git_hash_object() {
        let fixture = Fixture::new();
        // CRLF content is the interesting case (a token that normalized line
        // endings would pass the gate while mangling rules). `--no-filters`
        // pins "raw bytes" — without it git may apply the path's clean filter
        // — and the nulled config envs keep the host's autocrlf away even if a
        // future fixture forgets to pin it off.
        let body = "build/\r\n*.tmp\r\n";
        fs::write(fixture.path().join(".gitignore"), body).expect("write");
        let output = Command::new("git")
            .current_dir(fixture.path())
            .args(["hash-object", "--no-filters", "--", ".gitignore"])
            .env(
                "GIT_CONFIG_GLOBAL",
                fixture.path().join("absent-global-config"),
            )
            .env(
                "GIT_CONFIG_SYSTEM",
                fixture.path().join("absent-system-config"),
            )
            .env("LC_ALL", "C")
            .output()
            .expect("spawn git hash-object");
        assert!(
            output.status.success(),
            "git hash-object failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let live = String::from_utf8_lossy(&output.stdout).trim().to_string();
        assert_eq!(blob_token(body.as_bytes()).expect("hash"), live);
    }

    fn token_of(text: &str) -> String {
        blob_token(text.as_bytes()).expect("hash")
    }

    #[test]
    fn save_ignore_body_writes_bytes_verbatim_into_root_gitignore() {
        let fixture = Fixture::new();
        let old = "build/\n";
        fixture.write(".gitignore", old);
        // A CRLF in the middle of a rule file is content the user can see, so
        // the save lane must not normalize anything away on the way to disk.
        let body = "# editor rewrote me\r\nvendor/**\n";
        let mut repo = fixture.repo();
        repo.save_ignore_body(
            &IgnoreAddress::Gitignore { directory: None },
            body.as_bytes(),
            Some(&token_of(old)),
        )
        .expect("save");
        assert_eq!(
            fs::read(fixture.path().join(".gitignore")).expect("read"),
            body.as_bytes()
        );
        // What the next read mints is the token for the new bytes, closing the
        // edit loop: the editor can save again with the answer it just got.
        let fresh = fs::read(fixture.path().join(".gitignore")).expect("read");
        repo.save_ignore_body(
            &IgnoreAddress::Gitignore { directory: None },
            body.as_bytes(),
            Some(&blob_token(&fresh).expect("hash")),
        )
        .expect("save again with re-minted token");
    }

    #[test]
    fn save_ignore_body_creates_missing_files_from_absent_token() {
        let fixture = Fixture::new();
        // `git init` ships a commented sample `info/exclude`; remove it so the
        // absent-file branch (token `None`, the create-on-save shape) is what
        // both addresses exercise.
        fs::remove_file(fixture.path().join(".git/info/exclude")).expect("remove sample");
        let body = ".secret\n";
        let mut repo = fixture.repo();
        repo.save_ignore_body(
            &IgnoreAddress::Gitignore { directory: None },
            body.as_bytes(),
            None,
        )
        .expect("create root gitignore");
        repo.save_ignore_body(&IgnoreAddress::Exclude, body.as_bytes(), None)
            .expect("create exclude");
        assert_eq!(
            fs::read(fixture.path().join(".gitignore")).expect("read"),
            body.as_bytes()
        );
        assert_eq!(
            fs::read(fixture.path().join(".git/info/exclude")).expect("read"),
            body.as_bytes()
        );
    }

    #[test]
    fn save_ignore_body_refuses_when_disk_changed_under_the_editor() {
        let fixture = Fixture::new();
        fixture.write(".gitignore", "seen-by-editor\n");
        let token = token_of("seen-by-editor\n");
        // A concurrent writer rewrites the file after the editor read it.
        fixture.write(".gitignore", "written-by-other-tool\n");
        let mut repo = fixture.repo();
        let error = repo
            .save_ignore_body(
                &IgnoreAddress::Gitignore { directory: None },
                b"editor-body\n",
                Some(&token),
            )
            .expect_err("drifted disk must refuse");
        assert_eq!(error.code, crate::ports::E_IGNORE_STALE);
        assert_eq!(error.message_key, "ignore.save.stale");
        // The refusal must be total: the other tool's bytes stand untouched.
        assert_eq!(
            fs::read_to_string(fixture.path().join(".gitignore")).expect("read"),
            "written-by-other-tool\n"
        );
    }

    #[test]
    fn save_ignore_body_refuses_existence_flips_in_both_directions() {
        let fixture = Fixture::new();
        let mut repo = fixture.repo();
        // The editor saw "absent" (token `None`); the file appeared since.
        fixture.write(".gitignore", "appeared\n");
        let error = repo
            .save_ignore_body(
                &IgnoreAddress::Gitignore { directory: None },
                b"body\n",
                None,
            )
            .expect_err("absent -> present flip must refuse");
        assert_eq!(error.code, crate::ports::E_IGNORE_STALE);
        assert_eq!(
            fs::read_to_string(fixture.path().join(".gitignore")).expect("read"),
            "appeared\n",
            "refusal must not overwrite the file that appeared"
        );
        // The editor saw content; the file vanished since.
        let token = token_of("appeared\n");
        fs::remove_file(fixture.path().join(".gitignore")).expect("remove");
        let error = repo
            .save_ignore_body(
                &IgnoreAddress::Gitignore { directory: None },
                b"body\n",
                Some(&token),
            )
            .expect_err("present -> absent flip must refuse");
        assert_eq!(error.code, crate::ports::E_IGNORE_STALE);
        assert!(
            !fixture.path().join(".gitignore").exists(),
            "refusal must not resurrect the deleted file"
        );
    }

    #[test]
    fn save_ignore_body_creates_only_inside_existing_directories() {
        let fixture = Fixture::new();
        let address = IgnoreAddress::Gitignore {
            directory: Some(RepoPath::new("deep/nested").expect("path")),
        };
        let mut repo = fixture.repo();
        // No `deep/nested/` yet: the address names a file, and a save that
        // grew directories to satisfy itself would leave structures the user
        // never asked for.
        let error = repo
            .save_ignore_body(&address, b"*.bak\n", None)
            .expect_err("missing parent dir must refuse");
        assert_eq!(error.code, crate::ports::E_IGNORE_ADDRESS_UNSUPPORTED);
        assert_eq!(error.message_key, "ignore.address.unsupported");
        assert!(
            !fixture.path().join("deep").exists(),
            "a refused save must not grow directories on the way out"
        );
        // With the directory present, the same save succeeds.
        fs::create_dir_all(fixture.path().join("deep/nested")).expect("mkdir");
        repo.save_ignore_body(&address, b"*.bak\n", None)
            .expect("save once dir exists");
        assert_eq!(
            fs::read(fixture.path().join("deep/nested/.gitignore")).expect("read"),
            &b"*.bak\n"[..]
        );
    }

    #[test]
    fn save_worktree_file_body_writes_bytes_verbatim() {
        let fixture = Fixture::new();
        // CRLF content in a source-shaped file is the whole point of the
        // verbatim promise: the fixture pins autocrlf off so a normalization
        // anywhere in the lane (or a git filter on the way) would show up as
        // a byte difference against the exact body submitted.
        let fixture_body = "first\r\nsecond\r\n";
        fixture.write("a.txt", "old\n");
        let mut repo = fixture.repo();
        repo.save_worktree_file_body(
            &RepoPath::new("a.txt").expect("path"),
            fixture_body.as_bytes(),
            Some(&token_of("old\n")),
        )
        .expect("save");
        assert_eq!(
            fs::read(fixture.path().join("a.txt")).expect("read"),
            fixture_body.as_bytes()
        );
        // The edit loop closes the same way the ignore lane's does: the token
        // the next read mints accepts another save of the same body.
        let fresh = fs::read(fixture.path().join("a.txt")).expect("read");
        repo.save_worktree_file_body(
            &RepoPath::new("a.txt").expect("path"),
            fixture_body.as_bytes(),
            Some(&blob_token(&fresh).expect("hash")),
        )
        .expect("save again with re-minted token");
    }

    #[test]
    fn save_worktree_file_body_refuses_when_disk_changed_under_the_editor() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "seen-by-editor\n");
        let token = token_of("seen-by-editor\n");
        fixture.write("a.txt", "written-by-other-tool\n");
        let mut repo = fixture.repo();
        let error = repo
            .save_worktree_file_body(
                &RepoPath::new("a.txt").expect("path"),
                b"editor\n",
                Some(&token),
            )
            .expect_err("drifted disk must refuse");
        assert_eq!(error.code, crate::ports::E_EDIT_STALE);
        assert_eq!(error.message_key, "edit.save.stale");
        // The refusal is total: the concurrent writer's bytes stand untouched,
        // and no temp file was left beside them.
        assert_eq!(
            fs::read(fixture.path().join("a.txt")).expect("read"),
            b"written-by-other-tool\n"
        );
    }

    #[test]
    fn save_worktree_file_body_creates_absent_paths_including_missing_parents() {
        let fixture = Fixture::new();
        let mut repo = fixture.repo();
        // Absent + token `None` is the create-on-save shape; `deep/nested`
        // does not exist and must be grown (port contract: the path names a
        // file the change list already showed the user, unlike the ignore
        // lane's address discipline asserted above).
        repo.save_worktree_file_body(
            &RepoPath::new("deep/nested/new.txt").expect("path"),
            b"created\n",
            None,
        )
        .expect("create through missing parents");
        assert_eq!(
            fs::read(fixture.path().join("deep/nested/new.txt")).expect("read"),
            b"created\n"
        );
    }

    #[test]
    fn save_worktree_file_body_refuses_existence_flips_in_both_directions() {
        let fixture = Fixture::new();
        let path = RepoPath::new("a.txt").expect("path");
        let mut repo = fixture.repo();
        // The editor saw "absent" (token `None`); the file appeared since.
        fixture.write("a.txt", "appeared\n");
        let error = repo
            .save_worktree_file_body(&path, b"body\n", None)
            .expect_err("absent -> present flip must refuse");
        assert_eq!(error.code, crate::ports::E_EDIT_STALE);
        assert_eq!(
            fs::read(fixture.path().join("a.txt")).expect("read"),
            b"appeared\n",
            "refusal must not overwrite the file that appeared"
        );
        // The editor saw content; the file vanished since — and an absent
        // path with a `Some` token must not be resurrected either.
        let token = token_of("appeared\n");
        fs::remove_file(fixture.path().join("a.txt")).expect("remove");
        let error = repo
            .save_worktree_file_body(&path, b"body\n", Some(&token))
            .expect_err("present -> absent flip must refuse");
        assert_eq!(error.code, crate::ports::E_EDIT_STALE);
        assert!(
            !fixture.path().join("a.txt").exists(),
            "refusal must not resurrect the deleted file"
        );
    }

    #[test]
    fn save_worktree_file_body_reports_a_file_shaped_parent_as_io_failure() {
        let fixture = Fixture::new();
        // `not-a-dir` is a file, so `not-a-dir/x.txt` cannot exist or be
        // created: the honest answer is the OS's own (NotADirectory-shaped io
        // error), not a panic and not a fabricated success. `write_atomic`'s
        // `create_dir_all` is where the OS says no.
        fixture.write("not-a-dir", "file\n");
        let mut repo = fixture.repo();
        let error = repo
            .save_worktree_file_body(
                &RepoPath::new("not-a-dir/x.txt").expect("path"),
                b"body\n",
                None,
            )
            .expect_err("a file cannot parent a new file");
        assert_eq!(error.code, crate::ports::E_IO);
    }

    #[test]
    fn save_worktree_file_body_refuses_a_symlink_and_leaves_its_target_untouched() {
        let fixture = Fixture::new();
        fixture.write("real.txt", "target bytes\n");
        let link = fixture.path().join("link.txt");
        let target = fixture.path().join("real.txt");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&target, &link).is_ok();
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&target, &link).is_ok();
        #[cfg(not(any(windows, unix)))]
        let made = false;
        if !made {
            // Same withheld-privilege skip as the fsread symlink tests.
            return;
        }
        let mut repo = fixture.repo();
        // `None` is the shape that makes the token gate alone dangerous here:
        // disk reads NotFile (no mintable token) and the editor saw absent,
        // so only the write-time kind check can refuse before the rename
        // replaces the link itself.
        let error = repo
            .save_worktree_file_body(&RepoPath::new("link.txt").expect("path"), b"body\n", None)
            .expect_err("a symlink is not editable");
        assert_eq!(error.code, crate::ports::E_EDIT_NOT_FILE);
        assert_eq!(error.message_key, "edit.save.not_file");
        assert_eq!(
            fs::read(fixture.path().join("real.txt")).expect("read"),
            b"target bytes\n",
            "the refusal must not have followed the link"
        );
        assert!(
            link.symlink_metadata().is_ok(),
            "the link itself must survive"
        );
    }

    #[test]
    fn commit_preserves_executable_bit_from_index() {
        let fixture = Fixture::new();
        fixture.write("run.sh", "#!/bin/sh\n");
        fixture.git(&["add", "run.sh"]);
        // The bit can only come from the index on Windows.
        fixture.git(&["update-index", "--chmod=+x", "run.sh"]);
        fixture.git(&["commit", "-q", "-m", "exec"]);
        fixture.write("run.sh", "#!/bin/sh\necho hi\n");
        fixture.git(&["add", "run.sh"]);

        let mut repo = fixture.repo();
        let author = signature("Ada", "ada@example.com", 1_700_000_000);
        let request = fixture.request("update exec", &["run.sh"], false);
        repo.commit_paths(&request, &author, &author)
            .expect("commit");
        assert!(fixture
            .git(&["ls-tree", "HEAD", "run.sh"])
            .starts_with("100755 "));
    }

    #[test]
    fn reset_paths_on_unborn_head_unstages_entries() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.git(&["add", "a.txt"]);
        let mut repo = fixture.repo();
        repo.reset_paths(&[RepoPath::new("a.txt").expect("path")])
            .expect("reset");
        assert!(repo.staged_changes().expect("staged").is_empty());
        assert_eq!(fixture.git(&["status", "--porcelain=v2"]), "? a.txt");
    }

    #[test]
    fn delete_untracked_removes_directories_and_ignores_missing() {
        let fixture = Fixture::new();
        fixture.write("scratch/one.txt", "1\n");
        fixture.write("scratch/nested/two.txt", "2\n");
        fixture.write("note.txt", "n\n");
        let mut repo = fixture.repo();
        let paths = vec![
            RepoPath::new("scratch").expect("path"),
            RepoPath::new("note.txt").expect("path"),
            RepoPath::new("missing.txt").expect("path"),
        ];
        repo.delete_untracked(&paths).expect("delete");
        assert!(!fixture.path().join("scratch").exists());
        assert!(!fixture.path().join("note.txt").exists());
    }

    fn rp(s: &str) -> RepoPath {
        RepoPath::new(s).expect("repo path")
    }

    #[test]
    fn rename_moves_blockers_within_their_own_directory() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "tracked\n");
        fixture.commit_all("base");
        // Both blocker shapes the occupancy predicate produces: a leaf file and a
        // directory standing where the entry wants to write (`sub` in
        // `.tmp/stashprobe-1212/out12c.log`, the case that makes a plain
        // `mv sub/deep.txt …` impossible).
        fixture.write("z.txt", "mine\n");
        fixture.write("sub/blocker.txt", "mine\n");
        let mut repo = fixture.repo();
        let moves = vec![
            (rp("z.txt"), rp("z.txt.ai-git-conflict")),
            (rp("sub"), rp("sub.ai-git-conflict")),
        ];
        repo.rename_worktree_paths(&moves).expect("rename");
        assert!(!fixture.path().join("z.txt").exists());
        assert!(!fixture.path().join("sub").exists());
        assert_eq!(
            fs::read_to_string(fixture.path().join("z.txt.ai-git-conflict")).expect("read"),
            "mine\n"
        );
        assert_eq!(
            fs::read_to_string(fixture.path().join("sub.ai-git-conflict/blocker.txt"))
                .expect("read"),
            "mine\n"
        );
        // The measured reason the new names are reported to the user: a moved-aside
        // file is not invisible, it reads as untracked work (out12.log shows both
        // names as `??` rows after a successful pop).
        let status = fixture.git(&["status", "--porcelain=v2", "--untracked-files=all"]);
        assert!(status.contains("? z.txt.ai-git-conflict"), "{status}");
        assert!(
            status.contains("? sub.ai-git-conflict/blocker.txt"),
            "{status}"
        );
    }

    #[test]
    fn rename_refuses_a_destination_outside_the_source_directory() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "tracked\n");
        fixture.commit_all("base");
        fixture.write("z.txt", "mine\n");
        fixture.write("other/keep.txt", "keep\n");
        let mut repo = fixture.repo();
        let error = repo
            .rename_worktree_paths(&[(rp("z.txt"), rp("other/z.txt.ai-git-conflict"))])
            .expect_err("not a sibling");
        assert_eq!(error.code, crate::ports::E_STASH_RENAME_CONFLICT);
        assert_eq!(error.message_key, "stash.rename_conflict");
        assert!(fixture.path().join("z.txt").exists());
        assert!(!fixture.path().join("other/z.txt.ai-git-conflict").exists());
    }

    #[test]
    fn rename_refuses_a_source_the_index_knows() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit_all("base");
        // Staged after the commit: tracked without being committed, which is exactly
        // what a stale in-memory index would miss and what the reload catches.
        fixture.write("a.txt", "two\n");
        fixture.git(&["add", "a.txt"]);
        let mut repo = fixture.repo();
        let error = repo
            .rename_worktree_paths(&[(rp("a.txt"), rp("a.txt.ai-git-conflict"))])
            .expect_err("tracked");
        assert_eq!(error.code, crate::ports::E_STASH_RENAME_CONFLICT);
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "two\n"
        );
    }

    #[test]
    fn rename_refuses_the_whole_plan_when_any_pair_is_stale() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "tracked\n");
        fixture.commit_all("base");
        fixture.write("first.txt", "1\n");
        let mut repo = fixture.repo();
        // The second source vanished between the confirmation and the click (the
        // user deleted it in Explorer). The first pair is perfectly valid — and must
        // not move, because the dialog described a plan that no longer exists.
        let error = repo
            .rename_worktree_paths(&[
                (rp("first.txt"), rp("first.txt.ai-git-conflict")),
                (rp("gone.txt"), rp("gone.txt.ai-git-conflict")),
            ])
            .expect_err("stale plan");
        assert_eq!(error.code, crate::ports::E_STASH_RENAME_CONFLICT);
        assert_eq!(
            fs::read_to_string(fixture.path().join("first.txt")).expect("read"),
            "1\n"
        );
        assert!(!fixture.path().join("first.txt.ai-git-conflict").exists());
    }

    #[test]
    fn rename_undoes_the_pairs_that_landed_when_the_os_refuses() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "tracked\n");
        fixture.commit_all("base");
        fixture.write("first.txt", "1\n");
        let mut repo = fixture.repo();
        // Two pairs sharing one source: validation passes both (each half is checked
        // against the disk as it was when the plan was read) and the second
        // `fs::rename` then fails because the first pair already moved the file.
        // The domain never builds a duplicate source — blockers are deduped — but it
        // is the only deterministic way to make a rename fail *after* one landed,
        // which is what the undo exists for.
        let error = repo
            .rename_worktree_paths(&[
                (rp("first.txt"), rp("first.txt.ai-git-conflict")),
                (rp("first.txt"), rp("first.txt.ai-git-conflict.2")),
            ])
            .expect_err("second rename");
        assert_eq!(error.code, crate::ports::E_STASH_RENAME_FAILED);
        assert_eq!(error.message_key, "stash.rename_failed");
        // Reversed: the tree is back to what the confirmation described.
        assert_eq!(
            fs::read_to_string(fixture.path().join("first.txt")).expect("read"),
            "1\n"
        );
        assert!(!fixture.path().join("first.txt.ai-git-conflict").exists());
        assert!(!fixture.path().join("first.txt.ai-git-conflict.2").exists());
    }

    #[test]
    fn rename_of_an_empty_plan_is_a_no_op() {
        // Reachable: the blockade is re-read before the rename, so a tree the user
        // cleared in another window yields an empty plan rather than a refusal.
        let fixture = Fixture::new();
        fixture.write("a.txt", "tracked\n");
        fixture.commit_all("base");
        let mut repo = fixture.repo();
        repo.rename_worktree_paths(&[]).expect("empty plan");
    }

    fn oid(hex: &str) -> Oid {
        Oid::from_hex(hex).expect("oid")
    }

    #[test]
    fn create_branch_creates_ref_and_checks_out_safely() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let first = fixture.commit_all("first");
        fixture.write("a.txt", "two\n");
        fixture.commit_all("second");

        let mut repo = fixture.repo();
        repo.create_branch("feature/login", oid(&first), false)
            .expect("create");
        assert_eq!(fixture.git(&["rev-parse", "feature/login"]), first);
        assert_eq!(fixture.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "main");
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "two\n"
        );

        repo.create_branch("topic", oid(&first), true)
            .expect("create and checkout");
        assert_eq!(fixture.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "topic");
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), first);
        // The checkout happened before HEAD moved, so files match the branch.
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "one\n"
        );

        let exists = repo
            .create_branch("topic", oid(&first), false)
            .expect_err("duplicate");
        assert_eq!(exists.code, "E_BRANCH_EXISTS");
        assert_eq!(exists.message_key, "branch.exists");

        let invalid = repo
            .create_branch("bad..name", oid(&first), false)
            .expect_err("invalid");
        assert_eq!(invalid.code, "E_INVALID_REF");
        assert_eq!(invalid.message_key, "refname.invalid");
    }

    #[test]
    fn rename_branch_handles_current_branch_and_missing_source() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit_all("first");
        fixture.git(&["branch", "old"]);

        let mut repo = fixture.repo();
        repo.rename_branch("old", "renamed").expect("rename");
        assert_eq!(
            fixture.git(&["rev-parse", "renamed"]),
            fixture.git(&["rev-parse", "main"])
        );
        assert_eq!(fixture.git(&["branch", "--list", "old"]), "");

        repo.checkout_branch("renamed").expect("checkout");
        repo.rename_branch("renamed", "current-renamed")
            .expect("rename current");
        assert_eq!(
            fixture.git(&["rev-parse", "--abbrev-ref", "HEAD"]),
            "current-renamed"
        );

        let missing = repo.rename_branch("nope", "other").expect_err("missing");
        assert_eq!(missing.code, "E_BRANCH_NOT_FOUND");
        assert_eq!(missing.message_key, "branch.not_found");

        let invalid = repo
            .rename_branch("current-renamed", "bad name")
            .expect_err("invalid");
        assert_eq!(invalid.code, "E_INVALID_REF");
    }

    #[test]
    fn delete_branch_guards_checked_out_and_unmerged() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit_all("first");
        fixture.git(&["checkout", "-q", "-b", "side"]);
        fixture.write("a.txt", "side\n");
        fixture.commit_all("side commit");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.git(&["branch", "merged"]);

        let mut repo = fixture.repo();
        let unmerged = repo.delete_branch("side", false).expect_err("unmerged");
        assert_eq!(unmerged.code, "E_BRANCH_NOT_MERGED");
        assert_eq!(unmerged.message_key, "branch.not_merged");

        repo.delete_branch("merged", false).expect("merged delete");
        assert_eq!(fixture.git(&["branch", "--list", "merged"]), "");

        repo.delete_branch("side", true).expect("force delete");
        assert_eq!(fixture.git(&["branch", "--list", "side"]), "");

        let checked_out = repo.delete_branch("main", true).expect_err("checked out");
        assert_eq!(checked_out.code, "E_BRANCH_CHECKED_OUT");
        assert_eq!(checked_out.message_key, "branch.checked_out");
    }

    #[test]
    fn set_upstream_writes_branch_remote_and_merge() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit_all("first");

        let mut repo = fixture.repo();
        repo.set_upstream("main", "origin/main").expect("upstream");
        assert_eq!(
            fixture.git(&["config", "--get", "branch.main.remote"]),
            "origin"
        );
        assert_eq!(
            fixture.git(&["config", "--get", "branch.main.merge"]),
            "refs/heads/main"
        );

        repo.set_upstream("main", "refs/heads/local-only")
            .expect("full ref upstream");
        assert_eq!(fixture.git(&["config", "--get", "branch.main.remote"]), ".");
        assert_eq!(
            fixture.git(&["config", "--get", "branch.main.merge"]),
            "refs/heads/local-only"
        );

        let invalid = repo
            .set_upstream("main", "nope")
            .expect_err("invalid upstream");
        assert_eq!(invalid.code, "E_INVALID_UPSTREAM");
        assert_eq!(invalid.message_key, "upstream.invalid");
    }

    #[test]
    fn create_tag_lightweight_and_annotated_then_delete() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let head = fixture.commit_all("first");

        let mut repo = fixture.repo();
        repo.create_tag("v1", oid(&head), None)
            .expect("lightweight");
        assert_eq!(fixture.git(&["cat-file", "-t", "v1"]), "commit");

        repo.create_tag("v2", oid(&head), Some("release two"))
            .expect("annotated");
        assert_eq!(fixture.git(&["cat-file", "-t", "v2"]), "tag");
        assert!(fixture
            .git(&["tag", "-n1", "--list", "v2"])
            .contains("release two"));

        let exists = repo.create_tag("v1", oid(&head), None).expect_err("exists");
        assert_eq!(exists.code, "E_TAG_EXISTS");
        assert_eq!(exists.message_key, "tag.exists");

        repo.delete_tag("v1").expect("delete");
        assert_eq!(fixture.git(&["tag", "--list", "v1"]), "");

        let missing = repo.delete_tag("v1").expect_err("missing");
        assert_eq!(missing.code, "E_TAG_NOT_FOUND");

        let invalid = repo
            .create_tag("bad tag", oid(&head), None)
            .expect_err("invalid");
        assert_eq!(invalid.code, "E_INVALID_REF");
    }

    #[test]
    fn stash_push_apply_pop_drop_roundtrip() {
        let fixture = Fixture::new();
        fixture.write("tracked.txt", "one\n");
        fixture.commit_all("base");
        fixture.write("tracked.txt", "two\n");
        fixture.write("untracked.txt", "new\n");

        let mut repo = fixture.repo();
        let stashed = repo.stash_push("WIP on main", true).expect("stash");
        assert!(!stashed.is_zero());
        assert_eq!(
            fixture.git(&["stash", "list", "--format=%gd %gs"]),
            "stash@{0} On main: WIP on main"
        );
        // The untracked file was part of the stash and left the worktree.
        assert!(!fixture.path().join("untracked.txt").exists());
        assert_eq!(
            fs::read_to_string(fixture.path().join("tracked.txt")).expect("read"),
            "one\n"
        );

        let empty = repo.stash_push("WIP on main", false).expect_err("empty");
        assert_eq!(empty.code, "E_STASH_EMPTY");
        assert_eq!(empty.message_key, "stash.nothing_to_stash");

        repo.stash_apply("stash@{0}", false).expect("apply");
        assert_eq!(
            fs::read_to_string(fixture.path().join("tracked.txt")).expect("read"),
            "two\n"
        );
        // Apply keeps the entry.
        assert_eq!(
            fixture.git(&["stash", "list", "--format=%gs"]),
            "On main: WIP on main"
        );

        fixture.git(&["reset", "--hard"]);
        fixture.git(&["clean", "-q", "-fd"]);
        repo.stash_drop("stash@{0}").expect("drop");
        assert_eq!(fixture.git(&["stash", "list"]), "");

        // Pop applies and removes the entry in one step.
        fixture.write("tracked.txt", "three\n");
        repo.stash_push("WIP on main", false).expect("stash again");
        assert_eq!(
            fs::read_to_string(fixture.path().join("tracked.txt")).expect("read"),
            "one\n"
        );
        repo.stash_apply("stash@{0}", true).expect("pop");
        assert_eq!(fixture.git(&["stash", "list"]), "");
        assert_eq!(
            fs::read_to_string(fixture.path().join("tracked.txt")).expect("read"),
            "three\n"
        );

        let invalid = repo
            .stash_apply("HEAD@{0}", false)
            .expect_err("invalid selector");
        assert_eq!(invalid.code, "E_STASH_INVALID_SELECTOR");
        assert_eq!(invalid.message_key, "stash.invalid_selector");

        let missing = repo.stash_drop("stash@{0}").expect_err("missing stash");
        assert_eq!(missing.code, "E_STASH_NOT_FOUND");
    }

    fn scoped_request(
        message: &str,
        keep_index: bool,
        untracked: bool,
        paths: &[&str],
    ) -> stash::StashPushRequest {
        stash::StashPushRequest {
            message: Some(message.to_string()),
            include_untracked: untracked,
            keep_index,
            paths: paths.iter().map(|p| RepoPath::new(*p).unwrap()).collect(),
        }
    }

    #[test]
    fn stash_push_scoped_only_stashes_the_named_paths() {
        let fixture = Fixture::new();
        fixture.write("keep.txt", "one\n");
        fixture.write("shelve.txt", "one\n");
        fixture.commit_all("base");
        fixture.write("keep.txt", "modified but kept\n");
        fixture.write("shelve.txt", "stashed\n");

        let mut repo = fixture.repo();
        let oid = repo
            .stash_push_scoped(&scoped_request("part", false, false, &["shelve.txt"]))
            .expect("scoped push");
        assert!(!oid.is_zero());
        // Only the scoped file went back to HEAD; the other stays modified.
        assert_eq!(
            fs::read_to_string(fixture.path().join("shelve.txt")).expect("read"),
            "one\n"
        );
        assert_eq!(
            fs::read_to_string(fixture.path().join("keep.txt")).expect("read"),
            "modified but kept\n"
        );
        assert_eq!(
            fixture.git(&["stash", "list", "--format=%gs"]),
            "On main: part"
        );
    }

    #[test]
    fn stash_push_keep_index_round_trips_through_apply() {
        let fixture = Fixture::new();
        fixture.write("file.txt", "one\n");
        fixture.commit_all("base");
        fixture.write("file.txt", "staged version\n");
        fixture.git(&["add", "file.txt"]);

        let mut repo = fixture.repo();
        repo.stash_push_scoped(&scoped_request("test drive", true, false, &[]))
            .expect("keep-index push");
        // The change is stashed *and* still present (staged) — that is the
        // whole point of keep-index: test the staged state, then restore.
        assert_eq!(
            fs::read_to_string(fixture.path().join("file.txt")).expect("read"),
            "staged version\n"
        );
        assert_eq!(
            fixture.git(&["stash", "list", "--format=%gs"]),
            "On main: test drive"
        );
        // Measured: git applies an entry whose content the index still holds and
        // exits 0 (libgit2 refuses this with "1 uncommitted changes exist in the
        // index", which is why apply is on the shell lane). The entry survives an
        // apply either way, so the user can still drop it deliberately.
        repo.stash_apply("stash@{0}", false).expect("apply");
        assert_eq!(
            fs::read_to_string(fixture.path().join("file.txt")).expect("read"),
            "staged version\n"
        );
        // Still the same staged modification — the apply had nothing new to add.
        // Asserted through the two diffs rather than `status --porcelain`: the
        // fixture trims output, which erases the leading space that distinguishes
        // an unstaged entry, and "which half of the index holds it" is the
        // statement worth pinning here anyway.
        assert_eq!(
            fixture.git(&["diff", "--cached", "--name-only"]),
            "file.txt"
        );
        assert_eq!(fixture.git(&["diff", "--name-only"]), "");
        assert_eq!(fixture.git(&["stash", "list", "--format=%gd"]), "stash@{0}");

        // Popping the same entry once the worktree is clean removes it (measured:
        // exit 0, entry gone, content restored as an *unstaged* modification
        // because `stash pop` does not restore the index by default).
        fixture.git(&["reset", "--hard"]);
        assert_eq!(fixture.git(&["status", "--porcelain"]), "");
        repo.stash_apply("stash@{0}", true).expect("pop");
        assert_eq!(fixture.git(&["stash", "list"]), "");
        assert_eq!(fixture.git(&["diff", "--name-only"]), "file.txt");
        assert_eq!(fixture.git(&["diff", "--cached", "--name-only"]), "");
        assert_eq!(
            fs::read_to_string(fixture.path().join("file.txt")).expect("read"),
            "staged version\n"
        );
    }

    #[test]
    fn stash_push_scoped_untracked_directory_is_removed_as_a_unit() {
        // Measured: `--include-untracked -- ':(literal)dir'` stashes the
        // untracked-only directory and deletes it from the worktree.
        let fixture = Fixture::new();
        fixture.write("tracked.txt", "one\n");
        fixture.commit_all("base");
        fixture.write("scratch/notes.md", "draft\n");

        let mut repo = fixture.repo();
        repo.stash_push_scoped(&scoped_request("scratch", false, true, &["scratch"]))
            .expect("untracked scope");
        assert!(!fixture.path().join("scratch/notes.md").exists());
        assert_eq!(
            fixture.git(&["stash", "list", "--format=%gs"]),
            "On main: scratch"
        );
    }

    #[test]
    fn scoped_push_without_a_captured_change_never_reports_success() {
        // The case a user reaches by selecting a directory whose files are
        // unchanged: measured, git exits 0 and writes NO entry, so an
        // exit-code-only implementation reports a stash that does not exist.
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit_all("base");

        let mut repo = fixture.repo();
        let error = repo
            .stash_push_scoped(&scoped_request("nothing", false, false, &["a.txt"]))
            .expect_err("a clean path stashes nothing");
        assert_eq!(error.code, "E_STASH_EMPTY_SCOPE");
        assert_eq!(error.message_key, "stash.empty_scope");
        // The detail names the scope the user chose, not a generic failure.
        assert_eq!(error.context.as_deref(), Some("a.txt"));
        assert_eq!(fixture.git(&["stash", "list"]), "");
    }

    #[test]
    fn scoped_push_of_an_unknown_path_keeps_git_sentence_as_context() {
        // Measured: an unmatched pathspec is refused with exit 128 and "did not
        // match any file(s) known to git". The session refuses an empty selection
        // up front, so reaching the adapter this way is a race (the file vanished
        // after the status read); the engine keeps git's sentence rather than
        // classifying it, because matching stderr text is locale-dependent.
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit_all("base");
        fixture.write("a.txt", "two\n");

        let mut repo = fixture.repo();
        let error = repo
            .stash_push_scoped(&scoped_request("ghost", false, false, &["ghost.txt"]))
            .expect_err("git refuses an unknown pathspec");
        assert_eq!(error.code, "E_STASH_FAILED");
        assert_eq!(error.message_key, "stash.failed");
        assert!(
            error
                .context
                .as_deref()
                .unwrap_or_default()
                .contains("did not match any file"),
            "context was {:?}",
            error.context
        );
        assert_eq!(fixture.git(&["stash", "list"]), "");
        // The refusal left the real change untouched.
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "two\n"
        );
    }

    fn restore_request(commit: &str, paths: &[&str]) -> restore::RestoreRequest {
        restore::RestoreRequest {
            commit: Oid::from_hex(commit).expect("fixture oid"),
            paths: paths.iter().map(|p| RepoPath::new(*p).unwrap()).collect(),
            // Hooks off, the way the 2.11.2 「Git hooks 开关」 default reaches this lane: a fixture must
            // not depend on a `post-checkout` hook existing, and the flag's own shape is
            // pinned by `restore::restore_argv`'s unit tests rather than by a spawn.
            run_hooks: false,
        }
    }

    #[test]
    fn restore_writes_the_worktree_and_leaves_a_staged_half_alone() {
        // The whole reason this lane exists instead of `checkout <commit> -- <path>`:
        // measured probe8 W1/W2, `restore --worktree` keeps a staged modification exactly
        // as the user left it, while checkout stages what it writes.
        let fixture = Fixture::new();
        fixture.write("mine.txt", "one\n");
        fixture.write("other.txt", "one\n");
        let old = fixture.commit_all("base");
        fixture.write("mine.txt", "two\n");
        fixture.write("other.txt", "two\n");
        let newer = fixture.commit_all("newer");
        // Stage one file: the restore must neither promote nor discard it.
        fixture.write("other.txt", "staged on purpose\n");
        fixture.git(&["add", "other.txt"]);

        let mut repo = fixture.repo();
        repo.restore_from_commit(&restore_request(&old, &["mine.txt", "other.txt"]))
            .expect("restore");

        assert_eq!(
            fs::read_to_string(fixture.path().join("mine.txt")).expect("read"),
            "one\n"
        );
        assert_eq!(
            fs::read_to_string(fixture.path().join("other.txt")).expect("read"),
            "one\n"
        );
        // The index still holds what the user staged, which is the half checkout would
        // have destroyed, and the ref still points where it did.
        assert_eq!(fixture.git(&["show", ":other.txt"]), "staged on purpose");
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), newer);
        // A worktree-only write moves no index entry, so `mine.txt` is still staged at the
        // newer blob even though its worktree content is now the older blob.
        assert_eq!(
            fixture.git(&["rev-parse", ":mine.txt"]),
            fixture.git(&["rev-parse", "HEAD:mine.txt"])
        );
    }

    #[test]
    fn restore_refuses_an_empty_path_list_before_touching_git() {
        // The session refuses `EmptySelection` first; this is the last line of defence in
        // front of a payload that would otherwise mean "every path in the repository".
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let head = fixture.commit_all("base");
        fixture.write("a.txt", "local work\n");

        let mut repo = fixture.repo();
        let error = repo
            .restore_from_commit(&restore_request(&head, &[]))
            .expect_err("an empty selection is never a whole-repository write");
        assert_eq!(error.code, "E_RESTORE_EMPTY_SCOPE");
        assert_eq!(error.message_key, "restore.nothing_selected");
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "local work\n"
        );
    }

    #[test]
    fn restore_names_a_path_the_source_commit_does_not_hold() {
        // Measured probe23 X1 / probe34 Z3: exit 1 with `did not match any file(s) known
        // to git` and **nothing written** — note that wording is *not* the classifier's
        // pathspec marker (`did not match any files`), so this assertion also pins the
        // fall-through to the `cat-file -e` oracle: the commit resolves, so the answer is
        // the path mismatch rather than a revision error.
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let head = fixture.commit_all("base");
        fixture.write("a.txt", "local work\n");

        let mut repo = fixture.repo();
        let error = repo
            .restore_from_commit(&restore_request(&head, &["a.txt", "absent.txt"]))
            .expect_err("a missing path rejects the batch");
        assert_eq!(error.code, "E_PATHSPEC_NO_MATCH");
        assert_eq!(error.message_key, "pathspec.no_match");
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "local work\n"
        );
    }

    #[test]
    fn restore_of_an_object_that_is_not_a_commit_is_a_revision_error() {
        // A well-formed but nonexistent oid: `--source=` refuses it with exit 128, which
        // is the same code as an index lock, so the oracle is what separates them
        // (probe34 O1/O2/O3). A tree oid would land here too, and `cat-file -e
        // <tree>^{commit}` refuses it, which is the honest answer: the row the user
        // clicked does not name a commit.
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit_all("base");
        let nowhere = "deadbeef00000000000000000000000000000000";

        let mut repo = fixture.repo();
        let error = repo
            .restore_from_commit(&restore_request(nowhere, &["a.txt"]))
            .expect_err("nothing resolves");
        assert_eq!(error.code, "E_UNKNOWN_REVISION");
        assert_eq!(error.message_key, "revision.unknown");
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "one\n"
        );
    }

    #[test]
    fn restore_of_a_locked_index_reports_the_lock_not_a_path_failure() {
        // The lock is the one failure that also *repairs*: it proves a second writer had
        // the repository open, so the cached index is stale by construction (probe34 Z4)
        // and the lane reloads it before returning. The assertion that matters commercially
        // is that the user gets `E_INDEX_LOCK` rather than the pathspec or incomplete
        // codes, which would tell them to change the selection when nothing about the
        // selection is wrong. Note what the code deliberately does *not* carry:
        // `IndexLock`'s recovery is `NoSafeAction`, not a retry — see the rule in
        // `errorscan`'s recovery docs, which withholds an action precisely because a
        // second writer may still be mid-transaction.
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let head = fixture.commit_all("base");
        fixture.write("a.txt", "local work\n");
        fs::write(fixture.path().join(".git/index.lock"), "").expect("occupy the index lock");

        let mut repo = fixture.repo();
        let error = repo
            .restore_from_commit(&restore_request(&head, &["a.txt"]))
            .expect_err("the index is locked");
        assert_eq!(error.code, "E_INDEX_LOCK");
        assert_eq!(error.message_key, "error.index_lock");
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "local work\n"
        );
    }

    #[test]
    fn stash_apply_reports_a_missing_entry_rather_than_an_unrelated_commit() {
        // A bare `stash@{N}` can resolve through the HEAD reflog when the stash
        // ref is absent, which would apply an unrelated commit. The write lane
        // qualifies the ref before probing, so both "no stash at all" (measured
        // exit 1) and "index out of range" (exit 128) become `stash.not_found`.
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit_all("base");
        fixture.write("a.txt", "two\n");

        let mut repo = fixture.repo();
        let missing = repo
            .stash_apply("stash@{0}", false)
            .expect_err("no stash ref exists");
        assert_eq!(missing.code, "E_STASH_NOT_FOUND");
        assert_eq!(missing.message_key, "stash.not_found");

        repo.stash_push("WIP on main", false).expect("stash");
        let out_of_range = repo
            .stash_apply("stash@{4}", true)
            .expect_err("only one entry exists");
        assert_eq!(out_of_range.code, "E_STASH_NOT_FOUND");
        // The one real entry is untouched by the refused call.
        assert_eq!(fixture.git(&["stash", "list", "--format=%gd"]), "stash@{0}");
    }

    #[test]
    fn stash_refusal_against_an_unmerged_index_is_not_reported_as_success() {
        // The ambiguity that makes an exit-code-only rule wrong: with conflicts
        // already parked, git refuses a second pop with exit 128 ("unmerged") and
        // changes nothing. "Conflicts exist ⇒ success" would tell the user the
        // entry was applied. The stage *delta* is what distinguishes the two.
        let fixture = Fixture::new();
        fixture.write("file.txt", "base\n");
        fixture.commit_all("base");
        fixture.write("file.txt", "stashed\n");
        let mut repo = fixture.repo();
        repo.stash_push("WIP on main", false).expect("stash");
        fixture.write("file.txt", "committed\n");
        fixture.commit_all("diverge");

        repo.stash_apply("stash@{0}", true)
            .expect("a conflicted pop is a state, not an error");
        assert!(!fixture.git(&["ls-files", "-u"]).is_empty());
        // A conflicted pop keeps the entry so nothing is lost.
        assert_eq!(fixture.git(&["stash", "list", "--format=%gd"]), "stash@{0}");

        let second = repo
            .stash_apply("stash@{0}", true)
            .expect_err("git refuses to pop into its own conflict");
        assert_eq!(second.code, "E_STASH_FAILED");
        assert_eq!(fixture.git(&["stash", "list", "--format=%gd"]), "stash@{0}");
    }

    /// `.tmp/r82b-mixed.log` H1 and `.tmp/r82e-quiet.log` Q1 re-driven at the adapter:
    /// an entry with *both* halves popped against an obstacle on its untracked half.
    /// The adapter is the layer with no pre-check (the pre-check lives in the session
    /// and can be raced), so this is the arm that must surface
    /// `E_STASH_RESTORE_PARTIAL` rather than the generic failure — with the file-shape
    /// sentence and the obstacle named, because the user's next two steps depend on
    /// knowing *which* half landed and *what* is in the way.
    #[test]
    fn stash_pop_blocked_on_its_untracked_half_reports_a_partial_restore() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        fixture.commit_all("base");
        fixture.write("a.txt", "stashed-edit\n");
        fixture.write("new.txt", "stashed-new\n");
        let mut repo = fixture.repo();
        repo.stash_push("WIP on main", true).expect("stash");

        // The obstacle: the user's own file now occupies the stashed untracked name.
        fixture.write("new.txt", "user-bytes\n");

        let error = repo
            .stash_apply("stash@{0}", true)
            .expect_err("git refuses the untracked half");
        assert_eq!(error.code, crate::ports::E_STASH_RESTORE_PARTIAL);
        assert_eq!(error.message_key, "stash.restore_partial_file");
        assert_eq!(error.context.as_deref(), Some("new.txt"));
        // H1's three state assertions, at the adapter: the entry survived, the
        // tracked half landed *unstaged*, and the user's bytes were never touched.
        assert_eq!(fixture.git(&["stash", "list", "--format=%gd"]), "stash@{0}");
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "stashed-edit\n"
        );
        assert_eq!(fixture.git(&["diff", "--cached", "--name-only"]), "");
        assert!(fixture.git(&["diff", "--name-only"]).contains("a.txt"));
        assert_eq!(
            fs::read_to_string(fixture.path().join("new.txt")).expect("read"),
            "user-bytes\n"
        );
    }

    /// `.tmp/r82e-quiet.log` Q3 at the adapter: the directory shape — a *file* sits
    /// where the entry's untracked `x/data.txt` needs a directory. Different obstacle,
    /// different sentence ("move that file aside" vs "the name is taken"), so the
    /// adapter must propagate the shape the classifier found, not collapse it.
    #[test]
    fn stash_pop_blocked_by_a_file_in_a_directorys_place_reports_the_dir_shape() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        fixture.commit_all("base");
        fixture.write("a.txt", "stashed-edit\n");
        fixture.write("x/data.txt", "stashed-data\n");
        let mut repo = fixture.repo();
        repo.stash_push("WIP on main", true).expect("stash");

        fixture.write("x", "user-file\n");

        let error = repo
            .stash_apply("stash@{0}", true)
            .expect_err("git cannot create the directory");
        assert_eq!(error.code, crate::ports::E_STASH_RESTORE_PARTIAL);
        assert_eq!(error.message_key, "stash.restore_partial_dir");
        assert_eq!(error.context.as_deref(), Some("x"));
        assert_eq!(fixture.git(&["stash", "list", "--format=%gd"]), "stash@{0}");
        assert_eq!(
            fs::read_to_string(fixture.path().join("x")).expect("read"),
            "user-file\n"
        );
    }

    #[test]
    fn reset_soft_mixed_hard_move_ref_index_and_worktree() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let first = fixture.commit_all("first");
        fixture.write("a.txt", "two\n");
        fixture.commit_all("second");

        fixture.write("staged.txt", "staged\n");
        fixture.git(&["add", "staged.txt"]);
        fixture.write("a.txt", "dirty\n");

        let mut repo = fixture.repo();
        repo.reset_to(oid(&first), ResetMode::Soft).expect("soft");
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), first);
        assert!(fixture
            .git(&["diff", "--cached", "--name-only"])
            .contains("staged.txt"));
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "dirty\n"
        );

        repo.reset_to(oid(&first), ResetMode::Mixed).expect("mixed");
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), first);
        assert_eq!(fixture.git(&["diff", "--cached", "--name-only"]), "");
        // Mixed leaves the worktree bytes alone; the dropped path is untracked.
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "dirty\n"
        );
        assert!(fixture
            .git(&["status", "--porcelain=v2"])
            .contains("? staged.txt"));

        repo.reset_to(oid(&first), ResetMode::Hard).expect("hard");
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), first);
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "one\n"
        );
        assert_eq!(fixture.git(&["diff", "--cached", "--name-only"]), "");
        assert_eq!(fixture.git(&["diff", "--name-only"]), "");
    }

    #[test]
    fn reset_keep_preserves_unrelated_local_changes_and_refuses_overlap() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.write("b.txt", "b1\n");
        let first = fixture.commit_all("first");
        fixture.write("a.txt", "two\n");
        let second = fixture.commit_all("second");

        // A local change to a file the reset does not touch survives --keep.
        fixture.write("b.txt", "b local\n");
        let mut repo = fixture.repo();
        repo.reset_to(oid(&first), ResetMode::Keep).expect("keep");
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), first);
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "one\n"
        );
        assert_eq!(
            fs::read_to_string(fixture.path().join("b.txt")).expect("read"),
            "b local\n"
        );

        // A local change the reset would overwrite aborts without moving HEAD.
        fixture.write("a.txt", "dirty\n");
        let error = repo
            .reset_to(oid(&second), ResetMode::Keep)
            .expect_err("keep refuses");
        assert_eq!(error.code, "E_RESET_FAILED");
        assert_eq!(error.message_key, "reset.failed");
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), first);
    }

    #[test]
    fn revert_handles_success_and_conflict() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit_all("base");
        fixture.write("a.txt", "two\n");
        let second = fixture.commit_all("second");

        let mut repo = fixture.repo();
        repo.revert_commit(oid(&second), false, None)
            .expect("revert");
        assert_eq!(fixture.git(&["show", "HEAD:a.txt"]), "one");
        assert_eq!(
            fixture.git(&["log", "-1", "--format=%s"]),
            "Revert \"second\""
        );

        // The reverted line was rewritten by a later commit: conflict state.
        fixture.write("a.txt", "three\n");
        fixture.commit_all("third");
        repo.revert_commit(oid(&second), false, None)
            .expect("a conflicting revert is a state");
        assert!(!fixture.git(&["ls-files", "-u"]).is_empty());
        assert_eq!(fixture.git(&["rev-parse", "REVERT_HEAD"]), second);
        fixture.git(&["revert", "--abort"]);
    }

    #[test]
    fn cherry_pick_handles_success_and_conflict() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        fixture.commit_all("base");
        fixture.git(&["checkout", "-q", "-b", "side"]);
        fixture.write("b.txt", "side\n");
        let side = fixture.commit_all("side change");
        fixture.git(&["checkout", "-q", "main"]);

        let mut repo = fixture.repo();
        repo.cherry_pick(oid(&side), false, None).expect("pick");
        assert_eq!(fixture.git(&["show", "HEAD:b.txt"]), "side");
        assert_eq!(fixture.git(&["log", "-1", "--format=%s"]), "side change");

        fixture.git(&["checkout", "-q", "-b", "conflict-side"]);
        fixture.write("a.txt", "conflict\n");
        let conflicting = fixture.commit_all("conflicting");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("a.txt", "main-side\n");
        fixture.commit_all("main-side");

        repo.cherry_pick(oid(&conflicting), false, None)
            .expect("a conflicting pick is a state");
        assert!(!fixture.git(&["ls-files", "-u"]).is_empty());
        assert_eq!(fixture.git(&["rev-parse", "CHERRY_PICK_HEAD"]), conflicting);
        fixture.git(&["cherry-pick", "--abort"]);
    }

    #[test]
    fn cherry_pick_and_revert_no_commit_stage_without_committing() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit_all("base");
        fixture.git(&["checkout", "-q", "-b", "side"]);
        fixture.write("b.txt", "side\n");
        let side = fixture.commit_all("side change");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("a.txt", "two\n");
        let second = fixture.commit_all("second");
        let head = fixture.git(&["rev-parse", "HEAD"]);

        let mut repo = fixture.repo();
        repo.cherry_pick(oid(&side), true, None)
            .expect("pick without commit");
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
        assert_eq!(fixture.git(&["diff", "--cached", "--name-only"]), "b.txt");

        fixture.git(&["reset", "-q", "--hard"]);
        repo.revert_commit(oid(&second), true, None)
            .expect("revert without commit");
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
        assert_eq!(fixture.git(&["diff", "--cached", "--name-only"]), "a.txt");
    }

    /// A merge picked without `-m` must refuse **before** spawning, and the refusal must
    /// carry the parent count. Pinned here rather than only in `merge_pick`'s unit tests
    /// because this is the layer where the count is read from a real object database —
    /// the failure mode a fabricated `parents: 2` cannot catch is reading the wrong number.
    ///
    /// Topology mirrors `.tmp/cpmerge-probe/probe6.log`: two distinct additions, picked
    /// onto a third commit, so neither `-m 1` nor `-m 2` can pass by accident.
    fn merge_fixture(fixture: &Fixture) -> String {
        fixture.write("a.txt", "base\n");
        fixture.commit_all("base");
        fixture.git(&["checkout", "-q", "-b", "side"]);
        fixture.write("b.txt", "side\n");
        fixture.commit_all("side change");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("c.txt", "main\n");
        fixture.commit_all("main change");
        fixture.git(&["merge", "-q", "--no-ff", "-m", "merge side", "side"]);
        fixture.git(&["rev-parse", "HEAD"])
    }

    #[test]
    fn merge_cherry_pick_without_mainline_refuses_before_spawning() {
        let fixture = Fixture::new();
        let merge = merge_fixture(&fixture);

        let mut repo = fixture.repo();
        let error = repo
            .cherry_pick(oid(&merge), false, None)
            .expect_err("a merge needs a mainline");
        assert_eq!(error.code, crate::ports::E_MERGE_PICK_NEEDS_MAINLINE);
        assert_eq!(error.message_key, "merge_pick.needs_choice");
        assert_eq!(error.context.as_deref(), Some("2"));
        // Nothing may be left behind: the whole point of refusing first is that there is
        // no sequencer to abort and no conflict banner to clear. Read as files rather
        // than through `fixture.git`, which asserts on exit status and so cannot ask
        // whether a ref is *absent*.
        assert!(!fixture.path().join(".git/CHERRY_PICK_HEAD").exists());
        assert!(!fixture.path().join(".git/sequencer").exists());
        assert!(fixture.git(&["ls-files", "-u"]).is_empty());
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), merge);
    }

    #[test]
    fn merge_revert_without_mainline_refuses_before_spawning() {
        let fixture = Fixture::new();
        let merge = merge_fixture(&fixture);

        let mut repo = fixture.repo();
        let error = repo
            .revert_commit(oid(&merge), false, None)
            .expect_err("a merge needs a mainline");
        assert_eq!(error.code, crate::ports::E_MERGE_PICK_NEEDS_MAINLINE);
        assert_eq!(error.message_key, "merge_pick.needs_choice");
        assert_eq!(error.context.as_deref(), Some("2"));
        assert!(!fixture.path().join(".git/REVERT_HEAD").exists());
        assert!(!fixture.path().join(".git/sequencer").exists());
        assert!(fixture.git(&["ls-files", "-u"]).is_empty());
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), merge);
    }

    /// `-m 1` and `-m 2` are both rc 0 and keep **different** halves of the merge
    /// (probe6). Asserted per option rather than merely "it ran": a plan that always
    /// emitted `-m 1` would pass a single-option test while silently ignoring the answer.
    ///
    /// The pick lands on a sibling branch, not on the merge's own descendant: on a
    /// descendant one parent's patch is already applied, and git then refuses the pick as
    /// empty ("The previous cherry-pick is now empty", measured) before the other `-m` can
    /// be compared against it. The merge-base of the two parents is the nearest commit
    /// that contains neither side, so both options have real work to do.
    #[test]
    fn merge_cherry_pick_mainline_selects_the_matching_parent() {
        for (mainline, touched, content) in [(1, "b.txt", "side"), (2, "c.txt", "main")] {
            let fixture = Fixture::new();
            let merge = merge_fixture(&fixture);
            let base = fixture.git(&["merge-base", "HEAD^1", "HEAD^2"]);
            fixture.git(&["checkout", "-q", "-b", "target", base.as_str()]);
            fixture.write("d.txt", "target\n");
            fixture.commit_all("target");

            let mut repo = fixture.repo();
            repo.cherry_pick(oid(&merge), false, Some(mainline))
                .unwrap_or_else(|error| panic!("pick with -m {mainline}: {error:?}"));
            let picked = fixture.git(&["show", "--name-only", "--format=", "HEAD"]);
            // A single name here is a two-part claim: the chosen parent's half arrived and
            // the other half did not.
            assert_eq!(
                picked.trim(),
                touched,
                "-m {mainline} must apply exactly the diff against parent {mainline}"
            );
            assert_eq!(
                fixture.git(&["show", &format!("HEAD:{touched}")]).trim(),
                content,
                "-m {mainline} must keep parent {mainline}'s side of the merge"
            );
        }
    }

    #[test]
    fn merge_revert_mainline_selects_the_matching_parent() {
        for mainline in [1, 2] {
            let fixture = Fixture::new();
            let merge = merge_fixture(&fixture);
            fixture.write("d.txt", "target\n");
            fixture.commit_all("target");

            let mut repo = fixture.repo();
            repo.revert_commit(oid(&merge), false, Some(mainline))
                .unwrap_or_else(|error| panic!("revert with -m {mainline}: {error:?}"));
            let reverted = fixture.git(&["show", "--name-only", "--format=", "HEAD"]);
            assert_eq!(
                reverted.trim(),
                if mainline == 1 { "b.txt" } else { "c.txt" },
                "revert -m {mainline} must undo the diff against parent {mainline}"
            );
        }
    }

    /// A mainline the commit does not have is the stale-dialog case: the branch was
    /// merged into while the dialog was open. Refused with the request-defect code, not
    /// the recoverable one, because re-asking the same question cannot help.
    #[test]
    fn mainline_outside_the_parent_list_is_refused() {
        let fixture = Fixture::new();
        let merge = merge_fixture(&fixture);

        let mut repo = fixture.repo();
        let error = repo
            .cherry_pick(oid(&merge), false, Some(3))
            .expect_err("two parents, no third");
        assert_eq!(error.code, crate::ports::E_MERGE_PICK_REFUSED);
        assert_eq!(error.message_key, "merge_pick.mainline_out_of_range");
        assert_eq!(error.context.as_deref(), Some("3/2"));

        // git accepts `-m` on a non-merge and ignores it (probe6), so the engine — which
        // does have the parent count — has to be the one that says so.
        fixture.write("e.txt", "plain\n");
        fixture.commit_all("plain change");
        let plain = fixture.git(&["rev-parse", "HEAD"]);
        let error = repo
            .cherry_pick(oid(&plain), false, Some(1))
            .expect_err("a non-merge has no mainline");
        assert_eq!(error.code, crate::ports::E_MERGE_PICK_REFUSED);
        assert_eq!(error.message_key, "merge_pick.not_a_merge");
        assert_eq!(error.context.as_deref(), Some("1"));
    }

    #[test]
    fn merge_reports_fast_forward_and_merged_outcomes() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let base = fixture.commit_all("base");
        fixture.git(&["checkout", "-q", "-b", "feature"]);
        fixture.write("b.txt", "feature\n");
        let feature = fixture.commit_all("feature");
        fixture.git(&["checkout", "-q", "main"]);

        let mut repo = fixture.repo();
        let fast_forward = repo
            .merge(oid(&feature), false, None)
            .expect("fast forward");
        assert_eq!(
            fast_forward,
            MergeOutcome::FastForward {
                head: oid(&feature)
            }
        );

        let up_to_date = repo.merge(oid(&feature), false, None).expect("up to date");
        assert_eq!(
            up_to_date,
            MergeOutcome::FastForward {
                head: oid(&feature)
            }
        );

        // Diverged branch with --no-ff always yields a merge commit.
        fixture.git(&["checkout", "-q", "-b", "topic", &base]);
        fixture.write("c.txt", "topic\n");
        let topic = fixture.commit_all("topic");
        fixture.git(&["checkout", "-q", "main"]);
        let merged = repo
            .merge(oid(&topic), true, Some("merge topic"))
            .expect("merge");
        let head = fixture.git(&["rev-parse", "HEAD"]);
        match merged {
            MergeOutcome::Merged { commit } => assert_eq!(commit.to_hex(), head),
            other => panic!("unexpected outcome {other:?}"),
        }
        assert_eq!(fixture.git(&["log", "-1", "--format=%s"]), "merge topic");
        assert_eq!(fixture.git(&["rev-parse", "HEAD^2"]), topic);

        // Merging an ancestor is "Already up to date": nothing moves, so the
        // current head is what a fast-forward would point at.
        let merged_head = fixture.git(&["rev-parse", "HEAD"]);
        let ancestor = repo.merge(oid(&base), false, None).expect("ancestor merge");
        assert_eq!(
            ancestor,
            MergeOutcome::FastForward {
                head: oid(&merged_head)
            }
        );
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), merged_head);
    }

    #[test]
    fn merge_conflicts_count_unmerged_paths() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        fixture.commit_all("base");
        fixture.git(&["checkout", "-q", "-b", "side"]);
        fixture.write("a.txt", "side\n");
        let side = fixture.commit_all("side");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("a.txt", "main\n");
        fixture.commit_all("main");

        let mut repo = fixture.repo();
        let outcome = repo
            .merge(oid(&side), false, None)
            .expect("conflict outcome");
        assert_eq!(outcome, MergeOutcome::Conflicts { count: 1 });
        assert!(!fixture.git(&["ls-files", "-u"]).is_empty());
        fixture.git(&["merge", "--abort"]);
    }

    #[test]
    fn interactive_rebase_applies_custom_todo() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        let first = fixture.commit_all("A");
        fixture.write("b.txt", "b\n");
        let second = fixture.commit_all("B");
        fixture.write("c.txt", "c\n");
        let third = fixture.commit_all("C");

        // The generated todo would list B and C; ours drops C.
        let todo = format!("pick {second} B\ndrop {third} C\n");
        let mut repo = fixture.repo();
        repo.rebase_onto(oid(&first), None, Some(&todo))
            .expect("interactive rebase");
        assert_eq!(fixture.git(&["log", "--format=%s"]), "B\nA");
        assert_eq!(fixture.git(&["rev-list", "--count", "HEAD"]), "2");
        assert!(fixture.path().join("b.txt").exists());
        assert!(!fixture.path().join("c.txt").exists());
        assert_eq!(fixture.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    }

    #[test]
    fn rebase_onto_replays_branch_and_supports_abort_continue() {
        let fixture = Fixture::new();
        fixture.write("shared.txt", "base\n");
        let base = fixture.commit_all("base");
        fixture.git(&["checkout", "-q", "-b", "side"]);
        fixture.write("side.txt", "side\n");
        fixture.commit_all("side work");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("main.txt", "main\n");
        let main_head = fixture.commit_all("main work");
        fixture.git(&["checkout", "-q", "side"]);

        let mut repo = fixture.repo();
        repo.rebase_onto(oid(&base), Some(oid(&main_head)), None)
            .expect("non-interactive rebase onto");
        assert_eq!(
            fixture.git(&["log", "--format=%s"]),
            "side work\nmain work\nbase"
        );
        assert!(fixture.path().join("main.txt").exists());
        assert!(fixture.path().join("side.txt").exists());

        // Both sides rewrite the same line: stop in the conflict state.
        fixture.write("shared.txt", "side change\n");
        let side_tip = fixture.commit_all("side change");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("shared.txt", "main change\n");
        let main_tip = fixture.commit_all("main change");
        fixture.git(&["checkout", "-q", "side"]);

        repo.rebase_onto(oid(&main_head), Some(oid(&main_tip)), None)
            .expect("a conflicting rebase is a state");
        assert!(!fixture.git(&["ls-files", "-u"]).is_empty());
        repo.rebase_abort().expect("abort");
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), side_tip);
        assert_eq!(
            fs::read_to_string(fixture.path().join("shared.txt")).expect("read"),
            "side change\n"
        );

        repo.rebase_onto(oid(&main_head), Some(oid(&main_tip)), None)
            .expect("conflict again");
        fixture.write("shared.txt", "resolved\n");
        repo.mark_resolved(&[RepoPath::new("shared.txt").expect("path")])
            .expect("mark resolved");
        assert_eq!(fixture.git(&["ls-files", "-u"]), "");
        repo.rebase_continue().expect("continue");
        assert_eq!(fixture.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "side");
        assert_eq!(
            fs::read_to_string(fixture.path().join("shared.txt")).expect("read"),
            "resolved\n"
        );
        assert_eq!(fixture.git(&["log", "-1", "--format=%s"]), "side change");

        let skip = repo.rebase_skip().expect_err("no rebase to skip");
        assert_eq!(skip.code, "E_REBASE_FAILED");
        assert_eq!(skip.message_key, "rebase.failed");
    }

    #[test]
    fn apply_patch_updates_index_or_worktree_and_reports_failure() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit_all("base");
        let patch =
            "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-one\n+patched\n";

        let mut repo = fixture.repo();
        repo.apply_patch(patch, true, false).expect("cached apply");
        assert_eq!(fixture.git(&["diff", "--cached", "--name-only"]), "a.txt");
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "one\n"
        );

        fixture.git(&["reset", "-q"]);
        repo.apply_patch(patch, false, false)
            .expect("worktree apply");
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "patched\n"
        );
        assert_eq!(fixture.git(&["diff", "--cached", "--name-only"]), "");

        let failure = repo
            .apply_patch(patch, false, true)
            .expect_err("already applied");
        assert_eq!(failure.code, "E_PATCH_FAILED");
        assert_eq!(failure.message_key, "patch.failed");
        assert!(failure.context.is_some());
    }

    /// Everything a preview must not change: `git status --porcelain` plus the
    /// raw bytes of every non-`.git` file, captured before and asserted equal
    /// after each `preview_patch` call (the hard read-only guarantee).
    fn fingerprint(dir: &Path) -> (String, std::collections::BTreeMap<String, Vec<u8>>) {
        let status = run_git(dir, &["status", "--porcelain", "--untracked-files=all"]);
        fn walk(dir: &Path, root: &Path, out: &mut std::collections::BTreeMap<String, Vec<u8>>) {
            for entry in fs::read_dir(dir).expect("read dir") {
                let path = entry.expect("dir entry").path();
                if path.file_name().map(|name| name == ".git").unwrap_or(false) {
                    continue;
                }
                if path.is_dir() {
                    walk(&path, root, out);
                } else {
                    let rel = path
                        .strip_prefix(root)
                        .expect("relative")
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.insert(rel, fs::read(&path).expect("read bytes"));
                }
            }
        }
        let mut files = std::collections::BTreeMap::new();
        walk(dir, dir, &mut files);
        (status, files)
    }

    fn replace_line(fixture: &Fixture, rel: &str, line: usize, content: &str) {
        let mut lines: Vec<String> = fs::read_to_string(fixture.path().join(rel))
            .expect("read")
            .lines()
            .map(str::to_string)
            .collect();
        lines[line - 1] = content.to_string();
        let mut text = lines.join("\n");
        text.push('\n');
        fixture.write(rel, &text);
    }

    /// Untrimmed `git diff` output. `run_git` trims, and a diff missing its
    /// final newline is a *corrupt patch* for `git apply` (exit 128, verified
    /// on 2.56), so patches must keep their trailing newline.
    fn diff_text(fixture: &Fixture, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(fixture.path())
            .args(args)
            .output()
            .expect("spawn git diff");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("utf-8 diff")
    }

    #[test]
    fn preview_patch_clean_reports_counts_and_touches_nothing() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\ntwo\nthree\n");
        fixture.write("b.txt", "x\n");
        fixture.commit_all("base");
        let patch = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+two plus\n three\ndiff --git a/b.txt b/b.txt\n--- a/b.txt\n+++ b/b.txt\n@@ -1 +1,2 @@\n x\n+y\n";
        let before = fingerprint(fixture.path());
        let preview = fixture
            .repo()
            .preview_patch(patch, false, false)
            .expect("preview");
        assert_eq!(before, fingerprint(fixture.path()), "preview mutated repo");
        assert_eq!(preview.verdict, PatchVerdict::Clean);
        assert!(!preview.cached);
        assert_eq!(preview.files.len(), 2);
        assert_eq!(
            (
                preview.files[0].path.as_str(),
                preview.files[0].status,
                preview.files[0].additions,
                preview.files[0].deletions
            ),
            ("a.txt", PatchFileStatus::Applies, Some(1), Some(1))
        );
        assert_eq!(
            (
                preview.files[1].path.as_str(),
                preview.files[1].status,
                preview.files[1].additions,
                preview.files[1].deletions
            ),
            ("b.txt", PatchFileStatus::Applies, Some(1), Some(0))
        );
        assert_eq!(preview.files[0].kind, patch::PatchChangeKind::Modified);
        assert_eq!(preview.files[0].old_path, None);
    }

    #[test]
    fn preview_patch_stale_context_is_conflict_on_that_path_never_clean() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\nTWO\nthree\n");
        fixture.write("b.txt", "x\n");
        fixture.commit_all("base");
        // a.txt's context lies (two/TWO); b.txt's hunk is genuinely applicable.
        let patch = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+NEW\n three\ndiff --git a/b.txt b/b.txt\n--- a/b.txt\n+++ b/b.txt\n@@ -1 +1,2 @@\n x\n+y\n";
        let before = fingerprint(fixture.path());
        let preview = fixture
            .repo()
            .preview_patch(patch, false, false)
            .expect("preview");
        assert_eq!(before, fingerprint(fixture.path()), "preview mutated repo");
        assert_eq!(preview.verdict, PatchVerdict::Conflict);
        // The refusing file is named; the untouched file stays Unknown, and no
        // file may claim Applies/Clean on a refused patch.
        let a = preview
            .files
            .iter()
            .find(|file| file.path == "a.txt")
            .expect("a.txt row");
        assert_eq!(a.status, PatchFileStatus::Conflict);
        let b = preview
            .files
            .iter()
            .find(|file| file.path == "b.txt")
            .expect("b.txt row");
        assert_eq!(b.status, PatchFileStatus::Unknown);
        assert!(preview
            .files
            .iter()
            .all(|file| file.status != PatchFileStatus::Applies));
    }

    #[test]
    fn preview_patch_already_applied_is_reported_as_such() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\ntwo\nthree\n");
        fixture.commit_all("base");
        fixture.write("a.txt", "one\nNEW\nthree\n");
        fixture.commit_all("patched");
        let patch = diff_text(&fixture, &["diff", "HEAD^", "HEAD"]);
        let before = fingerprint(fixture.path());
        let preview = fixture
            .repo()
            .preview_patch(&patch, false, false)
            .expect("preview");
        assert_eq!(before, fingerprint(fixture.path()), "preview mutated repo");
        // Forward check fails (exit 1) and `--reverse --check` passes: the
        // change is already in the worktree.
        assert_eq!(preview.verdict, PatchVerdict::Conflict);
        assert_eq!(preview.files.len(), 1);
        assert_eq!(preview.files[0].status, PatchFileStatus::AlreadyApplied);
        assert_eq!(preview.files[0].path, "a.txt");
    }

    #[test]
    fn preview_patch_corrupt_hunk_is_rejected_not_conflict() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\ntwo\nthree\n");
        fixture.commit_all("base");
        // Hunk header loses its closing marker; git calls this fatal (exit
        // 128, `corrupt patch at <stdin>:N`), not a refusal (exit 1).
        let patch = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3\n one\n-two\n+NEW\n three\n";
        let before = fingerprint(fixture.path());
        let preview = fixture
            .repo()
            .preview_patch(patch, false, false)
            .expect("preview");
        assert_eq!(before, fingerprint(fixture.path()), "preview mutated repo");
        assert_eq!(preview.verdict, PatchVerdict::Rejected);
    }

    /// The step-0 containment refusal (see [`patch::path_outside_repository`]).
    /// Both the absent-target and present-target variants must land on
    /// `Rejected`: git's own exit code for an escaping path flips between 1 and
    /// 128 depending on whether the external file exists, so without the text
    /// scan the verdict — and whether the UI names a file at all — would depend
    /// on the user's filesystem.
    #[test]
    fn preview_patch_paths_outside_the_repository_are_refused_with_a_row_each() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\ntwo\nthree\n");
        fixture.commit_all("base");
        let hunk = "@@ -1,3 +1,3 @@\n one\n-two\n+NEW\n three\n";
        for target in [
            "../outside.txt",
            "src/../../elsewhere.txt",
            ".git/hooks/pre-commit",
            "/etc/hosts",
            "C:/Users/victim/x.txt",
        ] {
            for materialize_target in [false, true] {
                // Only shapes whose target lives inside the fixtures tree are
                // real files; `/etc/hosts` and a drive-absolute path are left
                // alone because creating them is neither possible nor the point.
                let victim = fixture.path().join(target);
                if materialize_target && target.starts_with("../") {
                    fs::write(&victim, "victim\n").expect("write victim");
                }
                let patch = format!(
                    "diff --git a/{target} b/{target}\n--- a/{target}\n+++ b/{target}\n{hunk}"
                );
                let before = fingerprint(fixture.path());
                let preview = fixture
                    .repo()
                    .preview_patch(&patch, false, false)
                    .expect("preview");
                assert_eq!(
                    before,
                    fingerprint(fixture.path()),
                    "preview mutated repo for {target:?}"
                );
                assert_eq!(
                    preview.verdict,
                    PatchVerdict::Rejected,
                    "target {target:?} present={materialize_target}"
                );
                assert_eq!(
                    preview
                        .files
                        .iter()
                        .map(|file| (file.path.as_str(), file.status, file.additions))
                        .collect::<Vec<_>>(),
                    vec![(target, PatchFileStatus::Rejected, None)],
                    "target {target:?} must name the offending path"
                );
                assert!(preview.summary.is_empty());
                if materialize_target && target.starts_with("../") {
                    fs::remove_file(&victim).expect("remove victim");
                }
            }
        }
        assert!(
            !fixture.path().join("../outside.txt").exists(),
            "the refusal must not have written the escaping target"
        );
    }

    /// A rejection is per patch, not per file: one escaping section refuses the
    /// whole input, so a clean sibling section must not claim it will apply.
    #[test]
    fn preview_patch_one_escaping_path_refuses_the_whole_patch() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\ntwo\nthree\n");
        fixture.commit_all("base");
        let patch = "diff --git a/../escape.txt b/../escape.txt\n--- a/../escape.txt\n+++ b/../escape.txt\n@@ -0,0 +1 @@\n+pwned\n\ndiff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+NEW\n three\n";
        let before = fingerprint(fixture.path());
        let preview = fixture
            .repo()
            .preview_patch(patch, false, false)
            .expect("preview");
        assert_eq!(before, fingerprint(fixture.path()), "preview mutated repo");
        assert_eq!(preview.verdict, PatchVerdict::Rejected);
        assert_eq!(
            preview
                .files
                .iter()
                .map(|file| file.status)
                .collect::<Vec<_>>(),
            vec![PatchFileStatus::Rejected],
            "only the escaping path is listed, and never as Applying"
        );
    }

    #[test]
    fn preview_patch_empty_and_garbage_input_are_empty() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit_all("base");
        let before = fingerprint(fixture.path());
        for input in ["", "   \n\tnot a patch at all\n"] {
            let preview = fixture
                .repo()
                .preview_patch(input, false, false)
                .expect("preview");
            assert_eq!(preview.verdict, PatchVerdict::Empty, "input {input:?}");
            assert!(preview.files.is_empty());
        }
        assert_eq!(before, fingerprint(fixture.path()), "preview mutated repo");
    }

    #[test]
    fn preview_patch_cached_previews_the_index_not_the_worktree() {
        let fixture = Fixture::new();
        fixture.write("idx.txt", "a\nb\nc\n");
        fixture.commit_all("base");
        // Index diverges from the worktree: staged b -> B_STAGE while the
        // worktree keeps HEAD's content.
        fixture.write("idx.txt", "a\nB_STAGE\nc\n");
        fixture.git(&["add", "idx.txt"]);
        fixture.write("idx.txt", "a\nb\nc\n");
        let patch = "diff --git a/idx.txt b/idx.txt\n--- a/idx.txt\n+++ b/idx.txt\n@@ -1,3 +1,3 @@\n a\n-b\n+B2\n c\n";
        let before = fingerprint(fixture.path());
        let mut repo = fixture.repo();
        let worktree = repo.preview_patch(patch, false, false).expect("worktree");
        assert_eq!(worktree.verdict, PatchVerdict::Clean);
        let index = repo.preview_patch(patch, true, false).expect("cached");
        assert_eq!(before, fingerprint(fixture.path()), "preview mutated repo");
        // Against the index the same patch conflicts (b is B_STAGE there) and
        // neither 3-way nor reverse rescues it (the staged blob is a plain
        // rewrite), so the honest verdict is Conflict with `cached` echoed.
        assert_eq!(index.verdict, PatchVerdict::Conflict);
        assert!(index.cached);
        assert!(index
            .files
            .iter()
            .any(|file| file.path == "idx.txt" && file.status == PatchFileStatus::Conflict));
    }

    /// Side branch stages an edit of line 12 (context lines 9..15) and its
    /// staged diff becomes the patch; main then commits an edit to line
    /// `main_line` inside that window. Verified separation on 2.56: main at
    /// line 10 makes plain `--check` fail while `--check --3way` exits 0 and
    /// prints "Applied patch to 'm.txt' cleanly."; main at line 11 makes the
    /// same probe exit 0 but print "...with conflicts." instead.
    fn three_way_fixture(main_line: usize) -> (Fixture, String) {
        let fixture = Fixture::new();
        let mut base = String::new();
        for index in 1..=16 {
            base.push_str(&format!("L{index:02}\n"));
        }
        fixture.write("m.txt", &base);
        fixture.commit_all("base");
        fixture.git(&["checkout", "-q", "-b", "side"]);
        replace_line(&fixture, "m.txt", 12, "SIDE12");
        fixture.git(&["add", "m.txt"]);
        let patch = diff_text(&fixture, &["diff", "--cached", "--", "m.txt"]);
        fixture.git(&["checkout", "-q", "--", "."]);
        fixture.git(&["checkout", "-q", "main"]);
        replace_line(&fixture, "m.txt", main_line, &format!("MAIN{main_line:02}"));
        fixture.commit_all("ctx");
        (fixture, patch)
    }

    #[test]
    fn preview_patch_needs_three_way_only_when_the_probe_actually_resolves_it() {
        let (fixture, patch) = three_way_fixture(10);
        let before = fingerprint(fixture.path());
        let mut repo = fixture.repo();
        let unticked = repo.preview_patch(&patch, false, false).expect("unticked");
        assert_eq!(before, fingerprint(fixture.path()), "preview mutated repo");
        assert_eq!(unticked.verdict, PatchVerdict::NeedsThreeWay);
        assert!(unticked
            .files
            .iter()
            .any(|file| file.path == "m.txt" && file.status == PatchFileStatus::Conflict));
        // With 3-way ticked the same content is Clean (the combined run takes
        // the 3-way path itself).
        let ticked = repo.preview_patch(&patch, false, true).expect("ticked");
        assert_eq!(ticked.verdict, PatchVerdict::Clean);
        assert_eq!(before, fingerprint(fixture.path()), "preview mutated repo");
    }

    #[test]
    fn preview_patch_three_way_marker_merge_is_conflict_despite_exit_zero() {
        // Main edits line 11: `--check --3way` exits 0 but prints "Applied
        // patch to 'm.txt' with conflicts." — exit status alone would call
        // this Clean, so the stderr marker line decides.
        let (fixture, patch) = three_way_fixture(11);
        let before = fingerprint(fixture.path());
        let preview = fixture
            .repo()
            .preview_patch(&patch, false, true)
            .expect("preview");
        assert_eq!(before, fingerprint(fixture.path()), "preview mutated repo");
        assert_eq!(preview.verdict, PatchVerdict::Conflict);
        assert_eq!(preview.files.len(), 1);
        assert_eq!(preview.files[0].status, PatchFileStatus::Conflict);
    }

    #[test]
    fn preview_patch_rename_row_keeps_old_path_and_summary_line() {
        let fixture = Fixture::new();
        fixture.write("dir/b.txt", "content\n");
        fixture.write("a.txt", "keep\n");
        fixture.commit_all("base");
        fixture.git(&["mv", "dir/b.txt", "dir/renamed.txt"]);
        // The patch is the staged rename; the repo then rewinds to before it,
        // so previewing the patch is a forward change. No pathspec:
        // `git diff --cached -- dir/b.txt` emits a *deletion* patch for a
        // rename (verified), not the rename section.
        let patch = diff_text(&fixture, &["diff", "--cached"]);
        fixture.git(&["reset", "--hard", "-q", "HEAD"]);
        let before = fingerprint(fixture.path());
        let preview = fixture
            .repo()
            .preview_patch(&patch, false, false)
            .expect("preview");
        assert_eq!(before, fingerprint(fixture.path()), "preview mutated repo");
        assert_eq!(preview.verdict, PatchVerdict::Clean);
        assert_eq!(preview.files.len(), 1);
        // The `-z` numstat row carries only the NEW path; old path comes from
        // the header's `rename from` line.
        assert_eq!(preview.files[0].path, "dir/renamed.txt");
        assert_eq!(preview.files[0].old_path.as_deref(), Some("dir/b.txt"));
        assert_eq!(preview.files[0].kind, patch::PatchChangeKind::Renamed);
        assert!(
            // Brace-expanded summary line (verified): ` rename dir/{b.txt =>
            // renamed.txt} (100%)` — the two names share the directory prefix.
            preview
                .summary
                .iter()
                .any(|line| line.contains("b.txt => renamed.txt")),
            "summary {preview:?} should mention the rename"
        );
    }

    #[test]
    fn preview_patch_binary_file_reports_dash_counts_not_zero() {
        let fixture = Fixture::new();
        fixture.write("c.bin", "old\0bin\n");
        fixture.commit_all("base");
        fixture.write("c.bin", "new\0bin\0more\n");
        fixture.git(&["add", "c.bin"]);
        // `--binary` diffs are the only binary patches git can apply (a plain
        // binary diff has no literal bytes and `--check` refuses it, verified).
        let patch = diff_text(&fixture, &["diff", "--cached", "--binary", "--", "c.bin"]);
        fixture.git(&["reset", "-q", "--", "c.bin"]);
        fixture.git(&["checkout", "-q", "--", "c.bin"]);
        let before = fingerprint(fixture.path());
        let preview = fixture
            .repo()
            .preview_patch(&patch, false, false)
            .expect("preview");
        assert_eq!(before, fingerprint(fixture.path()), "preview mutated repo");
        assert_eq!(preview.verdict, PatchVerdict::Clean);
        assert_eq!(preview.files.len(), 1);
        // git's `-` counts arrive as `None` — the UI must render "binary",
        // never "0/0".
        assert_eq!(preview.files[0].path, "c.bin");
        assert_eq!(preview.files[0].additions, None);
        assert_eq!(preview.files[0].deletions, None);
    }

    #[test]
    fn reword_rewrites_head_and_non_head_commits() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.commit_all("base");
        fixture.write("a.txt", "b\n");
        let second = fixture.commit_all("second");
        fixture.write("a.txt", "c\n");
        let third = fixture.commit_all("third");

        let mut repo = fixture.repo();
        repo.reword(oid(&third), "third reworded")
            .expect("reword head");
        assert_eq!(fixture.git(&["log", "-1", "--format=%s"]), "third reworded");
        assert_eq!(fixture.git(&["show", "HEAD:a.txt"]), "c");
        assert_eq!(fixture.git(&["rev-parse", "HEAD^"]), second);
        assert_eq!(fixture.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "main");
        assert_eq!(fixture.git(&["log", "-1", "--format=%an"]), "Ada Lovelace");

        repo.reword(oid(&second), "second reworded")
            .expect("reword middle");
        assert_eq!(
            fixture.git(&["log", "--format=%s"]),
            "third reworded\nsecond reworded\nbase"
        );
        assert_eq!(fixture.git(&["show", "HEAD:a.txt"]), "c");
        assert_eq!(fixture.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    }

    #[test]
    fn drop_head_and_middle_commits() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.commit_all("base");
        fixture.write("b.txt", "b2\n");
        let second = fixture.commit_all("second");
        fixture.write("a.txt", "c\n");
        fixture.commit_all("third");
        fixture.write("c.txt", "fourth\n");
        let fourth = fixture.commit_all("fourth");

        let mut repo = fixture.repo();
        repo.drop_commit(oid(&fourth)).expect("drop head");
        assert_eq!(fixture.git(&["log", "-1", "--format=%s"]), "third");
        assert!(!fixture.path().join("c.txt").exists());

        // Dropping a middle commit replays its descendants on the parent.
        repo.drop_commit(oid(&second)).expect("drop middle");
        assert_eq!(fixture.git(&["log", "--format=%s"]), "third\nbase");
        assert_eq!(fixture.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "main");
        assert!(!fixture.path().join("b.txt").exists());
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "c\n"
        );
    }

    /// The pre-flight answers dirty states before any spawn (probe92 CASE 2/3: git
    /// itself refuses a `rebase -i` here, but only *after* the dialog promised the
    /// operation, and the `reset --hard` HEAD lane would have silently eaten the
    /// edits). One repository per half: the pair is two separate facts on the index.
    #[test]
    fn drop_lanes_refuse_uncommitted_changes() {
        // Unstaged work-tree edit → whole-commit drop refuses on the work tree.
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.commit_all("base");
        fixture.write("b.txt", "b\n");
        let tip = fixture.commit_all("tip");
        // Make `tip` HEAD-dirty without touching the index.
        fixture.write("b.txt", "uncommitted\n");
        let error = fixture
            .repo()
            .drop_commit(oid(&tip))
            .expect_err("dirty work tree");
        assert_eq!(error.code, crate::ports::E_CHECKOUT_BLOCKED);
        assert_eq!(error.message_key, "drop.worktree_dirty");
        assert_eq!(fixture.git(&["log", "--format=%s"]), "tip\nbase");
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), tip);

        // Staged index edit → Drop Selected Changes refuses on the index
        // (`StagedChanges` is decided before `UnstagedChanges`).
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.commit_all("base");
        fixture.write("a.txt", "mid\n");
        fixture.write("b.txt", "b\n");
        let middle = fixture.commit_all("middle");
        fixture.write("c.txt", "tip\n");
        fixture.commit_all("tip");
        fixture.write("b.txt", "staged\n");
        fixture.git(&["add", "b.txt"]);
        let error = fixture
            .repo()
            .drop_commit_paths(oid(&middle), &[RepoPath::new("a.txt").expect("path")])
            .expect_err("dirty index");
        assert_eq!(error.code, crate::ports::E_CHECKOUT_BLOCKED);
        assert_eq!(error.message_key, "drop.index_dirty");
        // Nothing spawned: the staged edit is still staged.
        assert_eq!(fixture.git(&["diff", "--cached", "--name-only"]), "b.txt");
    }

    /// A merge anywhere at-or-above the target refuses the rewrite (probe94 CASE
    /// H/I: the flat todo would flatten it away; a merge *tip* additionally meets
    /// `reset --hard` onto its first parent, which silently deletes the merged
    /// branch). Both positions, one repository.
    #[test]
    fn drop_refuses_merge_in_chain_and_merge_tip() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        let first = fixture.commit_all("first");
        fixture.write("b.txt", "b\n");
        fixture.commit_all("second");
        fixture.git(&["checkout", "-q", "-b", "side", &first]);
        fixture.write("s.txt", "s\n");
        fixture.commit_all("side");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.git(&["merge", "-q", "--no-ff", "-m", "merge", "side"]);
        let merge = fixture.git(&["rev-parse", "HEAD"]);

        // Merge in the replay chain: dropping `first` replays the merge tip.
        let error = fixture
            .repo()
            .drop_commit(oid(&first))
            .expect_err("merge in replay range");
        assert_eq!(error.code, crate::ports::E_DROP_FAILED);
        assert_eq!(error.message_key, "drop.merge_in_history");

        // The merge commit itself as HEAD: the old `reset --hard HEAD^` lane would
        // have reset onto the first parent and destroyed `side`'s content.
        let error = fixture
            .repo()
            .drop_commit(oid(&merge))
            .expect_err("merge tip");
        assert_eq!(error.code, crate::ports::E_DROP_FAILED);
        assert_eq!(error.message_key, "drop.merge_in_history");
        assert_eq!(fixture.git(&["log", "-1", "--format=%s"]), "merge");
        assert!(fixture.path().join("s.txt").exists());
    }

    /// A live sequencer refuses every rewrite lane (probe102 CASE B: a clean-index
    /// `edit` stop lets `commit --amend` exit 0 and rewrite *the other operation's*
    /// commit, so even the HEAD-reword exemption keeps reading this flag). The flag
    /// is marker existence (probe102), not sequencer internals, so planting the
    /// directory exercises exactly what the decision reads.
    #[test]
    fn rewrite_lanes_refuse_live_sequencer() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.commit_all("base");
        fixture.write("a.txt", "b\n");
        let tip = fixture.commit_all("tip");
        fs::create_dir(fixture.path().join(".git").join("rebase-merge")).expect("marker");

        for error in [
            fixture
                .repo()
                .drop_commit(oid(&tip))
                .expect_err("drop with live sequencer"),
            fixture
                .repo()
                .drop_commit_paths(oid(&tip), &[RepoPath::new("a.txt").expect("path")])
                .expect_err("drop paths with live sequencer"),
            fixture
                .repo()
                .reword(oid(&tip), "nope")
                .expect_err("reword with live sequencer"),
        ] {
            assert_eq!(error.code, crate::ports::E_OPERATION_IN_PROGRESS);
            assert_eq!(error.message_key, "error.operation_in_progress");
            // Same recovery the classifier's own diagnosis offers (继续/中止 row).
            assert_eq!(
                error.recovery,
                Some(errorscan::Recovery::OpenOperationStatus)
            );
        }
        assert_eq!(fixture.git(&["log", "--format=%s"]), "tip\nbase");
    }

    /// The HEAD-reword exemption chosen in the pre-flight: libgit2 rebuilds the
    /// commit from its tree and touches neither index nor work tree, so a dirty
    /// work tree must *not* refuse an amend of the message alone — and the dirty
    /// bytes must survive untouched (this is what `RewriteState::head_reword`
    /// encodes; a replay state here would regress the existing user flow).
    #[test]
    fn reword_head_keeps_dirty_work_tree() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.commit_all("base");
        fixture.write("a.txt", "b\n");
        let tip = fixture.commit_all("tip");
        fixture.write("a.txt", "uncommitted\n");

        fixture
            .repo()
            .reword(oid(&tip), "tip reworded")
            .expect("dirty work tree does not block a HEAD reword");
        assert_eq!(fixture.git(&["log", "-1", "--format=%s"]), "tip reworded");
        assert_eq!(fixture.git(&["log", "-1", "--format=%s", "HEAD^"]), "base");
        assert_eq!(
            fs::read_to_string(fixture.path().join("a.txt")).expect("read"),
            "uncommitted\n"
        );
    }

    /// The other half of the HEAD-reword exemption: a **merge** tip must be
    /// rewordable too, because this lane rebuilds one commit through libgit2 from
    /// `commit.parents()` — measured on git 2.56.0.windows.2 (`.tmp/probe110/probe110b.log`
    /// U3) that `--amend` at a merge tip keeps both parents and leaves the merged
    /// branch reachable, which is what `RewriteState::replays_history = false` encodes.
    /// Refusing it would deny the single history rewrite git itself performs without
    /// complaint: fixing the message of a merge. The boundary is asserted in the same
    /// repository, so the exemption cannot widen into the replay lane, where the flat
    /// todo really does flatten the merge away (probe94 CASE H/I).
    #[test]
    fn reword_merge_tip_keeps_both_parents_and_refuses_below_head() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        let first = fixture.commit_all("first");
        fixture.write("b.txt", "b\n");
        fixture.commit_all("second");
        fixture.git(&["checkout", "-q", "-b", "side", &first]);
        fixture.write("s.txt", "s\n");
        fixture.commit_all("side");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.git(&["merge", "-q", "--no-ff", "-m", "merge", "side"]);
        let merge = fixture.git(&["rev-parse", "HEAD"]);
        let merge_tree = fixture.git(&["log", "-1", "--format=%T"]);
        let merge_parents = fixture.git(&["log", "-1", "--format=%P"]);
        assert_eq!(
            merge_parents.split_whitespace().count(),
            2,
            "fixture must be a merge commit"
        );

        fixture
            .repo()
            .reword(oid(&merge), "merge: integrate side")
            .expect("a merge tip's message is amendable");
        assert_eq!(
            fixture.git(&["log", "-1", "--format=%s"]),
            "merge: integrate side"
        );
        // Only the message moved: identical tree, identical parents in order, the
        // branch still points at the rewritten merge, `side` still inside it.
        assert_eq!(fixture.git(&["log", "-1", "--format=%T"]), merge_tree);
        assert_eq!(fixture.git(&["log", "-1", "--format=%P"]), merge_parents);
        assert_eq!(fixture.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "main");
        assert!(fixture
            .git(&["branch", "--contains", "side"])
            .contains("main"));
        assert!(fixture.path().join("s.txt").exists());

        // Now the merge is inside a replay range, and the same call must refuse.
        let rewritten = fixture.git(&["rev-parse", "HEAD"]);
        fixture.write("c.txt", "c\n");
        fixture.commit_all("after");
        let error = fixture
            .repo()
            .reword(oid(&rewritten), "must not replay over a merge")
            .expect_err("merge inside the replay range");
        assert_eq!(error.code, crate::ports::E_DROP_FAILED);
        assert_eq!(error.message_key, "drop.merge_in_history");
        // First-parent order, because that is the lane a flattening todo would
        // rewrite: the merge is still a commit on main, neither removed nor
        // collapsed into its first parent.
        assert_eq!(
            fixture.git(&["log", "--first-parent", "--format=%s"]),
            "after\nmerge: integrate side\nsecond\nfirst"
        );
    }

    /// A selection covering every path the commit touched *is* Drop Commit
    /// (`SubsetScope::Complete` routes to `WholeCommit` even mid-history, because
    /// an emptying amend at the stop exits 1 — probe97 CASE A) and must behave
    /// exactly like it: the commit disappears, descendants replay.
    #[test]
    fn drop_selected_complete_selection_drops_whole_commit() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        fixture.write("b.txt", "base\n");
        let base = fixture.commit_all("base");
        fixture.write("a.txt", "mid\n");
        fixture.write("b.txt", "mid\n");
        let middle = fixture.commit_all("middle");
        // `tip` edits a file the target never touched so its replay onto the
        // target's parent is clean by construction (a conflicting replay is the
        // parked-Ok path, a different contract).
        fixture.write("c.txt", "tip\n");
        fixture.commit_all("tip");

        let changes = fixture
            .repo()
            .drop_commit_paths(
                oid(&middle),
                &[
                    RepoPath::new("a.txt").expect("path"),
                    RepoPath::new("b.txt").expect("path"),
                ],
            )
            .expect("complete selection drops");
        assert_eq!(changes.route, DropRoute::WholeCommit);
        assert_eq!(
            changes.paths,
            vec![
                RepoPath::new("a.txt").expect("path"),
                RepoPath::new("b.txt").expect("path"),
            ]
        );
        // One commit above the target got a new id.
        assert_eq!(changes.replayed, 1);
        assert_eq!(fixture.git(&["log", "--format=%s"]), "tip\nbase");
        assert_eq!(fixture.git(&["rev-parse", "HEAD^"]), base);
        // The whole commit is gone: both files are back at the pre-image.
        assert_eq!(fixture.git(&["show", "HEAD:a.txt"]), "base");
        assert_eq!(fixture.git(&["show", "HEAD:b.txt"]), "base");
        assert_eq!(fixture.git(&["show", "HEAD:c.txt"]), "tip");
        assert_eq!(fixture.git(&["status", "--porcelain"]), "");
    }

    /// The HeadAmend route: partial selection at HEAD reverses only the selected
    /// paths inside HEAD itself — subject, parent and the unselected content
    /// survive, and nothing needed replaying.
    #[test]
    fn drop_selected_partial_at_head_amends_only_selected_paths() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        fixture.write("b.txt", "base\n");
        let base = fixture.commit_all("base");
        fixture.write("a.txt", "head\n");
        fixture.write("b.txt", "head\n");
        let tip = fixture.commit_all("head");

        let changes = fixture
            .repo()
            .drop_commit_paths(oid(&tip), &[RepoPath::new("a.txt").expect("path")])
            .expect("partial drop at head");
        assert_eq!(changes.route, DropRoute::HeadAmend);
        assert_eq!(changes.paths, vec![RepoPath::new("a.txt").expect("path")]);
        assert_eq!(changes.replayed, 0);
        // HEAD was rewritten in place: same subject, same parent, `b.txt`'s change
        // untouched, `a.txt` back to its pre-image.
        assert_eq!(fixture.git(&["log", "-1", "--format=%s"]), "head");
        assert_eq!(fixture.git(&["rev-parse", "HEAD^"]), base);
        assert_eq!(fixture.git(&["show", "HEAD:a.txt"]), "base");
        assert_eq!(fixture.git(&["show", "HEAD:b.txt"]), "head");
        // `apply --reverse --index` moved index and work tree, the amend moved the
        // commit: the three agree again.
        assert_eq!(fixture.git(&["status", "--porcelain"]), "");
    }

    /// The RebaseAmend route: `edit` stop at the target, reverse patch, amend,
    /// `--continue` (probe97 CASE D — every rc 0, per-commit trees correct). The
    /// amendment survives the replay and the descendant above gets a new id,
    /// which is what `replayed` promises the dialog.
    #[test]
    fn drop_selected_partial_below_head_replays() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        fixture.write("b.txt", "base\n");
        let base = fixture.commit_all("base");
        fixture.write("a.txt", "mid\n");
        fixture.write("b.txt", "mid\n");
        let middle = fixture.commit_all("middle");
        // `tip` only edits `b.txt` so its replay cannot textually conflict with the
        // a-only amendment (a conflicting replay is the parked-Ok path, tested by
        // the same contract `drop_commit` already has).
        fixture.write("b.txt", "tip\n");
        fixture.commit_all("tip");

        let changes = fixture
            .repo()
            .drop_commit_paths(oid(&middle), &[RepoPath::new("a.txt").expect("path")])
            .expect("partial drop below head");
        assert_eq!(changes.route, DropRoute::RebaseAmend);
        assert_eq!(changes.paths, vec![RepoPath::new("a.txt").expect("path")]);
        assert_eq!(changes.replayed, 1);
        // The target survives as an amended commit (only its `a.txt` half was
        // removed), and the descendant above it was re-created on top.
        assert_eq!(fixture.git(&["log", "--format=%s"]), "tip\nmiddle\nbase");
        assert_eq!(fixture.git(&["rev-parse", "HEAD^^"]), base);
        assert_eq!(fixture.git(&["show", "HEAD:a.txt"]), "base");
        assert_eq!(fixture.git(&["show", "HEAD:b.txt"]), "tip");
        // The amendment survived the replay: `middle` no longer touches `a.txt`.
        assert_eq!(
            fixture.git(&["show", "--name-only", "--format=", "HEAD^"]),
            "b.txt"
        );
        assert_eq!(fixture.git(&["status", "--porcelain"]), "");
    }

    /// probe100 CASE B measured `rebase -i` succeeding with `?? junk.txt` present, so
    /// the pre-flight reads only the two `--quiet` oracles and never a status listing.
    /// The scenario runs the RebaseAmend route — the one that actually spawns the
    /// sequencer — to prove the probe's fact end to end, and checks the untracked
    /// bytes survive the checkout/replay untouched.
    #[test]
    fn drop_selected_ignores_untracked_files() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        fixture.write("b.txt", "base\n");
        let base = fixture.commit_all("base");
        fixture.write("a.txt", "mid\n");
        fixture.write("b.txt", "mid\n");
        let middle = fixture.commit_all("middle");
        fixture.write("b.txt", "tip\n");
        fixture.commit_all("tip");
        fs::write(fixture.path().join("junk.txt"), "junk\n").expect("junk");

        let changes = fixture
            .repo()
            .drop_commit_paths(oid(&middle), &[RepoPath::new("a.txt").expect("path")])
            .expect("an untracked file must not refuse the drop");
        assert_eq!(changes.route, DropRoute::RebaseAmend);
        assert_eq!(fixture.git(&["log", "--format=%s"]), "tip\nmiddle\nbase");
        assert_eq!(fixture.git(&["rev-parse", "HEAD^^"]), base);
        assert_eq!(fixture.git(&["show", "HEAD:a.txt"]), "base");
        assert_eq!(
            fs::read_to_string(fixture.path().join("junk.txt")).expect("junk read"),
            "junk\n"
        );
    }

    /// A path the commit never touched is a business answer, not a spawn failure:
    /// the same `E_PATHSPEC_NO_MATCH`/`revert.no_file_changes` pair the revert lane
    /// gives for the same fact (D49 ② — the file exists, this commit simply did not
    /// change it), decided against the unfiltered listing with the repository left
    /// exactly as it was. The empty-selection guard answers the same pair.
    #[test]
    fn drop_selected_refuses_paths_the_commit_never_touched() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        fixture.commit_all("base");
        fixture.write("a.txt", "mid\n");
        fixture.write("b.txt", "b\n");
        let middle = fixture.commit_all("middle");
        fixture.write("c.txt", "tip\n");
        fixture.commit_all("tip");

        // `c.txt` exists in the repository — from the commit *above* — and still the
        // answer is "this commit changes none of these paths", the case the user
        // reaches by selecting in the wrong row of the log.
        let error = fixture
            .repo()
            .drop_commit_paths(oid(&middle), &[RepoPath::new("c.txt").expect("path")])
            .expect_err("c.txt is the tip's change, not the middle's");
        assert_eq!(error.code, crate::ports::E_PATHSPEC_NO_MATCH);
        assert_eq!(error.message_key, "revert.no_file_changes");

        // Defence in depth behind the session's own EmptySelection refusal: an empty
        // pathspec would mean "the whole commit" in every spawn below.
        let empty = fixture
            .repo()
            .drop_commit_paths(oid(&middle), &[])
            .expect_err("empty selection");
        assert_eq!(empty.code, crate::ports::E_PATHSPEC_NO_MATCH);
        assert_eq!(empty.message_key, "revert.no_file_changes");

        // Both guards ran before any writer: nothing moved.
        assert_eq!(fixture.git(&["log", "--format=%s"]), "tip\nmiddle\nbase");
        assert_eq!(fixture.git(&["status", "--porcelain"]), "");
    }

    /// An unborn HEAD refuses through the shared pre-flight rather than dying inside
    /// a spawn: probe101 measured the two `--quiet` oracles answering normally there
    /// (rc 0 clean / rc 1 staged) while HEAD-naming diffs die rc 128, so the state
    /// read runs unguarded and the decision is the domain's (`RewriteRefusal::Unborn`
    /// replaced the old `E_DROP_FAILED`/`drop.failed` context line).
    #[test]
    fn drop_lanes_refuse_unborn_head() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        let first = fixture.commit_all("base");
        // An unborn branch holding the previous tree in the index — exactly the
        // state an in-progress initial commit leaves, and structurally the fresh
        // `git init` state probe101 measured (HEAD names a nonexistent ref).
        fixture.git(&["checkout", "-q", "--orphan", "fresh"]);

        for error in [
            fixture
                .repo()
                .drop_commit(oid(&first))
                .expect_err("drop on an unborn HEAD"),
            fixture
                .repo()
                .drop_commit_paths(oid(&first), &[RepoPath::new("a.txt").expect("path")])
                .expect_err("Drop Selected Changes on an unborn HEAD"),
        ] {
            assert_eq!(error.code, crate::ports::E_DROP_FAILED);
            assert_eq!(error.message_key, "drop.unborn");
        }
        // Refused before any writer: the staged half of the initial commit survives.
        assert_eq!(fixture.git(&["status", "--porcelain"]), "A  a.txt");
    }

    /// A merge anywhere at-or-above the target refuses *this* lane too, not just
    /// `drop_commit` (probe94 CASE H/I: the replay flattens it away, and
    /// `--rebase-merges` with a hand-injected todo destroys it anyway). The refusal
    /// is the pre-flight's, so it lands *before* the listing spawn: the selection
    /// does not have to be valid for the answer to be `drop.merge_in_history`.
    #[test]
    fn drop_selected_refuses_merge_in_replay_range() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.commit_all("first");
        fixture.write("b.txt", "b\n");
        let second = fixture.commit_all("second");
        fixture.git(&["checkout", "-q", "-b", "side", "HEAD^"]);
        fixture.write("s.txt", "s\n");
        fixture.commit_all("side");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.git(&["merge", "-q", "--no-ff", "-m", "merge", "side"]);

        let error = fixture
            .repo()
            .drop_commit_paths(oid(&second), &[RepoPath::new("b.txt").expect("path")])
            .expect_err("merge tip would be flattened away");
        assert_eq!(error.code, crate::ports::E_DROP_FAILED);
        assert_eq!(error.message_key, "drop.merge_in_history");
        assert_eq!(fixture.git(&["log", "-1", "--format=%s"]), "merge");
        assert!(fixture.path().join("s.txt").exists());
    }

    /// The repository's only commit is `RewriteRefusal::OnlyCommit`, not the old
    /// context-only `drop.failed`: the pre-flight's chain is one parentless entry,
    /// so both lanes answer `drop.only_commit` before any spawn — and the commit,
    /// the index and the work tree all survive the refusal untouched.
    #[test]
    fn drop_of_the_only_commit_answers_only_commit() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "only\n");
        let only = fixture.commit_all("only");

        let error = fixture
            .repo()
            .drop_commit(oid(&only))
            .expect_err("the only commit cannot be dropped");
        assert_eq!(error.code, crate::ports::E_DROP_FAILED);
        assert_eq!(error.message_key, "drop.only_commit");

        // Drop Selected Changes with the complete selection funnels into the same
        // pre-flight, so the same commit answered by the same refusal, not by the
        // route logic below it.
        let error = fixture
            .repo()
            .drop_commit_paths(oid(&only), &[RepoPath::new("a.txt").expect("path")])
            .expect_err("the only commit cannot be dropped by paths either");
        assert_eq!(error.code, crate::ports::E_DROP_FAILED);
        assert_eq!(error.message_key, "drop.only_commit");

        assert_eq!(fixture.git(&["log", "--format=%s"]), "only");
        assert_eq!(fixture.git(&["status", "--porcelain"]), "");
    }

    /// The rename trap (revert.rs `expand_selection`, probe18 L3/probe20 N2) proven
    /// through this lane end to end: the user selects only the **new** name of a
    /// rename — the only name the work tree still shows — and the engine drags the
    /// old name into the pathspec anyway, because a one-sided patch reads
    /// `new file mode`/deletion and its reverse would destroy content instead of
    /// renaming back. The reported `paths` are the expanded pair, and HEAD after
    /// the amend holds the pre-rename tree plus the untouched half.
    #[test]
    fn drop_selected_pulls_the_rename_partner_into_the_patch() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "shared content\nshared tail\n");
        fixture.write("c.txt", "base\n");
        let base = fixture.commit_all("base");
        fixture.git(&["mv", "a.txt", "b.txt"]);
        fixture.write("c.txt", "head\n");
        let tip = fixture.commit_all("head");

        let changes = fixture
            .repo()
            .drop_commit_paths(oid(&tip), &[RepoPath::new("b.txt").expect("path")])
            .expect("partial drop of the new side of a rename");
        // `c.txt` keeps the commit partial (HeadAmend at HEAD), and the returned
        // paths are the *expanded* pair, sorted — the dialog must say which two
        // files the patch actually touched.
        assert_eq!(changes.route, DropRoute::HeadAmend);
        assert_eq!(
            changes.paths,
            vec![
                RepoPath::new("a.txt").expect("path"),
                RepoPath::new("b.txt").expect("path"),
            ]
        );
        assert_eq!(changes.replayed, 0);
        // The reverse patch renamed in place: `a.txt` is back with its bytes,
        // `b.txt` is gone, and the unselected half of HEAD survived — the shape of
        // the pre-rename tree plus `c.txt`'s change, on the same parent, same subject.
        assert_eq!(
            fixture.git(&["ls-tree", "--name-only", "HEAD"]),
            "a.txt\nc.txt"
        );
        assert_eq!(
            fixture.git(&["show", "HEAD:a.txt"]),
            "shared content\nshared tail"
        );
        assert_eq!(fixture.git(&["show", "HEAD:c.txt"]), "head");
        assert_eq!(fixture.git(&["rev-parse", "HEAD^"]), base);
        assert_eq!(fixture.git(&["log", "-1", "--format=%s"]), "head");
        assert_eq!(fixture.git(&["status", "--porcelain"]), "");
    }

    /// Base commit plus a `side` branch where `name` is deleted, then back on `main`
    /// where it is edited — the merge of the two is the `UD` arm (stages 1+2, "
    /// updated by us / deleted by them"), left on disk by git's own
    /// "Version HEAD of … left in tree".
    fn conflict_ud(fixture: &Fixture, name: &str) -> String {
        fixture.write(name, "base\n");
        fixture.commit_all("base");
        fixture.git(&["checkout", "-q", "-b", "side"]);
        fixture.remove(name);
        let side = fixture.commit_all("side deletes");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write(name, "ours\n");
        fixture.commit_all("ours edits");
        side
    }

    /// The mirror fixture: `side` edits and `main` deletes, giving `DU` (stages 1+3).
    fn conflict_du(fixture: &Fixture, name: &str) -> String {
        fixture.write(name, "base\n");
        fixture.commit_all("base");
        fixture.git(&["checkout", "-q", "-b", "side"]);
        fixture.write(name, "theirs\n");
        let side = fixture.commit_all("side edits");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.remove(name);
        fixture.commit_all("ours deletes");
        side
    }

    #[test]
    fn resolve_by_removal_clears_stages_and_deletes_the_surviving_file() {
        // The contract this whole lane exists for, stated as the two halves that
        // `mark_resolved` cannot both satisfy: the stages go *and* the file goes.
        // `.tmp/rmlane-1212/out4.log` measured `add -A` passing the first half and
        // failing the second (rc 0, stages empty, index row re-staged at the
        // surviving blob, file on disk) — so asserting only `ls-files -u` empty
        // would pin the exact bug this method replaces.
        for (label, build) in [
            ("UD", conflict_ud as fn(&Fixture, &str) -> String),
            ("DU", conflict_du as fn(&Fixture, &str) -> String),
        ] {
            let fixture = Fixture::new();
            let side = build(&fixture, "t.txt");
            let mut repo = fixture.repo();
            repo.merge(oid(&side), false, None)
                .expect("conflicting merge");
            assert_eq!(
                fixture
                    .git(&["ls-files", "-u", "--", "t.txt"])
                    .lines()
                    .count(),
                2,
                "{label}: a delete-side conflict is two stage rows"
            );
            assert!(
                fixture.path().join("t.txt").exists(),
                "{label}: opens with the file on disk"
            );

            repo.resolve_by_removal(&[RepoPath::new("t.txt").expect("path")])
                .unwrap_or_else(|error| panic!("{label}: {label} must resolve: {error:?}"));

            assert_eq!(
                fixture.git(&["ls-files", "-u"]),
                "",
                "{label}: stages cleared"
            );
            assert_eq!(
                fixture.git(&["ls-files", "-s", "--", "t.txt"]),
                "",
                "{label}: no index row"
            );
            assert!(
                !fixture.path().join("t.txt").exists(),
                "{label}: the removal must take the worktree file too"
            );
            // The merge is not finished by resolving one path: `continue` is still
            // the commit, and `git rm` leaves the sequencer state alone.
            assert!(
                fixture.path().join(".git/MERGE_HEAD").exists(),
                "{label}: MERGE_HEAD must survive for the continue"
            );
        }
    }

    #[test]
    fn resolve_by_removal_refuses_a_content_conflict_and_keeps_the_file() {
        // The refusal is the point of the guard, and the assertion that matters is
        // the one after it: `git rm` *succeeds* on a UU path once the worktree copy
        // is clean (`.tmp/rmlane-1212/out6.log` D1 measures plain `rm` on a clean
        // tracked file at rc 0, file gone), so nothing below this line is
        // self-protecting. `-f` is excluded for the same reason — D2 measures it
        // destroying an unrelated dirty file at rc 0 where the plain form refuses.
        let fixture = Fixture::new();
        fixture.write("t.txt", "base\n");
        fixture.commit_all("base");
        fixture.git(&["checkout", "-q", "-b", "side"]);
        fixture.write("t.txt", "theirs\n");
        let side = fixture.commit_all("side edits");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("t.txt", "ours\n");
        fixture.commit_all("ours edits");

        let mut repo = fixture.repo();
        repo.merge(oid(&side), false, None)
            .expect("conflicting merge");
        let error = repo
            .resolve_by_removal(&[RepoPath::new("t.txt").expect("path")])
            .expect_err("a content conflict is not resolved by deleting");
        assert_eq!(error.code, "E_STAGE_FAILED");
        assert_eq!(error.message_key, "conflict.removal_blocked");
        assert_eq!(error.context.as_deref(), Some("t.txt (UU)"));
        assert!(
            fixture.path().join("t.txt").exists(),
            "a refused removal must leave the user's file alone"
        );
        assert!(
            !fixture.git(&["ls-files", "-u"]).is_empty(),
            "a refusal must not consume the conflict"
        );
    }

    #[test]
    fn resolve_by_removal_refuses_a_path_the_index_does_not_list_as_unmerged() {
        // A stale menu, not a hostile one: the row said conflict, the index no
        // longer agrees. The distinguishing case is a *clean tracked* file, because
        // that is the input where plain `git rm` would happily answer rc 0 and
        // delete it — the guard is the only thing between a stale render and a lost
        // file.
        let fixture = Fixture::new();
        fixture.write("t.txt", "base\n");
        fixture.commit_all("base");

        let mut repo = fixture.repo();
        let error = repo
            .resolve_by_removal(&[RepoPath::new("t.txt").expect("path")])
            .expect_err("nothing is unmerged");
        assert_eq!(error.code, "E_STAGE_FAILED");
        assert_eq!(error.message_key, "conflict.removal_not_unmerged");
        assert_eq!(error.context.as_deref(), Some("t.txt"));
        assert!(fixture.path().join("t.txt").exists());
        assert_eq!(fixture.git(&["status", "--porcelain"]), "");

        let missing = repo
            .resolve_by_removal(&[RepoPath::new("nope.txt").expect("path")])
            .expect_err("absent from the index entirely");
        assert_eq!(missing.message_key, "conflict.removal_not_unmerged");
    }

    #[test]
    fn resolve_by_removal_aims_at_the_path_it_was_given_and_no_other() {
        // The D38 literal prefix, re-proved on the destructive verb. `mark_resolved`
        // measures the hazard on `add -A` (`.tmp/verget/probe20.log` W3: a widened
        // pathspec stages a neighbouring file); on `git rm` the same widening
        // *deletes* it. Two siblings that differ only in what a glob would read make
        // the difference observable, and both must be conflicted so that a
        // widening could not hide behind "that path was not a conflict anyway".
        let fixture = Fixture::new();
        fixture.write("a[1].txt", "base\n");
        fixture.write("a1.txt", "base\n");
        fixture.commit_all("base");
        fixture.git(&["checkout", "-q", "-b", "side"]);
        fixture.remove("a[1].txt");
        fixture.remove("a1.txt");
        let side = fixture.commit_all("side deletes both");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("a[1].txt", "ours\n");
        fixture.write("a1.txt", "ours\n");
        fixture.commit_all("ours edits both");

        let mut repo = fixture.repo();
        repo.merge(oid(&side), false, None)
            .expect("conflicting merge");
        assert_eq!(
            fixture.git(&["ls-files", "-u"]).lines().count(),
            4,
            "both siblings open conflicted"
        );
        // `-s` lists unmerged rows too, so "empty" would be wrong here and "non-empty"
        // would prove nothing; the strongest statement is that nothing about the
        // sibling's index rows changed.
        let sibling_rows = fixture.git(&["ls-files", "-s", "--", "a1.txt"]);
        assert_eq!(sibling_rows.lines().count(), 2);

        repo.resolve_by_removal(&[RepoPath::new("a[1].txt").expect("path")])
            .expect("remove the bracketed path only");

        assert!(!fixture.path().join("a[1].txt").exists(), "target removed");
        assert_eq!(
            fixture
                .git(&["ls-files", "-u", "--", "a1.txt"])
                .lines()
                .count(),
            2,
            "the sibling keeps its conflict: a widened pathspec would have consumed it"
        );
        assert_eq!(
            fixture.git(&["ls-files", "-s", "--", "a1.txt"]),
            sibling_rows,
            "the sibling's index rows are untouched"
        );
        assert!(
            fixture.path().join("a1.txt").exists(),
            "the sibling file survives"
        );
    }

    /// The exact shape that raced in the round-91 full run: same pid, same clock
    /// reading, two callers. Deterministic on purpose — a test that spun threads and
    /// hoped the clock repeated would pass vacuously whenever the clock happened to
    /// tick between the calls, which is most of the time on Windows. Drop the
    /// `{seq}` from [`scratch_dir_name`] and this goes red immediately.
    #[test]
    fn scratch_names_differ_when_the_clock_repeats() {
        let nanos = 1_700_000_000_000_000_000;
        assert_ne!(
            scratch_dir_name(nanos, 0),
            scratch_dir_name(nanos, 1),
            "two callers reading the same clock instant must not name the same directory"
        );
    }

    /// The production path, at the concurrency the harness actually offers. Every
    /// workspace is held alive at once, so if two resolved to one directory the
    /// second `create_dir` fails rather than sharing — the failure this fix exists to
    /// make loud. Complements the deterministic test above: that one proves the name
    /// carries a discriminator, this one proves `new` actually creates and that
    /// [`TempWorkspace`]'s `Drop` cleans up afterwards.
    #[test]
    fn simultaneous_scratch_directories_are_disjoint() {
        let lanes = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(1);
        let handles: Vec<_> = (0..lanes)
            .map(|_| std::thread::spawn(TempWorkspace::new))
            .collect();
        // Held alive across every assertion below: dropping one early would delete
        // its directory and turn the `is_dir` checks into the very race being tested.
        let workspaces: Vec<TempWorkspace> = handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .expect("lane panicked")
                    .expect("create scratch dir")
            })
            .collect();

        let mut dirs: Vec<PathBuf> = workspaces.iter().map(|ws| ws.dir.clone()).collect();
        dirs.sort();
        let before = dirs.len();
        dirs.dedup();
        assert_eq!(
            dirs.len(),
            before,
            "two scratch workspaces shared a directory — the naming scheme is not unique"
        );

        // Every directory really exists while its owner holds it, which is the
        // guarantee `reserve` relies on for `--output=`.
        for ws in &workspaces {
            assert!(
                ws.dir.is_dir(),
                "{} must exist while held",
                ws.dir.display()
            );
        }

        let first = workspaces[0].dir.clone();
        drop(workspaces);
        assert!(
            !first.exists(),
            "{} must be gone once its workspace drops",
            first.display()
        );
    }
}
