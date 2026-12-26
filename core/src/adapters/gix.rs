//! gix read adapter (`GitRead`, DESIGN.md 4.1 / 4.12.3 / D3).
//!
//! `GixRepo` owns a [`gix::ThreadSafeRepository`] (`Send + Sync`) and derives a
//! thread-local handle per call, matching the "handle per thread, never share a
//! repository handle across threads" rule of 4.12.3.
//!
//! Security baseline (4.10): the repository is opened with
//! [`gix::open::Options::isolated()`], so `system`/`global` configuration and
//! `GIT_*` environment overrides of the host can not leak into a repository the
//! user merely opened (e.g. `core.fsmonitor`, `filter.*`, `diff.external`).
//!
//! Identifier mapping: [`Oid`] is a fixed 20 byte SHA-1 digest, so object ids of
//! a SHA-256 repository are not representable (documented in 4.10); such oids
//! surface as an error instead of a panic.

use crate::domain::change::{Change, ChangeKind, ConflictState, Stage};
use crate::domain::divergence::{divergence, Divergence};
use crate::domain::ids::{Oid, RepoPath};
use crate::domain::ignore::IgnoreAddress;
use crate::domain::logwalk::{CommitMeta, PathTouch, PathTouchReport};
use crate::domain::patch::IndexMode;
use crate::domain::restore::TreeEntry;
use crate::domain::stash::{self, StashEntry};
use crate::domain::state::GitOpFlags;
use crate::ports::{
    BlobBytes, ChangedFile, CommitDetail, ConflictStages, DiffScope, EntryModesResult,
    FileContentPair, FileContentPairResult, GitError, GitRead, HeadInfo, IgnoreBodyResult,
    ModeSource, RefCategory, RefInfo, ReflogEntry, TreeEntries, Upstream, WorktreeBytes,
    E_UNKNOWN_REVISION,
};
use gix::bstr::{BStr, ByteSlice};
use gix_status::index_as_worktree::traits::{CompareBlobs, ReadData};
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::AtomicBool;

/// Error code used when a path can not be represented as [`RepoPath`] because
/// the engine handed out bytes that are not valid UTF-8 (4.10 "no silent data
/// loss"): the row is reported as a failure instead of being dropped.
const MSG_PATH_CONTEXT: &str = "path";

#[derive(Debug)]
pub struct GixRepo {
    repo: gix::ThreadSafeRepository,
}

impl GixRepo {
    /// Open the repository whose worktree (or `.git` directory) is `root`.
    pub fn open(root: &Path) -> Result<Self, GitError> {
        match gix::open::Options::isolated().open(root) {
            Ok(repo) => Ok(Self { repo }),
            Err(gix::open::Error::NotARepository { .. }) => Err(GitError::not_a_repository(root)),
            Err(err) => Err(GitError::io(format!("open {}: {err}", root.display()))),
        }
    }

    /// Thread-local handle (4.12.3: gix handles are cheap to create per thread).
    fn local(&self) -> gix::Repository {
        self.repo.to_thread_local()
    }

    fn status_with_patterns(&self, patterns: &[String]) -> Result<Vec<Change>, GitError> {
        let mut repo = self.local();
        // Reading status must not fail because `core.safecrlf=true` turns the
        // filter pipeline's round-trip *warning* into an error: `git status` is
        // read-only and exits 0, only `git add` refuses. gix reports that error
        // from its worktree status worker as `status: ... CRLF would be
        // replaced by LF`. Suppress just that check on this thread-local
        // in-memory handle when the configured value resolves to `Fail`; every
        // other setting (absent, false, warn, eol/autocrlf/filters) is left
        // alone. The override is never written to disk.
        if safecrlf_would_fail_status(&repo) {
            let mut snapshot = repo.config_snapshot_mut();
            let _ = snapshot
                .set_value(&gix::config::tree::Core::SAFE_CRLF, "false")
                .map_err(|err| GitError::io(format!("status: config: {err}")))?;
            snapshot
                .commit()
                .map_err(|err| GitError::io(format!("status: config: {err}")))?;
        }
        let index = repo
            .index_or_empty()
            .map_err(|err| GitError::io(format!("status: index: {err}")))?;
        let state: &gix::index::State = &index;
        // gix-status 0.13 joins its worker with `expect("no panic")`, and on
        // Windows its path conversion panics on index bytes that are not UTF-8
        // (a legacy CP936 name planted by `git read-tree`). A read-only status
        // must not take the process down: hand the worker a lossy (U+FFFD)
        // in-memory copy of the index instead of the raw one, and report its
        // paths with the same lossy decode the CLI lane documents. The index
        // file itself is untouched; an all-UTF-8 index takes the original path.
        let lossy_state = lossy_status_state(state);
        let state = lossy_state.as_ref().unwrap_or(state);

        // Low-level visitor API on purpose: the high-level
        // `status(..).into_index_worktree_iter()` folds "modified right after
        // staging" (racy-git) entries into an index-update plan and drops them
        // from the iteration, which would hide real worktree edits from a
        // read-only caller (M1 Step 5).
        let dirwalk_options = repo
            .dirwalk_options()
            .map_err(|err| GitError::io(format!("status: dirwalk: {err}")))?;
        let options = gix::status::index_worktree::Options {
            // Collect+sort so equal repositories always yield equal vectors.
            sorting: Some(gix_status::index_as_worktree_with_renames::Sorting::ByPathCaseSensitive),
            dirwalk_options: Some(dirwalk_options),
            // Rename detection is a staged-side (index-vs-HEAD) concern.
            rewrites: None,
            thread_limit: None,
        };
        let mut collector = StatusCollector::default();
        let mut progress = gix::features::progress::Discard;
        let should_interrupt = AtomicBool::new(false);
        repo.index_worktree_status(
            state,
            patterns.iter().map(String::as_str).map(BStr::new),
            &mut collector,
            GitEq,
            NoSubmoduleProbe,
            &mut progress,
            &should_interrupt,
            options,
        )
        .map_err(|err| GitError::io(format!("status: {err}")))?;

        // With a lossy state in play the visitor's paths are already the
        // U+FFFD form; decode them the same lossy way instead of failing.
        let lossy_paths = lossy_state.is_some();
        let mut changes = Vec::with_capacity(collector.entries.len());
        for (path, kind) in collector.entries {
            changes.push(Change::new(
                status_path_from_bytes(&path, lossy_paths)?,
                kind,
                Stage::Unstaged,
            ));
        }
        // Conflicts are reported from the index itself (stage 1/2/3) and
        // deduplicated per path, independent of the visitor output.
        for (path, conflict) in conflicted_paths(state) {
            changes.push(
                Change::new(
                    status_path_from_bytes(path, lossy_paths)?,
                    ChangeKind::Conflict,
                    Stage::Unstaged,
                )
                .with_conflict(conflict),
            );
        }
        changes.sort();
        changes.dedup();
        Ok(changes)
    }
}

impl GitRead for GixRepo {
    fn head(&self) -> Result<Option<HeadInfo>, GitError> {
        let repo = self.local();
        let head = match repo.head() {
            Ok(head) => head,
            // A repository without a `HEAD` file is treated like an unborn HEAD.
            Err(gix::reference::find::existing::Error::NotFound) => return Ok(None),
            Err(err) => return Err(GitError::io(format!("head: {err}"))),
        };
        match head.kind {
            gix::head::Kind::Unborn(_) => Ok(None),
            gix::head::Kind::Symbolic(reference) => {
                let Some(target) = reference.target.try_id() else {
                    // A symbolic HEAD whose referent has no target yet.
                    return Ok(None);
                };
                Ok(Some(HeadInfo {
                    id: oid_from_gix(target)?,
                    branch: Some(native_string(reference.name.shorten())),
                    detached: false,
                }))
            }
            gix::head::Kind::Detached { target, peeled } => Ok(Some(HeadInfo {
                id: oid_from_gix(&peeled.unwrap_or(target))?,
                branch: None,
                detached: true,
            })),
        }
    }

    fn refs(&self) -> Result<Vec<RefInfo>, GitError> {
        let repo = self.local();
        let platform = repo
            .references()
            .map_err(|err| GitError::io(format!("refs: {err}")))?;
        let iter = platform
            .all()
            .map_err(|err| GitError::io(format!("refs: {err}")))?;
        let iter = iter
            .peeled()
            .map_err(|err| GitError::io(format!("refs: {err}")))?;
        let mut refs = Vec::new();
        for reference in iter {
            // Broken/unresolvable refs are skipped: one bad ref must not hide the
            // rest of the branch tree (2.4.1).
            let Ok(reference) = reference else { continue };
            let Some(target) = reference.try_id() else {
                continue;
            };
            refs.push(RefInfo {
                name: native_string(reference.name().as_bstr()),
                target: oid_from_gix(&target)?,
                category: ref_category(reference.name().category()),
            });
        }
        // Deterministic order (stable snapshots, 4.12.4).
        refs.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(refs)
    }

    /// Unstaged half of the change list only: index-vs-worktree, untracked files
    /// and conflicts. The staged half (index-vs-HEAD) is served by `git2`
    /// (`GitWrite::staged_changes`, M1 Step 5). `patterns` restrict the scan to
    /// dirty paths (empty = whole worktree).
    fn status(&self) -> Result<Vec<Change>, GitError> {
        self.status_with_patterns(&[])
    }

    fn status_scoped(&self, paths: &[RepoPath]) -> Result<Vec<Change>, GitError> {
        let patterns: Vec<String> = paths.iter().map(|path| path.as_str().to_string()).collect();
        self.status_with_patterns(&patterns)
    }

    /// Native answer from gix: `is_shallow` stats `.git/shallow` and calls the
    /// repository shallow only when that file exists and is non-empty — the
    /// same definition git itself uses. No spawn and no object walk: one stat,
    /// which is why the primary read lane must be the one that overrides the
    /// port default (a lane that forgot to would hand the UI a silent
    /// "not shallow", the exact false all-clear the port doc forbids).
    fn is_shallow(&self) -> Result<bool, GitError> {
        Ok(self.local().is_shallow())
    }

    fn log(&self, start: Option<Oid>, limit: usize) -> Result<Vec<CommitMeta>, GitError> {
        let repo = self.local();
        let mut out = Vec::new();
        if limit == 0 {
            return Ok(out);
        }
        let mut next = match start {
            Some(id) => Some(oid_to_gix(&id)),
            None => head_id(&repo)?.map(|id| oid_to_gix(&id)),
        };
        while let Some(id) = next {
            if out.len() >= limit {
                break;
            }
            // A damaged commit ends the linear walk; it must not fail the page
            // (same degrade-not-fail contract as `commit_meta`).
            let Ok(commit) = repo.find_commit(id) else {
                break;
            };
            let Ok(meta) = meta_from_commit(&commit) else {
                break;
            };
            next = commit.parent_ids().next().map(|parent| parent.detach());
            out.push(meta);
        }
        Ok(out)
    }

    /// Every side is one of the two gated primitives below, so no scope of
    /// [`Self::diff_scope`] can disagree with a caller-built pair by
    /// construction: parity between the two lanes is what
    /// [`crate::app::session::Session::read_with_fallback`] relies on
    /// (DESIGN.md 4.1 / 4.12.2 「Git 兜底」). An empty file and an absent path are deliberately not
    /// distinguished here — the caller's three answers are the same on both
    /// lanes, which is exactly what a content diff needs.
    fn diff_content(
        &self,
        path: &RepoPath,
        from: Option<Oid>,
        to: Option<Oid>,
    ) -> FileContentPairResult {
        let repo = self.local();
        let base = match from {
            Some(id) => blob_at_commit(&repo, path, &id)?,
            None => match head_id(&repo)? {
                Some(head) => blob_at_commit(&repo, path, &head)?,
                // Unborn HEAD: there is no baseline.
                None => BlobBytes::Absent,
            },
        };
        let worktree = match to {
            Some(id) => blob_at_commit(&repo, path, &id)?,
            None => read_worktree_file(&repo, path)?,
        };
        Ok(FileContentPair { base, worktree })
    }

    /// Same primitives as `diff_content` plus [`index_blob_gated`], so the scopes
    /// agree with each other by construction (parity with the CLI lane is what
    /// `read_with_fallback` relies on; probe `.tmp/lu-probe/probe.log` §Q3).
    /// The index side answers `Absent` for a missing stage-0 entry and for a
    /// submodule entry (`entry.mode.is_submodule()`), matching the CLI lane's
    /// `git show :path` failure mapping (probe §Q4/§Q6), so a gitlink scopes to
    /// two `Absent`s on both lanes rather than diverging on the fallback hop.
    fn diff_scope(&self, path: &RepoPath, scope: DiffScope) -> FileContentPairResult {
        let repo = self.local();
        match scope {
            DiffScope::HeadToWorktree => self.diff_content(path, None, None),
            DiffScope::HeadToIndex => Ok(FileContentPair {
                base: match head_id(&repo)? {
                    Some(head) => blob_at_commit(&repo, path, &head)?,
                    // Unborn HEAD: there is no baseline (same arm as above).
                    None => BlobBytes::Absent,
                },
                worktree: index_blob_gated(&repo, path)?,
            }),
            DiffScope::IndexToWorktree => Ok(FileContentPair {
                base: index_blob_gated(&repo, path)?,
                worktree: read_worktree_file(&repo, path)?,
            }),
        }
    }

    fn rev_parse(&self, rev: &str) -> Result<Option<Oid>, GitError> {
        let repo = self.local();
        match repo.rev_parse_single(rev) {
            Ok(id) => Ok(oid_from_gix(&id.detach()).ok()),
            // Unknown revisions are a normal "not found" for a compare entry.
            Err(_) => Ok(None),
        }
    }

    fn read_blob_at(&self, path: &RepoPath, commit: Oid) -> Result<BlobBytes, GitError> {
        // Size before bytes (D65): the diff primitive and this one are the same
        // header-first walk (see `blob_at_commit`), so the pair lanes and the
        // single-blob lane refuse the same blob at the same size by
        // construction — the read-lane parity `read_with_fallback` relies on
        // cannot drift between two copies of the peel.
        blob_at_commit(&self.local(), path, &commit)
    }

    fn upstream_of_branch(&self, branch: &str) -> Result<Option<Upstream>, GitError> {
        let repo = self.local();
        let direction = gix::remote::Direction::Fetch;
        let Some(remote) = repo.branch_remote_name(BStr::new(branch), direction) else {
            // No `branch.<name>.remote` (or no remote at all) => no upstream.
            return Ok(None);
        };
        let remote = match remote {
            gix::remote::Name::Symbol(name) => name.to_string(),
            // 2.11.3: an URL in the branch configuration is a broken setup, not
            // an absent upstream, so it must not be reported as `None`.
            gix::remote::Name::Url(url) => {
                return Err(GitError::io(format!(
                    "branch.{branch}.remote is a url: {url}"
                )));
            }
        };
        let inlined = format!("refs/heads/{branch}");
        let full_name: gix::refs::FullName = inlined
            .clone()
            .try_into()
            .map_err(|err| GitError::invalid_path(format!("{inlined}: {err}")))?;
        let remote_ref = match repo.branch_remote_ref_name(name_ref(&full_name), direction) {
            // `branch.<name>.merge` unset: the upstream is only half configured.
            None => return Ok(None),
            Some(Err(err)) => {
                return Err(GitError::io(format!("branch.{branch}.merge: {err}")));
            }
            Some(Ok(name)) => name.into_owned(),
        };
        // `branch_remote_ref_name` yields the configured *merge* ref
        // (`refs/heads/main`), not the remote-tracking ref. Map the standard
        // heads refspec onto refs/remotes/<remote>/... so the branch tree can
        // look up the upstream tip (custom refspecs fall back to the raw name).
        let merge_ref = native_string(remote_ref.as_bstr());
        let tracking_ref = merge_ref
            .strip_prefix("refs/heads/")
            .map(|branch| format!("refs/remotes/{remote}/{branch}"))
            .unwrap_or(merge_ref.clone());
        let short_branch = tracking_ref
            .strip_prefix(&format!("refs/remotes/{remote}/"))
            .unwrap_or(&merge_ref)
            .to_string();
        Ok(Some(Upstream {
            remote,
            branch: short_branch,
            remote_ref: tracking_ref,
        }))
    }

    fn divergence_of(&self, ours: Oid, theirs: Oid) -> Result<Divergence, GitError> {
        let repo = self.local();
        let parents = |id: &Oid| -> Vec<Oid> {
            // Missing/corrupt commits behave like parentless ones so a damaged
            // object can not fail the badge computation (2.4.1 degrade rule).
            let Ok(commit) = repo.find_commit(oid_to_gix(id)) else {
                return Vec::new();
            };
            commit
                .parent_ids()
                .filter_map(|parent| oid_from_gix(&parent).ok())
                .collect()
        };
        Ok(divergence(ours, theirs, parents))
    }

    fn commit_detail(&self, id: Oid) -> Result<CommitDetail, GitError> {
        let repo = self.local();
        let commit = repo
            .find_commit(oid_to_gix(&id))
            .map_err(|err| GitError::not_found(format!("commit {}: {err}", id.to_hex())))?;
        let meta = meta_from_commit(&commit)?;
        let tree = oid_from_gix(&commit.tree_id().map_err(decode_error)?)?;
        let commit_tree = commit
            .tree()
            .map_err(|err| GitError::io(format!("commit {} tree: {err}", id.to_hex())))?;
        let parent_tree = match commit.parent_ids().next() {
            // 2.4.3: compare against the FIRST parent only.
            Some(parent) => match repo.find_commit(parent) {
                Ok(parent) => parent
                    .tree()
                    .map_err(|err| GitError::io(format!("parent {} tree: {err}", id.to_hex())))?,
                // Corrupt parent object: compare against the empty tree instead
                // of failing the detail pane.
                Err(_) => repo.empty_tree(),
            },
            // Root commit: every file is added relative to the empty tree.
            None => repo.empty_tree(),
        };

        let mut platform = parent_tree
            .changes()
            .map_err(|err| GitError::io(format!("commit {} diff: {err}", id.to_hex())))?;
        // Rename pairing on, pinned to git's own default rather than read from
        // repo config. `Tree::changes()` seeds this from `diff.renames`, so
        // leaving it alone would let one developer setting split a rename into
        // two rows here while the CLI lane — which passes an explicit `-M`, and
        // plumbing ignores `diff.renames` (measured, `.tmp/r46-rnprobe/w2`) —
        // still pairs it. `Rewrites::default()` is `{ copies: None, percentage:
        // Some(0.5), limit: 1000 }` (gix-diff-0.66's rewrites/mod.rs `Default`),
        // i.e. renames at 50 % similarity and no copy tracking, which is exactly
        // what the CLI lane's bare `-M` asks git for. Both engines therefore
        // answer 「是不是改名」 with the same threshold, and the cap on
        // permutations keeps a pathological commit from turning the details pane
        // into an O(n²) similarity sweep.
        platform
            .track_path()
            .track_rewrites(Some(gix::diff::Rewrites::default()));
        let mut changed_files: Vec<ChangedFile> = Vec::new();
        let mut failure: Option<GitError> = None;
        platform
            .for_each_to_obtain_tree(
                &commit_tree,
                |change| -> Result<gix::object::tree::diff::Action, GitError> {
                    let mut old_path: Option<RepoPath> = None;
                    let kind = match change.event {
                        gix::object::tree::diff::change::Event::Addition { entry_mode, .. } => {
                            // Directories are diffed recursively, their entries are the rows.
                            if entry_mode.is_tree() {
                                return Ok(gix::object::tree::diff::Action::Continue);
                            }
                            ChangeKind::Added
                        }
                        gix::object::tree::diff::change::Event::Deletion { entry_mode, .. } => {
                            if entry_mode.is_tree() {
                                return Ok(gix::object::tree::diff::Action::Continue);
                            }
                            ChangeKind::Deleted
                        }
                        gix::object::tree::diff::change::Event::Modification {
                            previous_entry_mode,
                            entry_mode,
                            ..
                        } => {
                            if previous_entry_mode.is_tree() || entry_mode.is_tree() {
                                return Ok(gix::object::tree::diff::Action::Continue);
                            }
                            if previous_entry_mode.kind() == entry_mode.kind() {
                                ChangeKind::Modified
                            } else {
                                ChangeKind::TypeChanged
                            }
                        }
                        gix::object::tree::diff::change::Event::Rewrite {
                            source_location,
                            copy,
                            ..
                        } => {
                            // A rename whose source cannot be decoded is still a
                            // rename at the destination, and the row list must not
                            // lose the destination over a source it cannot name —
                            // but it must not guess either, so an undecodable
                            // source degrades to "no provenance" and the header
                            // states none.
                            old_path = path_from_bytes(source_location.as_ref()).ok();
                            // `copy` is the flag that separates git's `C` from its
                            // `R`. The model has no `Copied` kind, so a copy keeps
                            // the historical mapping to `Added` (`parse_name_status`
                            // does the same for the CLI lane) and its source rides
                            // in `old_path` unlabelled — see the invariant on
                            // `ChangedFile::old_path`: consumers gate on `kind`, so
                            // an unlabelled source cannot make the UI claim a
                            // deletion that never happened.
                            if copy {
                                ChangeKind::Added
                            } else {
                                ChangeKind::Renamed
                            }
                        }
                    };
                    match path_from_bytes(change.location) {
                        Ok(path) => changed_files.push(ChangedFile {
                            path,
                            kind,
                            old_path,
                        }),
                        Err(err) => {
                            failure = Some(err);
                            return Ok(gix::object::tree::diff::Action::Cancel);
                        }
                    }
                    Ok(gix::object::tree::diff::Action::Continue)
                },
            )
            .map_err(|err| GitError::io(format!("commit {} diff: {err}", id.to_hex())))?;
        if let Some(err) = failure {
            return Err(err);
        }
        // Deterministic order, each path once (2.4.3).
        changed_files.sort_by(|a, b| a.path.cmp(&b.path));
        changed_files.dedup_by(|a, b| a.path == b.path);

        let message = meta.full_message();
        Ok(CommitDetail {
            id: meta.id,
            parents: meta.parents,
            tree: Some(tree),
            message,
            author_name: meta.author_name,
            author_email: meta.author_email,
            author_time: meta.author_time,
            committer_name: meta.committer_name,
            committer_email: meta.committer_email,
            committer_time: meta.committer_time,
            changed_files,
        })
    }

    /// Native path filter probe (2.4.2 `>` filter): the same first-parent tree
    /// comparison [`GitRead::commit_detail`] performs for the changed-files pane,
    /// stopped at the first entry under one of `paths`.
    ///
    /// Both halves of that choice are load-bearing:
    /// - **Parity by construction.** Answering from the same diff the details pane
    ///   renders means a row the list claims touched a path always shows that path
    ///   when opened. A second, independent matcher (git's pathspec, gix's own
    ///   path walking) would need its own agreement tests for `*`, `?`, `[`,
    ///   case-insensitive file systems and rename pairing — and every divergence
    ///   would surface as "the list lies about this row".
    /// - **Literal prefix matching**, identical to
    ///   [`RepoPath::starts_with_path`]: a wildcard typed into the filter is a
    ///   character of a path, not a pattern. The CLI lane reaches the same rule
    ///   through a `:(literal)` pathspec; measured, a plain pathspec also treats
    ///   `*` as a pattern, so the literal spelling is what keeps the two engines
    ///   answering the same question.
    ///
    /// A root commit compares against the empty tree, matching both
    /// [`GitRead::commit_detail`] and the CLI lane (measured: `--no-walk` diffs a
    /// root commit against the empty tree without `--root`).
    fn commits_touch_paths(
        &self,
        ids: &[Oid],
        paths: &[RepoPath],
    ) -> Result<PathTouchReport, GitError> {
        if ids.is_empty() {
            return Ok(PathTouchReport::default());
        }
        if paths.is_empty() {
            return Ok(PathTouchReport {
                answers: ids.iter().copied().map(|id| (id, PathTouch::No)).collect(),
            });
        }
        let repo = self.local();
        let mut answers = HashMap::with_capacity(ids.len());
        for id in ids {
            answers.insert(*id, commit_touches_paths(&repo, *id, paths));
        }
        Ok(PathTouchReport { answers })
    }

    fn commit_meta(&self, id: Oid) -> Result<Option<CommitMeta>, GitError> {
        let repo = self.local();
        let Ok(commit) = repo.find_commit(oid_to_gix(&id)) else {
            // Contract for the DAG walker: unreadable objects degrade to `None`.
            return Ok(None);
        };
        match meta_from_commit(&commit) {
            Ok(meta) => Ok(Some(meta)),
            // Undecodable/corrupt commit: same degrade contract.
            Err(_) => Ok(None),
        }
    }

    /// Marker files of an in-progress operation plus the unmerged index stages
    /// (2.10.2). They live in the resolved git dir, so linked worktrees and
    /// `--separate-git-dir` repositories are covered.
    fn operation_flags(&self) -> Result<GitOpFlags, GitError> {
        let repo = self.local();
        let git_dir = repo.git_dir();
        let index = open_index(&repo)?;
        let state: &gix::index::State = &index;
        let unmerged = !conflicted_paths(state).is_empty();
        Ok(GitOpFlags {
            merge_head: marker_present(&git_dir.join("MERGE_HEAD"))?,
            rebase_merge: marker_present(&git_dir.join("rebase-merge"))?,
            rebase_apply: marker_present(&git_dir.join("rebase-apply"))?,
            cherry_pick_head: marker_present(&git_dir.join("CHERRY_PICK_HEAD"))?,
            revert_head: marker_present(&git_dir.join("REVERT_HEAD"))?,
            // Same detection as the `Conflict` rows of `status`, so the banner
            // and the change list can not disagree (2.10.2).
            unmerged_paths: unmerged,
            // `git_dir()` is gix's worktree-specific directory (`common_dir()` is the
            // shared one), which is the directory holding this worktree's
            // `rebase-merge` — the precondition `read_pause` documents, and why a
            // rebase paused in a linked worktree is reported rather than missed.
            rebase_pause: super::pause::read_pause(git_dir, unmerged),
        })
    }

    /// Stage-0 (normal) index blob; `None` when the path has no such entry, for
    /// example an untracked file or an unmerged path (2.9.2 local-vs-staged).
    /// The diff pair reads the same entry through [`index_blob_gated`] so a
    /// past-limit staged blob answers `TooLarge` instead of materialising.
    fn index_blob(&self, path: &RepoPath) -> Result<Option<Vec<u8>>, GitError> {
        let repo = self.local();
        let index = open_index(&repo)?;
        let state: &gix::index::State = &index;
        let Some(entry) = state.entry_by_path_and_stage(
            BStr::new(path.as_str()),
            gix::index::entry::Stage::Unconflicted,
        ) else {
            return Ok(None);
        };
        if entry.mode.is_submodule() {
            // A gitlink has no byte content of its own.
            return Ok(None);
        }
        read_blob_object(&repo, &entry.id)
    }

    fn staged_bytes(&self, path: &RepoPath) -> Result<BlobBytes, GitError> {
        // Same helper as the index half of `diff_scope`, so the two entry points
        // cannot disagree about the cap.
        index_blob_gated(&self.local(), path)
    }

    /// Index stages 1/2/3 of an unmerged path (`None` for a missing stage, e.g.
    /// an add/add conflict has no base), read straight from the object db.
    fn conflict_stages(&self, path: &RepoPath) -> Result<ConflictStages, GitError> {
        let repo = self.local();
        let index = open_index(&repo)?;
        let state: &gix::index::State = &index;
        let stage_blob = |stage: gix::index::entry::Stage| -> Result<Option<Vec<u8>>, GitError> {
            let name = BStr::new(path.as_str());
            let Some(entry) = state.entry_by_path_and_stage(name, stage) else {
                return Ok(None);
            };
            if entry.mode.is_submodule() {
                return Ok(None);
            }
            read_blob_object(&repo, &entry.id)
        };
        Ok(ConflictStages {
            base: stage_blob(gix::index::entry::Stage::Base)?,
            ours: stage_blob(gix::index::entry::Stage::Ours)?,
            theirs: stage_blob(gix::index::entry::Stage::Theirs)?,
        })
    }

    /// Stash list read from the stash reflog: `git stash list` is a reflog read
    /// itself, so no CLI round-trip is needed (2.14.1).
    fn stash_list(&self) -> Result<Vec<StashEntry>, GitError> {
        let repo = self.local();
        let rows = read_reflog_rows(&repo.git_dir().join("logs").join("refs").join("stash"))?;
        let mut entries = Vec::new();
        // Reflog files are oldest-first while selectors count newest-first, so
        // `stash@{0}` is the last line. Lines with a null new oid are the "drop"
        // markers left behind by `git stash drop`/`pop`; git's own list skips
        // them, so we do too.
        let live = rows.iter().rev().filter(|row| !row.id.is_zero());
        for (index, row) in live.enumerate() {
            // The row is re-formatted for the domain parser so the `WIP on
            // <branch>: ...` rules stay single-sourced (domain::stash), and the
            // reflog's own post-image oid is passed through as the entry's
            // identity — no extra object walk is needed because the reflog line
            // already carries it. Its timestamp is the entry's creation time:
            // git writes the stash commit and this line from one committer clock
            // (measured equal), so no commit read is needed for 时间 either.
            let row_text = format!(
                "{}\u{1f}{}\u{1f}{}\u{1f}{}",
                stash::selector(index),
                row.id.to_hex(),
                row.time,
                row.message
            );
            if let Some(entry) = stash::parse_list_row(&row_text) {
                entries.push(entry);
            }
        }
        Ok(entries)
    }

    /// Path-filtered history, newest first: commits reachable from `rev`
    /// (HEAD when absent) whose tree delta against their first parent for
    /// `path` is non-empty (2.9.8 File History). Comparing the tree entry —
    /// object id plus mode — is that delta; git's TREESAME merge simplification
    /// is not applied, so a merge commit that changes the path is listed too.
    fn file_history(
        &self,
        path: &RepoPath,
        rev: Option<Oid>,
        limit: usize,
    ) -> Result<Vec<CommitMeta>, GitError> {
        let repo = self.local();
        let mut out = Vec::new();
        if limit == 0 {
            return Ok(out);
        }
        let start = match rev {
            Some(rev) => {
                // rev_parse can return a tag object; a walk needs the commit it
                // peels to, the same ^{commit} the cli rev_parse resolves.
                let object = repo
                    .find_object(oid_to_gix(&rev))
                    .map_err(|_| unknown_revision(&rev))?;
                let commit = object
                    .peel_to_kind(gix::object::Kind::Commit)
                    .map_err(|_| unknown_revision(&rev))?;
                commit.id().detach()
            }
            None => match head_id(&repo)? {
                Some(head) => oid_to_gix(&head),
                None => return Ok(out),
            },
        };
        let walk = repo
            .rev_walk([start])
            .sorting(gix::traverse::commit::simple::Sorting::ByCommitTimeNewestFirst)
            .all()
            .map_err(|err| GitError::io(format!("file history walk: {err}")))?;
        for info in walk {
            if out.len() >= limit {
                break;
            }
            // A damaged commit ends the walk instead of failing the panel.
            let Ok(info) = info else { break };
            let id = info.id;
            let current = tree_entry(&repo, id, path)?;
            // First parent only, like `commit_detail` (2.4.3). At a shallow or
            // missing parent the pre-image is "absent", which makes the boundary
            // commit show up as an addition — the same shape as `git log -- path`.
            let previous = match info.parent_ids.first() {
                Some(parent) => tree_entry(&repo, *parent, path)?,
                None => None,
            };
            if current == previous {
                continue;
            }
            let Ok(commit) = repo.find_commit(id) else {
                break;
            };
            let Ok(meta) = meta_from_commit(&commit) else {
                break;
            };
            out.push(meta);
        }
        Ok(out)
    }

    /// HEAD reflog, newest first (`HEAD@{0}` is the last line of
    /// `<gitdir>/logs/HEAD`). Selector indices stay the physical reflog position
    /// so they keep matching `git reflog` even when a line is skipped.
    fn reflog(&self, limit: usize) -> Result<Vec<ReflogEntry>, GitError> {
        let repo = self.local();
        if limit == 0 {
            return Ok(Vec::new());
        }
        let rows = read_reflog_rows(&repo.git_dir().join("logs").join("HEAD"))?;
        let mut out = Vec::new();
        for (index, row) in rows.iter().rev().enumerate() {
            if out.len() >= limit {
                break;
            }
            // A null new oid means HEAD no longer resolves to an object; there
            // is no revision to show for that entry.
            if row.id.is_zero() {
                continue;
            }
            out.push(ReflogEntry {
                selector: format!("HEAD@{{{index}}}"),
                id: row.id,
                action: reflog_action(&row.message),
                summary: row.message.clone(),
                time: row.time,
            });
        }
        Ok(out)
    }

    // `blame` is deliberately left at the trait default (`E_NOT_IMPLEMENTED`):
    // gix 0.66 has no blame API at all (no `blame` symbol in its sources), so the
    // app layer routes blame to the system-git fallback instead of faking it here.

    /// Working-tree bytes come from the filesystem, not from the object database, so
    /// this lane answers it in-process rather than falling back: [`crate::adapters::fsread`]
    /// is the shared reader and the reason the traversal guard exists exactly once.
    ///
    /// A bare repository has no work tree to read, which is reported rather than
    /// answered with "every path is absent" — the latter would tell the CRLF gate that
    /// nothing needs converting, which is a claim about content it never saw.
    fn worktree_bytes(&self, paths: &[RepoPath]) -> Result<WorktreeBytes, GitError> {
        let Some(root) = self.local().work_dir().map(|path| path.to_path_buf()) else {
            return Err(GitError::io("repository has no working tree"));
        };
        crate::adapters::fsread::read_batch(&root, paths)
    }

    /// Same shared reader, same traversal guard and same bare-repository refusal as
    /// [`Self::worktree_bytes`]: a bare repository has no working tree to size, and
    /// answering "zero bytes, nothing unreadable" would tell the disk pre-flight that a
    /// commit writes nothing.
    fn worktree_sizes(&self, paths: &[RepoPath]) -> Result<crate::ports::WorktreeSizes, GitError> {
        let Some(root) = self.local().work_dir().map(|path| path.to_path_buf()) else {
            return Err(GitError::io("repository has no working tree"));
        };
        crate::adapters::fsread::size_batch(&root, paths)
    }

    /// Same in-process read and same bare-repository refusal as `worktree_bytes`
    /// above: "absent" would be a claim about paths this repository cannot have,
    /// and the editor would offer to create a file in a work tree that does not
    /// exist.
    fn worktree_file_body(&self, path: &RepoPath) -> crate::ports::WorktreeFileBodyResult {
        let Some(root) = self.local().work_dir().map(|path| path.to_path_buf()) else {
            return Err(GitError::io("repository has no working tree"));
        };
        crate::adapters::fsread::read_one_editable(&root, path)
    }

    /// Ignore-file bodies are filesystem state, so this lane answers them
    /// in-process like `worktree_bytes` above (gap ④). Path resolution mirrors
    /// the other lanes: worktree join for `.gitignore` addresses (behind the
    /// shared traversal guard for the directory dimension) and the *common* dir
    /// for `info/exclude` — `Repository::common_dir` is gix's spelling of the
    /// directory `git rev-parse --git-path info/exclude` resolves through, so
    /// linked worktrees read the same exclude file the append lane writes.
    fn read_ignore_body(&self, address: &IgnoreAddress) -> IgnoreBodyResult {
        let repo = self.local();
        let path = match address {
            IgnoreAddress::Gitignore { directory: None } => {
                let Some(root) = repo.work_dir() else {
                    return Err(GitError::io("repository has no working tree"));
                };
                root.join(".gitignore")
            }
            IgnoreAddress::Gitignore {
                directory: Some(directory),
            } => {
                let Some(root) = repo.work_dir() else {
                    return Err(GitError::io("repository has no working tree"));
                };
                let root = root.to_path_buf();
                let mut dir = crate::adapters::fsread::worktree_path(&root, directory)?;
                dir.push(".gitignore");
                dir
            }
            IgnoreAddress::Exclude => repo.common_dir().join("info").join("exclude"),
        };
        crate::adapters::fsread::read_ignore_body_at(&path, &address.display_path())
    }

    /// 「取得此版本」 pre-flight answered from the object database, one probe
    /// per batch and zero subprocesses: `<oid>:<path>` has no pathspec layer
    /// (port contract), so the whole question is "which entry does each exact
    /// component chain name", which one decoded tree per touched directory
    /// answers. The cli lane reaches the same answers through
    /// `cat-file --batch-check`; every rule below was measured against that
    /// channel on git 2.56.0.windows.2 (probes `.tmp/u-gix-tree/probe1`,
    /// `.tmp/u-gix-tree/corrupt`) so both lanes say the same sentence for the
    /// same oid and name (4.12.1 "no answer changes with the lane").
    fn tree_entries(&self, commit: Oid, paths: &[RepoPath]) -> Result<TreeEntries, GitError> {
        let repo = self.local();
        let root = resolve_tree_root(&repo, commit)?;
        let mut dirs: HashMap<
            gix::ObjectId,
            HashMap<Vec<u8>, (gix::objs::tree::EntryMode, gix::ObjectId)>,
        > = HashMap::new();
        let entries = paths
            .iter()
            .map(|path| {
                let kind = lookup_tree_entry(&repo, &mut dirs, root, path)?;
                Ok((path.clone(), kind))
            })
            .collect::<Result<Vec<_>, GitError>>()?;
        Ok(TreeEntries { entries })
    }

    /// Entry modes read natively: tree lookup per path for a commit, one index
    /// load for stage 0, and for the worktree the same rule git itself applies
    /// on Windows — a tracked path reports its index mode, only untracked paths
    /// get the [`IndexMode::from_worktree_file`] heuristic (measured:
    /// `.tmp/mode-wt/probe2.log` Q1 — with `core.fileMode=false` the
    /// index-vs-worktree diff of a 100755 index entry is empty, so git's
    /// worktree mode *is* the index mode; `probe.log` P9 — an untracked add on
    /// Windows records 100644). The cli lane answers from `ls-tree`/`ls-files`
    /// and must agree; the gix-lane test asserts that equality on one fixture.
    fn entry_modes(&self, paths: &[&RepoPath], source: ModeSource) -> EntryModesResult {
        if paths.is_empty() {
            return Ok(BTreeMap::new());
        }
        let repo = self.local();
        let mut out = BTreeMap::new();
        match source {
            ModeSource::Commit(commit) => {
                // A commit the repository does not have means "no mode anywhere
                // in that revision" — the same Absent tolerance `read_blob_at`
                // shows, so a grafted/GC'd side degrades to the pre-fix
                // `Unknown` instead of failing the whole staging call.
                let Ok(commit_obj) = repo.find_commit(oid_to_gix(&commit)) else {
                    return Ok(out);
                };
                let Ok(tree) = commit_obj.tree() else {
                    return Ok(out);
                };
                let mut buf = Vec::new();
                for path in paths {
                    let entry = tree
                        .lookup_entry_by_path(path.as_str(), &mut buf)
                        .map_err(|err| GitError::io(format!("tree mode lookup {path}: {err}")))?;
                    // Only the entry header is needed; `mode()` reads the owned
                    // decoded entry, never the scratch `buf` the walk used.
                    if let Some(entry) = entry {
                        if let Some(mode) = tree_mode_to_index_mode(entry.mode().kind()) {
                            out.insert(path.as_str().to_string(), mode);
                        }
                    }
                }
            }
            ModeSource::Index => {
                let index = open_index(&repo)?;
                let state: &gix::index::State = &index;
                for path in paths {
                    let Some(entry) = state.entry_by_path_and_stage(
                        BStr::new(path.as_str()),
                        gix::index::entry::Stage::Unconflicted,
                    ) else {
                        continue;
                    };
                    // `is_submodule` entries keep the `index_blob` convention
                    // (a gitlink is not a file mode); `to_tree_entry_mode`
                    // mirrors the same bit discretization the tree side uses.
                    if entry.mode.is_submodule() {
                        continue;
                    }
                    let Some(tree_mode) = entry.mode.to_tree_entry_mode() else {
                        continue;
                    };
                    if let Some(mode) = tree_mode_to_index_mode(tree_mode.kind()) {
                        out.insert(path.as_str().to_string(), mode);
                    }
                }
            }
            ModeSource::Worktree => {
                let index = open_index(&repo)?;
                let state: &gix::index::State = &index;
                let work_dir = repo.work_dir().map(|path| path.to_path_buf());
                for path in paths {
                    if let Some(entry) = state.entry_by_path_and_stage(
                        BStr::new(path.as_str()),
                        gix::index::entry::Stage::Unconflicted,
                    ) {
                        if !entry.mode.is_submodule() {
                            if let Some(tree_mode) = entry.mode.to_tree_entry_mode() {
                                if let Some(mode) = tree_mode_to_index_mode(tree_mode.kind()) {
                                    out.insert(path.as_str().to_string(), mode);
                                    continue;
                                }
                            }
                        }
                    }
                    // Untracked (or a bare repo without this work dir): what
                    // `git add` would record from the filesystem.
                    if let Some(root) = &work_dir {
                        let mode = IndexMode::from_worktree_file(root, path.as_str());
                        if mode != IndexMode::Unknown {
                            out.insert(path.as_str().to_string(), mode);
                        }
                    }
                }
            }
        }
        Ok(out)
    }
}

/// The one mode mapping shared by the commit-tree and index arms: `Tree`
/// (a directory) and `Commit` (a gitlink) have no file mode to report, so the
/// path stays absent from the answer like `read_blob_at`'s non-blob rule.
fn tree_mode_to_index_mode(kind: gix::objs::tree::EntryKind) -> Option<IndexMode> {
    match kind {
        gix::objs::tree::EntryKind::Blob => Some(IndexMode::Regular),
        gix::objs::tree::EntryKind::BlobExecutable => Some(IndexMode::Executable),
        gix::objs::tree::EntryKind::Link => Some(IndexMode::Symlink),
        _ => None,
    }
}

/// Content comparison for suspect entries. Unlike the stock `FastEq` it never
/// trusts the index stat size: a libgit2 checkout can materialize CRLF while the
/// index records the LF size, and a raw hash would then report a phantom
/// modification that `git status` does not show. We hash the raw bytes first and
/// then the CRLF-normalized bytes (text files only), matching git's autocrlf
/// normalization without writing the index. Only entries whose stat mismatched
/// reach this path, so the extra read is bounded.
#[derive(Clone)]
struct GitEq;

impl CompareBlobs for GitEq {
    type Output = ();

    fn compare_blobs<'a, 'b>(
        &mut self,
        entry: &gix::index::Entry,
        _worktree_blob_size: u64,
        data: impl ReadData<'a>,
        buf: &mut Vec<u8>,
    ) -> Result<Option<Self::Output>, gix_status::index_as_worktree::Error> {
        let mut stream = data.stream_worktree_file()?;
        stream.read_to_end(buf)?;
        let raw = gix::objs::compute_hash(entry.id.kind(), gix::objs::Kind::Blob, buf);
        if entry.id == raw {
            return Ok(None);
        }
        let binary = buf
            .iter()
            .take(crate::domain::diff::BINARY_SNIFF_BYTES)
            .any(|byte| *byte == 0);
        if !binary && buf.contains(&b'\r') {
            let mut normalized = Vec::with_capacity(buf.len());
            let mut index = 0;
            while index < buf.len() {
                if buf[index] == b'\r' && buf.get(index + 1) == Some(&b'\n') {
                    index += 1;
                    continue;
                }
                normalized.push(buf[index]);
                index += 1;
            }
            let hash = gix::objs::compute_hash(entry.id.kind(), gix::objs::Kind::Blob, &normalized);
            if entry.id == hash {
                return Ok(None);
            }
        }
        Ok(Some(()))
    }
}

/// Sink for [`gix::Repository::index_worktree_status`]. Paths are kept as raw
/// bytes because the visitor can not fail; they are converted afterwards.
#[derive(Default)]
struct StatusCollector {
    entries: Vec<(Vec<u8>, ChangeKind)>,
}

impl StatusCollector {
    fn push(&mut self, path: &BStr, kind: ChangeKind) {
        self.entries.push((path.to_vec(), kind));
    }
}

impl<'index> gix_status::index_as_worktree_with_renames::VisitEntry<'index> for StatusCollector {
    type ContentChange = ();
    type SubmoduleStatus = ();

    fn visit_entry(
        &mut self,
        entry: gix_status::index_as_worktree_with_renames::Entry<'index, (), ()>,
    ) {
        use gix_status::index_as_worktree::{Change as WorktreeChange, EntryStatus};
        use gix_status::index_as_worktree_with_renames::Entry as Visit;
        match entry {
            Visit::Modification {
                rela_path, status, ..
            } => {
                let kind = match status {
                    // Reported from the index stages instead, once per path.
                    EntryStatus::Conflict(_) => return,
                    // Only a stat refresh is recommended; content is unchanged.
                    EntryStatus::NeedsUpdate(_) => return,
                    EntryStatus::IntentToAdd => ChangeKind::Added,
                    EntryStatus::Change(change) => match change {
                        WorktreeChange::Removed => ChangeKind::Deleted,
                        WorktreeChange::Type => ChangeKind::TypeChanged,
                        WorktreeChange::Modification { .. } => ChangeKind::Modified,
                        // Unreachable with the no-op submodule probe below; kept
                        // for exhaustiveness of the engine enum.
                        WorktreeChange::SubmoduleModification(_) => ChangeKind::Modified,
                    },
                };
                self.push(rela_path, kind);
            }
            Visit::DirectoryContents { entry, .. } => {
                if entry.status == gix::dir::entry::Status::Untracked {
                    self.push(entry.rela_path.as_bstr(), ChangeKind::Untracked);
                }
            }
            // Unreachable with `rewrites: None`.
            Visit::Rewrite { .. } => {}
        }
    }
}

/// Nested submodule dirtiness is not part of the unstaged change model (2.2
/// lists files, not sub-repositories) and probing it would execute submodule
/// configuration of an untrusted repository (4.10), so nothing is reported.
#[derive(Clone, Copy)]
struct NoSubmoduleProbe;

impl gix_status::index_as_worktree::traits::SubmoduleStatus for NoSubmoduleProbe {
    type Output = ();
    type Error = std::io::Error;

    fn status(
        &mut self,
        _entry: &gix::index::Entry,
        _rela_path: &BStr,
    ) -> Result<Option<Self::Output>, Self::Error> {
        Ok(None)
    }
}

/// Every path that carries an unmerged index entry, with the state its stage
/// subset names. Stage 1 = base, 2 = ours, 3 = theirs.
///
/// Built per path rather than as a path set because the stage *is* the state: the
/// seven unmerged codes are a pure function of which stages exist
/// ([`ConflictState::from_stages`], measured in `.tmp/cstate-1212/measured.log`), and
/// this lane already has each entry's stage in hand. Discarding it — as the path-set
/// version did — left the Commit panel unable to tell "both modified" from "deleted by
/// them", two states whose resolution is the opposite action.
///
/// Independent of the worktree, which is the point: the measurement shows the code is
/// unchanged whether or not the file exists on disk, so a deleted file is still
/// honestly one row with one state.
fn conflicted_paths(state: &gix::index::State) -> BTreeMap<&[u8], ConflictState> {
    use gix::index::entry::Stage;
    let mut stages: BTreeMap<&[u8], (bool, bool, bool)> = BTreeMap::new();
    for entry in state
        .entries()
        .iter()
        .filter(|entry| entry.stage() != Stage::Unconflicted)
    {
        let slot = stages
            .entry(entry.path(state).as_ref())
            .or_insert((false, false, false));
        match entry.stage() {
            Stage::Base => slot.0 = true,
            Stage::Ours => slot.1 = true,
            Stage::Theirs => slot.2 = true,
            // Filtered above; the engine enum has no fourth arm, and reaching it
            // would mean gix added a stage rather than that this path is unmerged.
            Stage::Unconflicted => {}
        }
    }
    stages
        .into_iter()
        // A path in this map has at least one stage, so `from_stages` never answers
        // `None`; dropping the row instead of unwrapping keeps the function total if
        // that ever stops holding.
        .filter_map(|(path, (base, ours, theirs))| {
            ConflictState::from_stages(base, ours, theirs).map(|state| (path, state))
        })
        .collect()
}

/// Shared index handle (empty when the repository has no index yet, e.g. a
/// freshly initialized repository).
fn open_index(repo: &gix::Repository) -> Result<gix::worktree::Index, GitError> {
    repo.index_or_empty()
        .map_err(|err| GitError::io(format!("index: {err}")))
}

/// Blob bytes for an object id; `None` when the object is not a blob (a tree or
/// a submodule commit). An empty blob yields `Some(vec![])`.
fn read_blob_object(repo: &gix::Repository, id: &gix::oid) -> Result<Option<Vec<u8>>, GitError> {
    let object = repo
        .find_object(id)
        .map_err(|err| GitError::io(format!("blob {id}: {err}")))?;
    match object.try_into_blob() {
        Ok(blob) => Ok(Some(blob.detach().data)),
        // Directories and gitlinks carry no byte content for the diff/editor.
        Err(_) => Ok(None),
    }
}

/// Stage-0 index blob as [`BlobBytes`], sized *before* the content is fetched —
/// the diff pair's index column, mirroring [`index_blob`](`GitRead::index_blob`)'s
/// absence answers exactly (no entry, unmerged path and gitlink are all `Absent`)
/// while adding the third answer [`read_blob_object`] cannot express.
///
/// The header comes from the entry's own id (`try_header` prices the object
/// "without it being fully decoded"), so the ceiling is
/// [`BLOB_READ_LIMIT`](crate::ports::BLOB_READ_LIMIT) at the same call site the
/// commit column uses — one number, one comparison, three storage locations.
/// An index entry naming an object the odb lost is the same failed lookup
/// `read_blob_object`'s `find_object` error already reported: `Err`, never
/// `Absent`.
fn index_blob_gated(repo: &gix::Repository, path: &RepoPath) -> Result<BlobBytes, GitError> {
    let index = open_index(repo)?;
    let state: &gix::index::State = &index;
    let Some(entry) = state.entry_by_path_and_stage(
        BStr::new(path.as_str()),
        gix::index::entry::Stage::Unconflicted,
    ) else {
        return Ok(BlobBytes::Absent);
    };
    if entry.mode.is_submodule() {
        // A gitlink has no byte content of its own.
        return Ok(BlobBytes::Absent);
    }
    // The header comes from the entry's own id without loading the object
    // (`Repository::try_find_header` prices it "without fully decoding"; the
    // index stores a bare oid, so this is the repo-level twin of the tree
    // entry's `Id::try_header` used above).
    let Ok(Some(header)) = repo.try_find_header(entry.id) else {
        return Err(GitError::io(format!("index blob header {path}")));
    };
    if header.kind() != gix::objs::Kind::Blob {
        return Ok(BlobBytes::Absent);
    }
    let size = header.size();
    if !crate::ports::blob_size_allowed(size) {
        return Ok(BlobBytes::TooLarge { size });
    }
    let blob = repo
        .find_object(entry.id)
        .map_err(|err| GitError::io(format!("index blob {path}: {err}")))?
        .try_into_blob()
        .map_err(|err| GitError::io(format!("index blob {path}: {err}")))?;
    Ok(BlobBytes::Bytes(blob.detach().data))
}

/// Identity of `path` in the tree of commit `id`: object id plus mode, so a
/// deleted file (absent) and a path that turned into a directory or a submodule
/// both count as a delta. `None` when the commit, its tree or the path is
/// absent (degrade, never fail, on a damaged object).
fn tree_entry(
    repo: &gix::Repository,
    id: gix::ObjectId,
    path: &RepoPath,
) -> Result<Option<(gix::ObjectId, gix::object::tree::EntryMode)>, GitError> {
    let Ok(commit) = repo.find_commit(id) else {
        return Ok(None);
    };
    let Ok(mut tree) = commit.tree() else {
        return Ok(None);
    };
    let entry = tree
        .peel_to_entry_by_path(path.as_str())
        .map_err(|err| GitError::io(format!("tree lookup {path}: {err}")))?;
    Ok(entry.map(|entry| (entry.id().detach(), entry.mode())))
}

/// True when `path` exists in any form (file or directory). Only `NotFound` maps
/// to `false`: a permission/IO failure must not be misread as "no operation in
/// progress" (2.10.3 blocks writes on the real state).
fn marker_present(path: &Path) -> Result<bool, GitError> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(GitError::io(format!("stat {}: {err}", path.display()))),
    }
}

/// One decoded line of a git reflog file
/// (`<old> <new> <ident> <timestamp> <tz>\t<message>`).
struct ReflogRow {
    /// Object id the ref points at after this entry (`Oid::ZERO` for a removal,
    /// which is how `git stash drop` records itself).
    id: Oid,
    /// Commit time in seconds since the unix epoch.
    time: i64,
    /// Full reflog message, e.g. `commit: subject line`.
    message: String,
}

/// Parse a reflog file oldest entry first. A missing file is an empty history
/// (fresh repository, no stash ever created); unreadable files are reported.
fn read_reflog_rows(path: &Path) -> Result<Vec<ReflogRow>, GitError> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(GitError::io(format!("read {}: {err}", path.display()))),
    };
    // Reflog files are written by git without a trailing newline guarantee and
    // may carry non-UTF-8 identities; the lossy form is stable and cannot panic
    // (same policy as `native_string`).
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.lines().filter_map(parse_reflog_row).collect())
}

/// Positional parse of one reflog line: the identity may contain spaces and the
/// message may contain anything but a newline, so tokens are taken from both
/// ends (`<old>`/`<new>` in front, `<tz>`/`<timestamp>` at the back). Malformed
/// lines are skipped by the caller.
fn parse_reflog_row(line: &str) -> Option<ReflogRow> {
    let (meta, message) = line.split_once('\t')?;
    let (meta, _tz) = meta.rsplit_once(' ')?;
    let (meta, timestamp) = meta.rsplit_once(' ')?;
    let time: i64 = timestamp.parse().ok()?;
    let mut fields = meta.splitn(3, ' ');
    // The pre-image oid is validated for well-formedness only; the read models
    // expose the post-image.
    let _old = Oid::from_hex(fields.next()?).ok()?;
    let id = Oid::from_hex(fields.next()?).ok()?;
    // `<name> <email>`; required to exist so half a line is not accepted.
    let _identity = fields.next()?;
    Some(ReflogRow {
        id,
        time,
        message: message.to_string(),
    })
}

/// Reflog action word: `commit: message` / `checkout: moving from ...` yield
/// "commit"/"checkout" (and `commit (initial): ...` yields "commit"). Same
/// derivation as the CLI fallback, so both engines label a row identically; an
/// empty message reads as "update".
fn reflog_action(message: &str) -> String {
    let head = message.split(':').next().unwrap_or(message);
    match head.split_whitespace().next() {
        Some(word) => word.to_string(),
        None => "update".to_string(),
    }
}

/// Borrow a full reference name as its `&str`-like comparison form.
fn name_ref(name: &gix::refs::FullName) -> &gix::refs::FullNameRef {
    name.as_ref()
}

fn ref_category(category: Option<gix::refs::Category<'_>>) -> RefCategory {
    match category {
        Some(gix::refs::Category::LocalBranch) => RefCategory::LocalBranch,
        Some(gix::refs::Category::RemoteBranch) => RefCategory::RemoteBranch,
        Some(gix::refs::Category::Tag) => RefCategory::Tag,
        _ => RefCategory::Other,
    }
}

/// HEAD commit id, `None` for an unborn HEAD.
fn head_id(repo: &gix::Repository) -> Result<Option<Oid>, GitError> {
    match repo.head() {
        Ok(head) => match head.kind {
            gix::head::Kind::Unborn(_) => Ok(None),
            gix::head::Kind::Symbolic(reference) => match reference.target.try_id() {
                Some(target) => Ok(Some(oid_from_gix(target)?)),
                None => Ok(None),
            },
            gix::head::Kind::Detached { target, peeled } => {
                Ok(Some(oid_from_gix(&peeled.unwrap_or(target))?))
            }
        },
        Err(gix::reference::find::existing::Error::NotFound) => Ok(None),
        Err(err) => Err(GitError::io(format!("head: {err}"))),
    }
}

fn meta_from_commit(commit: &gix::Commit<'_>) -> Result<CommitMeta, GitError> {
    let author = commit.author().map_err(decode_error)?;
    let committer = commit.committer().map_err(decode_error)?;
    let decoded = commit.decode().map_err(decode_error)?;
    let (summary, body) = split_message(decoded.message);
    let mut parents = Vec::new();
    for parent in commit.parent_ids() {
        parents.push(oid_from_gix(&parent)?);
    }
    Ok(CommitMeta {
        id: oid_from_gix(&commit.id)?,
        parents,
        // Ordering key of the DAG walker is the committer time (same as
        // `git log`), which is also the display timestamp of 2.4.2.
        time: committer.time.seconds,
        summary,
        body,
        author_name: native_string(author.name),
        author_email: native_string(author.email),
        author_time: author.time.seconds,
        committer_name: native_string(committer.name),
        committer_email: native_string(committer.email),
        committer_time: committer.time.seconds,
    })
}

/// `summary` = first line, `body` = the remainder with one leading newline
/// removed; that newline is the blank separator line which
/// [`CommitMeta::full_message`] re-inserts (2.4.2).
fn split_message(message: &BStr) -> (String, String) {
    let text = native_string(message);
    let (summary_line, rest) = match text.find('\n') {
        Some(end) => (&text[..end], &text[end + 1..]),
        None => (text.as_str(), ""),
    };
    let summary = summary_line.trim_end_matches('\r').to_string();
    let rest = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
        .unwrap_or(rest);
    (summary, rest.to_string())
}

/// Blob of `path` in the tree of commit `commit`, as [`BlobBytes`] and sized
/// *before* the content is fetched. `Absent` when either the commit, its tree,
/// the path, or a blob at the path is absent (2.4.3 / diff baseline: absence is
/// not an error; a directory or gitlink entry is the same answer). An empty
/// file yields `Bytes(vec![])`.
///
/// The header-first walk is the same one [`GitRead::read_blob_at`] documents:
/// `peel_to_entry_by_path` loads only the *intermediate* trees — the leaf object
/// is never loaded — so the entry id's header reports the blob length "without
/// it being fully decoded" (`gix_odb::find::Header`), and an over-limit blob is
/// refused from the header alone. The diff lanes used to read first and classify
/// later (or not at all), which is how a 2 GiB committed file entered memory on
/// a click; now the pair's repo column carries `TooLarge` and `read_blob_at`
/// shares this exact code path, so the two lanes cannot disagree about where
/// the ceiling sits or what a lost object costs (`Err`, never `Absent`).
fn blob_at_commit(
    repo: &gix::Repository,
    path: &RepoPath,
    commit: &Oid,
) -> Result<BlobBytes, GitError> {
    let Ok(commit) = repo.find_commit(oid_to_gix(commit)) else {
        return Ok(BlobBytes::Absent);
    };
    let Ok(mut tree) = commit.tree() else {
        return Ok(BlobBytes::Absent);
    };
    let Some(entry) = tree
        .peel_to_entry_by_path(path.as_str())
        .map_err(|err| GitError::io(format!("tree lookup {path}: {err}")))?
    else {
        return Ok(BlobBytes::Absent);
    };
    // A `None` header (id present in the tree, object absent from the odb) is
    // an object the repository lost, not an absence: same rule as a failed
    // lookup in `GitRead::tree_entries`.
    let Ok(Some(header)) = entry.id().try_header() else {
        return Err(GitError::io(format!("blob header {path}")));
    };
    if header.kind() != gix::objs::Kind::Blob {
        // A directory (tree) or submodule commit has no byte content — the
        // same answer the old `try_into_blob` failure gave.
        return Ok(BlobBytes::Absent);
    }
    let size = header.size();
    if !crate::ports::blob_size_allowed(size) {
        return Ok(BlobBytes::TooLarge { size });
    }
    let blob = entry
        .object()
        .map_err(|err| GitError::io(format!("blob {path}: {err}")))?
        .try_into_blob()
        .map_err(|err| GitError::io(format!("blob {path}: {err}")))?;
    Ok(BlobBytes::Bytes(blob.detach().data))
}

/// Resolve the `<oid>^{commit}` probe of the cli lane's pre-flight to the id of
/// the commit's root tree ([`GitRead::tree_entries`]).
///
/// Every failure answers [`E_UNKNOWN_REVISION`] because that is what the cli
/// lane actually answers: its payload peels with `^{commit}`
/// ([`crate::domain::restore::PEEL_TO_COMMIT`]), and git answers `missing` for a
/// blob oid, a tree oid, a made-up oid and an exhausted tag chain alike
/// (measured, git 2.56.0.windows.2, probe `.tmp/u-gix-tree/probe1`), which
/// `parse_batch_check` maps to `UnknownCommit`. `E_INVALID_OBJECT` stays unused
/// in both lanes for the same reason: the peel leaves no observable object kind
/// other than commit-or-missing, so the cli lane's `NotACommit` arm is
/// unreachable from real oids too.
fn resolve_tree_root(repo: &gix::Repository, commit: Oid) -> Result<gix::ObjectId, GitError> {
    // A tag chain is peeled iteratively; 16 bounds the walk so a tag cycle
    // answers the same "missing" that git's own bounded peel answers with.
    let mut current = oid_to_gix(&commit);
    for _ in 0..16 {
        let Some(object) = repo
            .try_find_object(current)
            .map_err(|err| GitError::io(format!("tree_entries lookup {commit}: {err}")))?
        else {
            return Err(unknown_revision(&commit));
        };
        match object.kind {
            gix::object::Kind::Commit => {
                let commit_object = object
                    .try_into_commit()
                    .map_err(|err| GitError::io(format!("tree_entries commit {commit}: {err}")))?;
                return commit_object
                    .tree_id()
                    .map(|id| id.detach())
                    .map_err(|err| GitError::io(format!("tree_entries tree of {commit}: {err}")));
            }
            gix::object::Kind::Tag => {
                let tag = object
                    .try_into_tag()
                    .map_err(|err| GitError::io(format!("tree_entries tag {commit}: {err}")))?;
                current = tag.target_id().map(|id| id.detach()).map_err(|err| {
                    GitError::io(format!("tree_entries tag target {commit}: {err}"))
                })?;
            }
            // Measured: `<blob-oid>^{commit}` and `<tree-oid>^{commit}` print an
            // error to stderr but answer `missing` on stdout, so the cli lane
            // reports them as an unknown revision, not as an invalid object.
            _ => return Err(unknown_revision(&commit)),
        }
    }
    Err(unknown_revision(&commit))
}

/// The cli lane's answer for a revision the probe could not peel to a commit
/// (ports/mod.rs contract: `revision.unknown`, with context but never raw
/// engine text as user-facing copy).
fn unknown_revision(commit: &Oid) -> GitError {
    GitError::new(E_UNKNOWN_REVISION, "revision.unknown").with_context(format!(
        "tree_entries: {commit} does not resolve to a commit"
    ))
}

/// One decoded directory: entry name bytes to (mode, target id). Cached per
/// tree id for the whole [`GitRead::tree_entries`] batch — a batch can name
/// tens of thousands of paths sharing a few hundred directories, and the whole
/// point of this lane is one object read per directory touched, never per path.
type DirEntries = HashMap<Vec<u8>, (gix::objs::tree::EntryMode, gix::ObjectId)>;

/// [`DirEntries`] for `tree`, decoded once and memoized in `dirs`.
///
/// A missing tree object decodes to an empty directory rather than an error:
/// measured, `cat-file --batch-check` answers `missing` for every name under a
/// dangling tree entry (probe `.tmp/u-gix-tree/corrupt`, `dir` and `dir/x`), so
/// "unreadable directory" is an *absent* answer, not a failed lookup.
fn tree_dir<'a>(
    repo: &gix::Repository,
    dirs: &'a mut HashMap<gix::ObjectId, DirEntries>,
    tree: gix::ObjectId,
) -> Result<&'a DirEntries, GitError> {
    if let std::collections::hash_map::Entry::Vacant(e) = dirs.entry(tree) {
        let loaded = match repo
            .try_find_object(tree)
            .map_err(|err| GitError::io(format!("tree_entries dir {tree}: {err}")))?
        {
            None => DirEntries::new(),
            Some(object) => {
                let tree_obj = object.try_into_tree().map_err(|err| {
                    GitError::io(format!("tree_entries entry {} is not a tree: {err}", tree))
                })?;
                let decoded = tree_obj
                    .decode()
                    .map_err(|err| GitError::io(format!("tree_entries decode {tree}: {err}")))?;
                // A tree object naming the same entry twice cannot happen
                // (git refuses to write one), so insertion order is moot.
                let mut entries = DirEntries::with_capacity(decoded.entries.len());
                for entry in decoded.entries {
                    entries.insert(
                        // `BStr` implements several `AsRef<T>`, so call
                        // `to_vec` through its `Deref<Target = [u8]>` instead.
                        entry.filename.to_vec(),
                        (entry.mode, gix::ObjectId::from(entry.oid)),
                    );
                }
                entries
            }
        };
        e.insert(loaded);
    }
    Ok(dirs.get(&tree).expect("just inserted"))
}

/// Can the object database still hand out a header for `id`?
///
/// Deliberately not [`gix::Repository::has_object`]: that asks only whether the
/// loose file exists (gix-odb loose `contains` is `path.is_file()`), so a
/// corrupt loose object passes while git can not read it. Measured on git
/// 2.56.0.windows.2 (probe `.tmp/u2-gix/corrupt2`, payload built with python
/// to keep the NUL framing clean): with a corrupt *blob*, `cat-file
/// --batch-check` answers `<oid>:a.txt missing` with rc 0 — a corrupt terminal
/// object is an *absent* answer for the cli lane, and a corrupt *tree* names
/// itself `missing` the same way. Reading the header (which inflates it) is the
/// check that reproduces those answers here; the empty tree stays "exists"
/// because `try_find_header` synthesizes it, as `try_find_object` does.
fn object_readable(repo: &gix::Repository, id: gix::ObjectId) -> bool {
    matches!(repo.try_find_header(id), Ok(Some(_)))
}

/// Answer `<commit>:<path>` for one path, walking component by component from
/// `root` through the cached [`DirEntries`].
///
/// The rules were measured against `cat-file --batch-check` on git
/// 2.56.0.windows.2 (probes `.tmp/u-gix-tree/probe1` and
/// `.tmp/u-gix-tree/corrupt`), not read out of a model:
///
/// * A raw name starting with `./` flips git into its *relative* mode, where
///   exactly one leading `./` is stripped and `.` / empty components resolve to
///   the current tree, while `..` walks back up it. Without that prefix every
///   component is a literal entry name — `d/./b`, `d//b` and `d/.` are *missing*
///   there (measured). [`RepoPath`] trims edge slashes in both constructors, so
///   the trailing-slash spellings git spells as folders (`d/`, measured folder)
///   never reach this port; `..` components are rejected by [`RepoPath::new`],
///   so the whole relative-mode `..` machinery (including git's fatal "outside
///   repository", which kills the cli lane's *entire batch* as `E_GIT_FAILED`)
///   is only reachable through [`RepoPath::from_git_output`] — it is emulated
///   to the measured answers wherever git is merely "missing", and clamped at
///   the root where git is fatal (the fatal case can not be matched without a
///   subprocess killing the batch, and no reachable caller produces it).
/// * A terminal gitlink (mode `commit`) answers Submodule *without* checking
///   that the commit object exists (measured both directions across repos);
///   any other terminal object must exist to be reported (`blob`/`tree`/
///   symlink entries pointing at dangling oids answer `missing`), so the
///   existence check runs before the kind split for everything but gitlinks.
/// * Any entry — blob, executable, symlink (120000) — that is not a tree and
///   not a gitlink answers File. The domain type deliberately has no
///   Symlink arm (restore.rs): the 「取得此版本」 gate asks "is there file
///   content to fetch", and a symlink blob is exactly that.
fn lookup_tree_entry(
    repo: &gix::Repository,
    dirs: &mut HashMap<gix::ObjectId, DirEntries>,
    root: gix::ObjectId,
    path: &RepoPath,
) -> Result<TreeEntry, GitError> {
    let raw = path.as_str();
    // Exactly one leading `./` (measured: `././x` resolves `d`-relative again —
    // one `./` is stripped and the second `.` reads as a `.` component, which
    // relative mode already resolves to the current tree, so stripping once and
    // re-detecting dots component-wise lands on the same answers).
    let (relative, body) = match raw.strip_prefix("./") {
        Some(rest) => (true, rest),
        None => (false, raw),
    };
    // The stack of trees the walk is inside; `ended` records a terminal non-tree
    // entry (blobs and gitlinks stop the walk), `failed` a component that did
    // not resolve (git keeps one of those recoverable, see the `..` arm), and
    // `lost` a position the walk can never read again.
    let mut stack: Vec<gix::ObjectId> = vec![root];
    let mut ended: Option<(gix::objs::tree::EntryMode, gix::ObjectId)> = None;
    let mut failed = false;
    let mut lost = false;
    for component in body.split('/') {
        if relative && (component.is_empty() || component == ".") {
            // A `.`/empty component resolves to the current tree — but only
            // from a live tree position: `./a.txt/.` is missing because a blob
            // has no `.` (measured), and under an already-failed component the
            // lookup fails a second time, which git never recovers from.
            if ended.is_some() || failed {
                lost = true;
            }
            continue;
        }
        if relative && component == ".." {
            // Only reachable via RepoPath::from_git_output (new rejects `..`).
            // Measured: after a blob `..` names the blob's directory
            // (`./a.txt/..` → root, `./d/b/..` → d); after a single failed
            // component it recovers in place (`./zz/..` → root, `./d/zz/..`
            // → d, because the failed component never pushed); from a plain
            // directory it pops (`./sub/..` → root). After two failed
            // components git gives up (`./zz/x/..` → missing) and at the root
            // above it git is fatal (`./..`, batch-killing) — best effort:
            // stay lost, clamp at root.
            if lost {
                // terminal, nothing below a lost position
            } else if ended.is_some() {
                ended = None;
            } else if failed {
                failed = false;
            } else if stack.len() > 1 {
                stack.pop();
            }
            continue;
        }
        if lost || failed || ended.is_some() {
            // A component under a lost position, under a failed lookup or
            // under a blob: nothing lives there (measured `./a.txt/x`,
            // `./zz/x/..` — the second failure is what makes it permanent).
            lost = true;
            continue;
        }
        let current = *stack.last().expect("stack never empty");
        let found = tree_dir(repo, dirs, current)?
            .get(component.as_bytes())
            .copied();
        match found {
            None => failed = true,
            Some((mode, oid)) => {
                if mode.is_tree() {
                    stack.push(oid);
                } else {
                    ended = Some((mode, oid));
                }
            }
        }
    }
    if lost || failed {
        // A trailing unresolved component answers missing (measured `./d/zz`,
        // `:sub/../d`).
        return Ok(TreeEntry::Absent);
    }
    if let Some((mode, oid)) = ended {
        if mode.is_commit() {
            // Submodule, no existence check (measured: a gitlink whose commit
            // object is absent in the superproject still answers `submodule`).
            return Ok(TreeEntry::Submodule);
        }
        if !object_readable(repo, oid) {
            return Ok(TreeEntry::Absent);
        }
        // blob, executable blob, symlink — all "has file content to fetch".
        return Ok(TreeEntry::File);
    }
    let current = *stack.last().expect("stack never empty");
    if object_readable(repo, current) {
        Ok(TreeEntry::Folder)
    } else {
        // A dangling tree entry answers missing even as a terminal (measured,
        // probe `.tmp/u-gix-tree/corrupt`).
        Ok(TreeEntry::Absent)
    }
}

/// Worktree content of `path` as [`BlobBytes`]: only regular files count, symlink
/// and directories are reported as absent (2.3 renders file diffs), and a file
/// past [`WORKTREE_READ_LIMIT`](crate::ports::WORKTREE_READ_LIMIT) answers
/// `TooLarge` rather than entering memory.
///
/// Delegates the whole filesystem step to [`crate::adapters::fsread::read_one_gated`]
/// so the path-traversal guard stays in one place (2.13.2): this lane used to join
/// `work_dir` and the repository-relative path directly, which let a path carrying `..`
/// — reachable from an index the user did not author — read a file outside the work
/// tree. The other two lanes already refused it, so the guard's answer differed by
/// engine, which is the failure mode 4.12.2's shared reader exists to prevent.
///
/// The bare-repository case stays `Ok(Absent)` here rather than an error like
/// [`GitRead::worktree_bytes`]: this feeds a diff, where "there is no worktree side" is
/// the honest content answer, whereas the gate must not be told "nothing to convert".
fn read_worktree_file(repo: &gix::Repository, path: &RepoPath) -> Result<BlobBytes, GitError> {
    let Some(work_dir) = repo.work_dir() else {
        // A bare repository has no worktree side.
        return Ok(BlobBytes::Absent);
    };
    crate::adapters::fsread::read_one_gated(work_dir, path)
}

fn oid_to_gix(oid: &Oid) -> gix::ObjectId {
    gix::ObjectId::from(*oid.as_bytes())
}

fn oid_from_gix(id: &gix::oid) -> Result<Oid, GitError> {
    Oid::from_slice(id.as_bytes()).map_err(|err| GitError::io(format!("object id: {err}")))
}

/// Answer [`GitRead::commits_touch_paths`] for one commit.
///
/// Any deviation from the diff (missing or undecodable commit, unreadable tree, an
/// entry path that is not valid UTF-8) answers [`PathTouch::Unknown`] rather than
/// `No` or an error: one unreachable object must not fail a whole page, and a
/// "no" the engine only failed to prove would silently drop a row (D32).
fn commit_touches_paths(repo: &gix::Repository, id: Oid, paths: &[RepoPath]) -> PathTouch {
    let Ok(commit) = repo.find_commit(oid_to_gix(&id)) else {
        return PathTouch::Unknown;
    };
    let Ok(commit_tree) = commit.tree() else {
        return PathTouch::Unknown;
    };
    let parent_tree = match commit.parent_ids().next() {
        Some(parent) => match repo.find_commit(parent) {
            Ok(parent) => match parent.tree() {
                Ok(tree) => tree,
                Err(_) => return PathTouch::Unknown,
            },
            // Same degrade as [`GitRead::commit_detail`]: a corrupt parent compares
            // against the empty tree, so the whole tree is candidate changes.
            Err(_) => repo.empty_tree(),
        },
        None => repo.empty_tree(),
    };
    let mut platform = match parent_tree.changes() {
        Ok(platform) => platform,
        Err(_) => return PathTouch::Unknown,
    };
    // `location` is only the repository-relative path when the platform tracks
    // it; without this the prefix comparison would see bare file names.
    platform.track_path();
    // Rewrite tracking is pinned OFF rather than merely left alone, and the
    // difference matters: `Tree::changes()` seeds this from the repository's
    // `diff.renames`, so leaving it untouched let a user who sets
    // `diff.renames=true` turn this probe into a pairing probe while the CLI
    // lane pins `--no-renames` (see `commits_touch_paths` for that derivation).
    // A paired rename collapses to the destination only, so a filter on the old
    // spelling would drop the commit on one engine and keep it on the other —
    // exactly the engine-dependent answer 4.12.2 forbids. Unpaired, both
    // spellings appear as separate entries and either matches, which is the
    // answer both engines now give regardless of config.
    platform.track_rewrites(None);
    let mut found = false;
    let mut undecodable = false;
    let outcome = platform.for_each_to_obtain_tree(
        &commit_tree,
        |change| -> Result<gix::object::tree::diff::Action, GitError> {
            // Directories are walked into, never treated as a row: the entries
            // below a directory are what a prefix filter is about.
            let is_tree = match change.event {
                gix::object::tree::diff::change::Event::Addition { entry_mode, .. } => {
                    entry_mode.is_tree()
                }
                gix::object::tree::diff::change::Event::Deletion { entry_mode, .. } => {
                    entry_mode.is_tree()
                }
                gix::object::tree::diff::change::Event::Modification {
                    previous_entry_mode,
                    entry_mode,
                    ..
                } => previous_entry_mode.is_tree() || entry_mode.is_tree(),
                // Unreachable with rewrite tracking off; skipped either way.
                gix::object::tree::diff::change::Event::Rewrite { .. } => true,
            };
            if is_tree {
                return Ok(gix::object::tree::diff::Action::Continue);
            }
            match path_from_bytes(change.location) {
                Ok(file) => {
                    if paths.iter().any(|path| file.starts_with_path(path)) {
                        found = true;
                        // Stop the walk: once a path matches, no later entry can
                        // turn the answer back into "no".
                        return Ok(gix::object::tree::diff::Action::Cancel);
                    }
                }
                // Non-UTF-8 path: this engine cannot tell. Stop the walk — the
                // remaining entries cannot turn "cannot tell" back into "no".
                Err(_) => {
                    undecodable = true;
                    return Ok(gix::object::tree::diff::Action::Cancel);
                }
            }
            Ok(gix::object::tree::diff::Action::Continue)
        },
    );
    // `Action::Cancel` comes back as `Error::Diff(Cancelled)`, so the flags set
    // inside the walk carry the answer; the result only separates a walk we
    // stopped on purpose from one the engine failed on. The callback itself never
    // returns an error, so an error with neither flag set is the engine's own and
    // degrades to "cannot tell".
    if undecodable {
        PathTouch::Unknown
    } else if found {
        PathTouch::Yes
    } else {
        match outcome {
            Ok(_) => PathTouch::No,
            Err(_) => PathTouch::Unknown,
        }
    }
}

/// True when `core.safecrlf` resolves to the strict (round-trip failure)
/// setting, the one gix turns into a worktree-status error. `warn`, `false` and
/// an absent key are not fatal for a read-only status and are left untouched.
fn safecrlf_would_fail_status(repo: &gix::Repository) -> bool {
    use gix::config::tree::Core;
    let Some(value) = repo.config_snapshot().string("core.safecrlf") else {
        return false;
    };
    matches!(
        Core::SAFE_CRLF.try_into_safecrlf(value),
        Ok(gix::filter::plumbing::pipeline::CrlfRoundTripCheck::Fail)
    )
}

/// An in-memory copy of `state` whose paths have been replaced by their lossy
/// (U+FFFD) UTF-8 form, for gix-status versions whose path conversion panics on
/// non-UTF-8 index bytes. Returns `None` when every path is valid UTF-8, so an
/// ordinary repository keeps the untouched state and report.
///
/// Entry `stat`/`id`/`flags`/`mode` are preserved; nothing is written back to the
/// index file. A rewritten path does not exist on disk, so the status row for it
/// is the honest "deleted from the worktree" one, shown with the lossy name.
fn lossy_status_state(state: &gix::index::State) -> Option<gix::index::State> {
    let lossy_paths: Vec<Vec<u8>> = state
        .entries()
        .iter()
        .map(|entry| entry.path(state).to_vec())
        .filter(|path| std::str::from_utf8(path).is_err())
        .map(|path| native_string(BStr::new(&path)).into_bytes())
        .collect();
    if lossy_paths.is_empty() {
        return None;
    }
    let mut lossy = gix::index::State::new(state.object_hash());
    lossy.set_timestamp(state.timestamp());
    let mut lossy_paths = lossy_paths.into_iter();
    for entry in state.entries() {
        let path: &[u8] = entry.path(state).as_ref();
        let rendered = if std::str::from_utf8(path).is_ok() {
            path.to_vec()
        } else {
            lossy_paths
                .next()
                .expect("one lossy path per non-UTF-8 entry")
        };
        lossy.dangerously_push_entry(
            entry.stat,
            entry.id,
            entry.flags,
            entry.mode,
            BStr::new(&rendered),
        );
    }
    lossy.sort_entries();
    Some(lossy)
}

/// Decode a path the status lane reports. When the worker ran on the lossy state
/// the path is already valid UTF-8 (U+FFFD); otherwise keep the strict check so
/// invalid paths elsewhere still surface as errors.
fn status_path_from_bytes(bytes: &[u8], lossy_allowed: bool) -> Result<RepoPath, GitError> {
    if lossy_allowed {
        return Ok(RepoPath::from_git_output(native_string(BStr::new(bytes))));
    }
    path_from_bytes(bytes)
}

fn path_from_bytes(bytes: &[u8]) -> Result<RepoPath, GitError> {
    let text = std::str::from_utf8(bytes).map_err(|err| {
        GitError::invalid_path(format!(
            "{MSG_PATH_CONTEXT}: {}: {err}",
            String::from_utf8_lossy(bytes)
        ))
    })?;
    Ok(RepoPath::from_git_output(text))
}

fn decode_error(err: gix::objs::decode::Error) -> GitError {
    GitError::io(format!("commit decode: {err}"))
}

/// Engine strings are stored as `String`; non-UTF-8 bytes are replaced (the
/// lossy form is still stable and never panics).
fn native_string(value: &BStr) -> String {
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::state::GitOpState;
    use std::path::PathBuf;
    use std::process::{Command, Output};

    /// Local, host-independent fixture repository. Every git invocation runs
    /// with `GIT_CONFIG_NOSYSTEM`/`GIT_CONFIG_GLOBAL` neutralized so the machine
    /// of the developer can not influence the assertions.
    struct Fixture {
        dir: tempfile::TempDir,
        date: std::cell::Cell<i64>,
    }

    impl Fixture {
        fn new() -> Self {
            let fixture = Self {
                dir: tempfile::tempdir().expect("temp dir"),
                date: std::cell::Cell::new(1_600_000_000),
            };
            fixture.git(&["init", "-q", "-b", "main"]);
            fixture.git(&["config", "user.name", "Test User"]);
            fixture.git(&["config", "user.email", "test@example.com"]);
            fixture.git(&["config", "commit.gpgsign", "false"]);
            fixture.git(&["config", "tag.gpgsign", "false"]);
            fixture
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }

        fn open(&self) -> GixRepo {
            GixRepo::open(self.path()).expect("open fixture")
        }

        fn git(&self, args: &[&str]) -> String {
            let output = self.try_git(args);
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).into_owned()
        }

        fn try_git(&self, args: &[&str]) -> Output {
            let date = format!("@{} +0000", self.date.get());
            Command::new("git")
                .args(args)
                .current_dir(self.path())
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", self.host_config())
                .env("GIT_AUTHOR_DATE", &date)
                .env("GIT_COMMITTER_DATE", &date)
                // Host identity must not leak in, and a missing HOME must not
                // break the fixture.
                .env_remove("GIT_AUTHOR_NAME")
                .env_remove("GIT_AUTHOR_EMAIL")
                .env_remove("GIT_COMMITTER_NAME")
                .env_remove("GIT_COMMITTER_EMAIL")
                .output()
                .expect("run git")
        }

        fn host_config(&self) -> PathBuf {
            // Deliberately non-existent: an empty global configuration.
            self.path().join("host-gitconfig")
        }

        fn write(&self, relative: &str, content: &str) {
            let target = self.path().join(relative);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).expect("create dir");
            }
            std::fs::write(target, content).expect("write file");
        }

        fn remove(&self, relative: &str) {
            std::fs::remove_file(self.path().join(relative)).expect("remove file");
        }

        /// Commit everything with `message` and return the new commit id.
        fn commit(&self, message: &str) -> Oid {
            self.date.set(self.date.get() + 60);
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
            self.rev("HEAD")
        }

        fn rev(&self, spec: &str) -> Oid {
            Oid::from_hex(self.git(&["rev-parse", spec]).trim()).expect("valid oid")
        }
    }

    fn kinds(changes: &[Change]) -> Vec<(&str, ChangeKind, Stage)> {
        changes
            .iter()
            .map(|change| (change.path.as_str(), change.kind, change.stage))
            .collect()
    }

    #[test]
    fn open_rejects_non_repository() {
        let dir = tempfile::tempdir().expect("temp dir");
        let err = GixRepo::open(dir.path()).expect_err("not a repository");
        assert_eq!(err.code, "E_NOT_A_REPOSITORY");
        assert_eq!(err.message_key, "error.not_a_repository");
    }

    #[test]
    fn unborn_repository_has_no_head_or_refs() {
        let fixture = Fixture::new();
        let repo = fixture.open();
        assert_eq!(repo.head().expect("head"), None);
        assert!(repo.refs().expect("refs").is_empty());
        assert!(repo.log(None, 10).expect("log").is_empty());
        assert!(repo.status().expect("status").is_empty());
    }

    /// `is_shallow` must separate a shallow clone (`.git/shallow` present and
    /// non-empty) from a full repository, because the UI history surfaces read
    /// this flag as "the ancestry you see is truncated on purpose". The clone
    /// uses `--no-local`: a plain local-path clone silently ignores `--depth`
    /// (hardlink transport), which would leave the copy non-shallow and test
    /// nothing. The target is a separate temp dir so the clone never lives
    /// inside the source worktree, and `Fixture::try_git` keeps the host's git
    /// configuration out of the equation.
    #[test]
    fn is_shallow_distinguishes_shallow_clone_from_full_repository() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit("first");
        // A second commit *after* the first: `--depth 1` must then fetch only
        // the tip and write a non-empty `.git/shallow`, which needs history to
        // cut. One commit in the source would clone everything and stay
        // non-shallow, asserting nothing.
        fixture.write("b.txt", "two\n");
        fixture.commit("second");
        let full = fixture.open();
        assert!(!full.is_shallow().expect("full repository answers"));

        let clone_dir = tempfile::tempdir().expect("clone dir");
        let target = clone_dir.path().join("shallow");
        let source = fixture.path().to_string_lossy().replace('\\', "/");
        let target_text = target.to_string_lossy().replace('\\', "/");
        let output = fixture.try_git(&[
            "clone",
            "-q",
            "--depth",
            "1",
            "--no-local",
            &source,
            &target_text,
        ]);
        assert!(
            output.status.success(),
            "shallow clone failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let shallow = GixRepo::open(&target).expect("open shallow clone");
        assert!(shallow.is_shallow().expect("shallow clone answers"));
    }

    #[test]
    fn head_reports_branch_then_detached() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let commit = fixture.commit("first");
        let repo = fixture.open();

        let head = repo.head().expect("head").expect("born head");
        assert_eq!(head.id, commit);
        assert_eq!(head.branch.as_deref(), Some("main"));
        assert!(!head.detached);

        fixture.git(&["checkout", "-q", "--detach", &commit.to_hex()]);
        let repo = fixture.open();
        let head = repo.head().expect("head").expect("detached head");
        assert_eq!(head.id, commit);
        assert_eq!(head.branch, None);
        assert!(head.detached);
    }

    #[test]
    fn refs_are_classified_and_annotated_tags_peeled() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let commit = fixture.commit("first");
        fixture.git(&["branch", "feature"]);
        fixture.git(&["update-ref", "refs/remotes/origin/main", &commit.to_hex()]);
        fixture.git(&["tag", "-a", "v1", "-m", "annotated"]);
        let blob = fixture.rev("HEAD:a.txt");
        fixture.git(&["tag", "-a", "blobtag", "-m", "blob", &blob.to_hex()]);

        let refs = fixture.open().refs().expect("refs");
        let names: Vec<&str> = refs.iter().map(|info| info.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "refs/heads/feature",
                "refs/heads/main",
                "refs/remotes/origin/main",
                "refs/tags/blobtag",
                "refs/tags/v1",
            ],
            "refs are sorted by name"
        );
        let by_name = |name: &str| {
            refs.iter()
                .find(|info| info.name == name)
                .cloned()
                .expect("ref present")
        };
        assert_eq!(
            by_name("refs/heads/main").category,
            RefCategory::LocalBranch
        );
        assert_eq!(
            by_name("refs/remotes/origin/main").category,
            RefCategory::RemoteBranch
        );
        assert_eq!(by_name("refs/tags/v1").category, RefCategory::Tag);
        // Annotated tags resolve to the commit they point at ...
        assert_eq!(by_name("refs/tags/v1").target, commit);
        // ... or to the object id when it is not a commit.
        assert_eq!(by_name("refs/tags/blobtag").target, blob);
    }

    #[test]
    fn status_reports_unstaged_worktree_state() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.write("gone.txt", "bye\n");
        fixture.commit("first");

        fixture.write("a.txt", "one changed\n");
        fixture.remove("gone.txt");
        fixture.write("new.txt", "untracked\n");
        fixture.write("intent.txt", "intent\n");
        fixture.git(&["add", "-N", "intent.txt"]);

        let changes = fixture.open().status().expect("status");
        assert_eq!(
            kinds(&changes),
            vec![
                ("a.txt", ChangeKind::Modified, Stage::Unstaged),
                ("gone.txt", ChangeKind::Deleted, Stage::Unstaged),
                ("intent.txt", ChangeKind::Added, Stage::Unstaged),
                ("new.txt", ChangeKind::Untracked, Stage::Unstaged),
            ]
        );
        assert!(changes.iter().all(|change| change.stage == Stage::Unstaged));
    }

    #[test]
    fn status_reports_one_conflict_per_path_after_failed_merge() {
        let fixture = Fixture::new();
        fixture.write("f.txt", "base\n");
        fixture.commit("base");
        fixture.git(&["checkout", "-q", "-b", "other"]);
        fixture.write("f.txt", "other\n");
        fixture.commit("other side");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("f.txt", "main\n");
        fixture.commit("main side");
        let merge = fixture.try_git(&["merge", "other"]);
        assert!(!merge.status.success(), "merge must conflict");

        let changes = fixture.open().status().expect("status");
        let conflicts: Vec<&Change> = changes
            .iter()
            .filter(|change| change.kind == ChangeKind::Conflict)
            .collect();
        assert_eq!(
            conflicts.len(),
            1,
            "one row per conflicted path: {changes:?}"
        );
        assert_eq!(conflicts[0].path.as_str(), "f.txt");
        assert_eq!(conflicts[0].stage, Stage::Unstaged);
    }

    #[test]
    fn commit_meta_splits_summary_and_body() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let first = fixture.commit("first");
        fixture.write("a.txt", "two\n");
        fixture.date.set(fixture.date.get() + 60);
        fixture.git(&["add", "-A"]);
        fixture.git(&["commit", "-q", "-m", "subject line", "-m", "body line"]);
        let second = fixture.rev("HEAD");

        let repo = fixture.open();
        let meta = repo.commit_meta(second).expect("meta").expect("present");
        assert_eq!(meta.id, second);
        assert_eq!(meta.parents, vec![first]);
        assert_eq!(meta.summary, "subject line");
        assert_eq!(meta.body, "body line\n");
        assert_eq!(meta.author_name, "Test User");
        assert_eq!(meta.author_email, "test@example.com");
        assert_eq!(meta.committer_email, "test@example.com");
        assert_eq!(meta.author_time, meta.committer_time);
        assert_eq!(meta.time, meta.committer_time);
        assert_eq!(meta.full_message(), "subject line\n\nbody line");

        // Missing objects degrade to `None` (DAG walker contract).
        assert_eq!(
            repo.commit_meta(Oid::from_bytes([0x11; 20])).expect("meta"),
            None
        );
    }

    #[test]
    fn log_follows_first_parent_newest_first() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let first = fixture.commit("first");
        fixture.write("a.txt", "two\n");
        let second = fixture.commit("second");
        fixture.write("a.txt", "three\n");
        let third = fixture.commit("third");

        let repo = fixture.open();
        let all: Vec<Oid> = repo
            .log(None, 10)
            .expect("log")
            .into_iter()
            .map(|meta| meta.id)
            .collect();
        assert_eq!(all, vec![third, second, first]);
        assert_eq!(repo.log(Some(second), 1).expect("log")[0].id, second);
        assert!(repo.log(Some(second), 0).expect("log").is_empty());

        // A merge sides branch must not appear: `log` is the linear lane.
        fixture.git(&["checkout", "-q", "-b", "side", &first.to_hex()]);
        fixture.write("side.txt", "side\n");
        let side = fixture.commit("side commit");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.git(&["merge", "-q", "--no-ff", "-m", "merge side", "side"]);
        let merge = fixture.rev("HEAD");
        let linear: Vec<Oid> = fixture
            .open()
            .log(None, 10)
            .expect("log")
            .into_iter()
            .map(|meta| meta.id)
            .collect();
        assert_eq!(linear, vec![merge, third, second, first]);
        assert!(!linear.contains(&side));
    }

    #[test]
    fn diff_content_compares_commit_and_worktree() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.write("gone.txt", "bye\n");
        let first = fixture.commit("first");
        fixture.write("a.txt", "three\n");
        let second = fixture.commit("second");

        fixture.write("a.txt", "two\n");
        fixture.remove("gone.txt");
        fixture.write("u.txt", "untracked\n");
        let repo = fixture.open();
        let path = |value: &str| RepoPath::new(value).expect("path");

        let modified = repo.diff_content(&path("a.txt"), None, None).expect("diff");
        assert_eq!(modified.base.as_bytes(), Some(&b"three\n"[..]));
        assert_eq!(modified.worktree.as_bytes(), Some(&b"two\n"[..]));

        let deleted = repo
            .diff_content(&path("gone.txt"), None, None)
            .expect("diff");
        assert_eq!(deleted.base.as_bytes(), Some(&b"bye\n"[..]));
        assert_eq!(deleted.worktree, BlobBytes::Absent);

        let untracked = repo.diff_content(&path("u.txt"), None, None).expect("diff");
        assert_eq!(untracked.base, BlobBytes::Absent);
        assert_eq!(untracked.worktree.as_bytes(), Some(&b"untracked\n"[..]));

        let between = repo
            .diff_content(&path("a.txt"), Some(first), Some(second))
            .expect("diff");
        assert_eq!(between.base.as_bytes(), Some(&b"one\n"[..]));
        assert_eq!(between.worktree.as_bytes(), Some(&b"three\n"[..]));
    }

    #[test]
    fn read_blob_at_handles_absent_and_empty() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.write("empty.txt", "");
        fixture.write("sub/b.txt", "nested\n");
        let commit = fixture.commit("first");
        let repo = fixture.open();
        let path = |value: &str| RepoPath::new(value).expect("path");

        assert_eq!(
            repo.read_blob_at(&path("a.txt"), commit).expect("blob"),
            BlobBytes::Bytes(b"one\n".to_vec())
        );
        // The empty file is `Bytes(vec![])`, not `Absent` — the fold this type
        // exists to prevent (D60 ④).
        assert_eq!(
            repo.read_blob_at(&path("empty.txt"), commit).expect("blob"),
            BlobBytes::Bytes(Vec::new())
        );
        assert_eq!(
            repo.read_blob_at(&path("missing.txt"), commit)
                .expect("blob"),
            BlobBytes::Absent
        );
        // A directory asked for as a blob is absence, not content and not error —
        // the arm the header check now settles before loading any object.
        assert_eq!(
            repo.read_blob_at(&path("sub"), commit).expect("blob"),
            BlobBytes::Absent
        );
    }

    #[test]
    fn upstream_is_none_until_configured() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit("first");
        let repo = fixture.open();
        assert_eq!(repo.upstream_of_branch("main").expect("upstream"), None);

        fixture.git(&["config", "branch.main.remote", "origin"]);
        fixture.git(&["config", "branch.main.merge", "refs/heads/main"]);
        let upstream = fixture
            .open()
            .upstream_of_branch("main")
            .expect("upstream")
            .expect("configured");
        assert_eq!(
            upstream,
            Upstream {
                remote: "origin".to_string(),
                branch: "main".to_string(),
                // Configured merge ref mapped to the remote-tracking ref used by
                // the branch tree for divergence badges.
                remote_ref: "refs/remotes/origin/main".to_string(),
            }
        );
    }

    #[test]
    fn divergence_counts_ahead_and_behind() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let base = fixture.commit("base");
        fixture.git(&["checkout", "-q", "-b", "side"]);
        fixture.write("side.txt", "side\n");
        let side = fixture.commit("side");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("main.txt", "main\n");
        let main = fixture.commit("main");

        let repo = fixture.open();
        assert_eq!(
            repo.divergence_of(main, side).expect("divergence"),
            Divergence {
                ahead: 1,
                behind: 1
            }
        );
        assert_eq!(
            repo.divergence_of(main, base).expect("divergence"),
            Divergence {
                ahead: 1,
                behind: 0
            }
        );
        assert_eq!(
            repo.divergence_of(base, main).expect("divergence"),
            Divergence {
                ahead: 0,
                behind: 1
            }
        );
        assert_eq!(
            repo.divergence_of(main, main).expect("divergence"),
            Divergence::default()
        );
    }

    #[test]
    fn commit_detail_root_commit_compares_against_empty_tree() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.write("dir/b.txt", "two\n");
        fixture.date.set(fixture.date.get() + 60);
        fixture.git(&["add", "-A"]);
        fixture.git(&["commit", "-q", "-m", "root subject", "-m", "root body"]);
        let root = fixture.rev("HEAD");

        let detail = fixture.open().commit_detail(root).expect("detail");
        assert_eq!(detail.id, root);
        assert!(detail.parents.is_empty());
        assert!(detail.tree.is_some());
        assert_eq!(detail.message, "root subject\n\nroot body");
        assert_eq!(
            detail
                .changed_files
                .iter()
                .map(|file| (file.path.as_str(), file.kind))
                .collect::<Vec<_>>(),
            vec![
                ("a.txt", ChangeKind::Added),
                ("dir/b.txt", ChangeKind::Added),
            ]
        );
    }

    #[test]
    fn commit_detail_merge_shows_first_parent_changes_only() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.write("m.txt", "main\n");
        fixture.commit("main base");
        fixture.git(&["checkout", "-q", "-b", "side"]);
        fixture.write("s.txt", "side\n");
        fixture.commit("side adds s.txt");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.git(&["merge", "-q", "--no-ff", "-m", "merge side", "side"]);
        let merge = fixture.rev("HEAD");

        let detail = fixture.open().commit_detail(merge).expect("detail");
        assert_eq!(detail.parents.len(), 2);
        assert_eq!(
            detail
                .changed_files
                .iter()
                .map(|file| (file.path.as_str(), file.kind))
                .collect::<Vec<_>>(),
            vec![("s.txt", ChangeKind::Added)]
        );
    }

    /// Rename pairing must agree with the CLI lane, which asks git for a bare
    /// `-M`. The threshold is the whole point of the test: `Rewrites::default()`
    /// pins 50 % and no copy tracking, so a repo config that turns renames off
    /// (`diff.renames=false`) cannot make this engine answer "two rows" where the
    /// other answers "one rename".
    #[test]
    fn commit_detail_pairs_renames_and_reports_source() {
        let fixture = Fixture::new();
        fixture.write("orig.txt", "one\ntwo\nthree\n");
        fixture.commit("base");
        fixture.git(&["config", "diff.renames", "false"]);
        fixture.git(&["mv", "orig.txt", "moved.txt"]);
        fixture.commit("rename it");
        let renamed = fixture.rev("HEAD");

        let detail = fixture.open().commit_detail(renamed).expect("detail");
        assert_eq!(
            detail
                .changed_files
                .iter()
                .map(|file| (
                    file.path.as_str(),
                    file.kind,
                    file.old_path.as_ref().map(|p| p.as_str())
                ))
                .collect::<Vec<_>>(),
            vec![("moved.txt", ChangeKind::Renamed, Some("orig.txt"))]
        );
    }

    #[test]
    fn operation_flags_report_idle_then_failed_merge() {
        let fixture = Fixture::new();
        fixture.write("f.txt", "base\n");
        fixture.commit("base");
        assert_eq!(
            fixture.open().operation_flags().expect("flags"),
            GitOpFlags::default(),
            "clean repository is idle"
        );

        fixture.git(&["checkout", "-q", "-b", "other"]);
        fixture.write("f.txt", "other\n");
        fixture.commit("other side");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("f.txt", "main\n");
        fixture.commit("main side");
        let merge = fixture.try_git(&["merge", "other"]);
        assert!(!merge.status.success(), "merge must conflict");

        let flags = fixture.open().operation_flags().expect("flags");
        assert_eq!(
            flags,
            GitOpFlags {
                merge_head: true,
                unmerged_paths: true,
                ..Default::default()
            }
        );
        assert_eq!(flags.detect(), GitOpState::ConflictBlocked);
    }

    #[test]
    fn operation_flags_detect_rebase_directories() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit("first");
        let git_dir = fixture.path().join(".git");

        std::fs::create_dir_all(git_dir.join("rebase-merge")).expect("mkdir rebase-merge");
        let flags = fixture.open().operation_flags().expect("flags");
        assert_eq!(
            flags,
            GitOpFlags {
                rebase_merge: true,
                ..Default::default()
            }
        );
        assert_eq!(flags.detect(), GitOpState::Rebasing);
        std::fs::remove_dir_all(git_dir.join("rebase-merge")).expect("rm rebase-merge");

        std::fs::create_dir_all(git_dir.join("rebase-apply")).expect("mkdir rebase-apply");
        let flags = fixture.open().operation_flags().expect("flags");
        assert_eq!(
            flags,
            GitOpFlags {
                rebase_apply: true,
                // A `rebase-apply` directory answers `Applying` even when empty, and this
                // is the honest reading, not a classifier slip (measured at
                // `.tmp/r90-gixflags/measure.py` on git 2.56.0.windows.2, isolated
                // config): a real `git rebase --apply` conflict stop holds
                // `rebase-apply/{next,last}` = 1/1 and writes no `stopped-sha` anywhere,
                // so the only marker state of a pause *is* the counter pair; and a
                // poller on a live apply run sees the directory as EMPTY (the creation
                // window), then without counters, then with `next`+`last`, until success
                // deletes it. A bare directory is therefore mid-apply rather than
                // outside a pause — there is no marker set that could honestly answer
                // `Running` for it — while `Applying { progress: None }` claims only
                // "this backend is active, counters not published yet", the arm DESIGN.md
                // D142 chose for a backend that can name no commit. `detect()` above
                // still rides the presence bit, so the conflict-UI gating is unchanged.
                rebase_pause: crate::domain::rebase::RebasePause::Applying { progress: None },
                ..Default::default()
            }
        );
        assert_eq!(flags.detect(), GitOpState::Rebasing);
        std::fs::remove_dir_all(git_dir.join("rebase-apply")).expect("rm rebase-apply");

        // Marker files are recognised in the same pass.
        std::fs::write(git_dir.join("CHERRY_PICK_HEAD"), b"deadbeef").expect("write");
        let flags = fixture.open().operation_flags().expect("flags");
        assert_eq!(
            flags,
            GitOpFlags {
                cherry_pick_head: true,
                ..Default::default()
            }
        );
        std::fs::remove_file(git_dir.join("CHERRY_PICK_HEAD")).expect("rm");
        std::fs::write(git_dir.join("REVERT_HEAD"), b"deadbeef").expect("write");
        let flags = fixture.open().operation_flags().expect("flags");
        assert_eq!(
            flags,
            GitOpFlags {
                revert_head: true,
                ..Default::default()
            }
        );
    }

    #[test]
    fn index_blob_reads_stage_zero_entry_only() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.write("empty.txt", "");
        fixture.commit("first");
        fixture.write("a.txt", "staged\n");
        fixture.write("empty.txt", "");
        fixture.git(&["add", "a.txt", "empty.txt"]);
        // A later worktree edit must not change what the index holds.
        fixture.write("a.txt", "worktree only\n");
        fixture.write("untracked.txt", "u\n");
        let repo = fixture.open();
        let path = |value: &str| RepoPath::new(value).expect("path");

        assert_eq!(
            repo.index_blob(&path("a.txt")).expect("blob"),
            Some(b"staged\n".to_vec()),
            "index content, not the worktree content"
        );
        assert_eq!(
            repo.index_blob(&path("empty.txt")).expect("blob"),
            Some(Vec::new()),
            "empty blob is an existing entry"
        );
        assert_eq!(repo.index_blob(&path("untracked.txt")).expect("blob"), None);
        assert_eq!(repo.index_blob(&path("missing.txt")).expect("blob"), None);
    }

    #[test]
    fn conflict_stages_expose_base_ours_theirs() {
        let fixture = Fixture::new();
        fixture.write("f.txt", "base\n");
        fixture.commit("base");
        fixture.git(&["checkout", "-q", "-b", "other"]);
        fixture.write("f.txt", "theirs\n");
        fixture.write("g.txt", "theirs g\n");
        fixture.commit("other side");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("f.txt", "ours\n");
        fixture.write("g.txt", "ours g\n");
        fixture.commit("main side");
        let merge = fixture.try_git(&["merge", "other"]);
        assert!(!merge.status.success(), "merge must conflict");

        let repo = fixture.open();
        let path = |value: &str| RepoPath::new(value).expect("path");
        let stages = repo.conflict_stages(&path("f.txt")).expect("stages");
        assert_eq!(stages.base.as_deref(), Some(&b"base\n"[..]));
        assert_eq!(stages.ours.as_deref(), Some(&b"ours\n"[..]));
        assert_eq!(stages.theirs.as_deref(), Some(&b"theirs\n"[..]));

        // Add/add conflict: there is no common base stage.
        let added = repo.conflict_stages(&path("g.txt")).expect("stages");
        assert_eq!(added.base, None);
        assert_eq!(added.ours.as_deref(), Some(&b"ours g\n"[..]));
        assert_eq!(added.theirs.as_deref(), Some(&b"theirs g\n"[..]));

        // A path outside the conflict has no stages at all.
        assert_eq!(
            repo.conflict_stages(&path("missing.txt")).expect("stages"),
            ConflictStages::default()
        );
    }

    #[test]
    fn stash_list_numbers_selectors_newest_first() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        fixture.commit("first");
        assert!(fixture.open().stash_list().expect("stash").is_empty());

        fixture.write("a.txt", "main change\n");
        fixture.git(&["stash", "push", "-q"]);
        fixture.git(&["checkout", "-q", "-b", "feature"]);
        fixture.write("a.txt", "feature change\n");
        fixture.git(&["stash", "push", "-q"]);

        let entries = fixture.open().stash_list().expect("stash");
        assert_eq!(entries.len(), 2, "{entries:?}");
        // Newest first: the last reflog line is `stash@{0}`.
        assert_eq!(entries[0].selector, "stash@{0}");
        assert_eq!(entries[0].index, 0);
        assert_eq!(entries[0].branch.as_deref(), Some("feature"));
        assert!(
            entries[0].message.starts_with("WIP on feature:"),
            "{:?}",
            entries[0]
        );
        assert_eq!(entries[1].selector, "stash@{1}");
        assert_eq!(entries[1].index, 1);
        assert_eq!(entries[1].branch.as_deref(), Some("main"));
        // Both lanes must agree on the entry identity, so the gix oid is checked
        // against what git itself resolves for the same selector.
        for entry in &entries {
            let expected = fixture
                .git(&["rev-parse", &format!("refs/{}", entry.selector)])
                .trim()
                .to_string();
            assert_eq!(entry.oid.to_hex(), expected, "{}", entry.selector);
            // And on the creation time, which the gix lane takes from the reflog
            // line instead of the commit object — the two are the same clock only
            // as long as git keeps writing both from it (see `StashEntry::time`).
            let committer = fixture
                .git(&["log", "-1", "--format=%ct", &entry.oid.to_hex()])
                .trim()
                .parse::<i64>()
                .expect("git prints a unix timestamp");
            assert_eq!(entry.time, committer, "{}", entry.selector);
        }
        assert!(
            entries[1].message.starts_with("WIP on main:"),
            "{:?}",
            entries[1]
        );

        // A drop leaves a null-oid reflog line behind; git's own list skips it
        // and renumbers the remaining stashes from `stash@{0}`.
        fixture.git(&["stash", "drop", "-q", "stash@{0}"]);
        let entries = fixture.open().stash_list().expect("stash");
        assert_eq!(entries.len(), 1, "{entries:?}");
        assert_eq!(entries[0].selector, "stash@{0}");
        assert_eq!(entries[0].branch.as_deref(), Some("main"));
    }

    #[test]
    fn file_history_lists_commits_that_changed_the_path() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let first = fixture.commit("first");
        fixture.write("other.txt", "o\n");
        fixture.commit("unrelated");
        fixture.write("a.txt", "two\n");
        let third = fixture.commit("third");
        let repo = fixture.open();
        let path = |value: &str| RepoPath::new(value).expect("path");

        let ids = |limit: usize| -> Vec<Oid> {
            repo.file_history(&path("a.txt"), None, limit)
                .expect("file history")
                .into_iter()
                .map(|meta| meta.id)
                .collect()
        };
        assert_eq!(ids(10), vec![third, first]);
        assert_eq!(ids(1), vec![third], "limit keeps the newest commit");
        assert!(ids(0).is_empty());

        // A deletion is a delta as well.
        fixture.remove("a.txt");
        let fourth = fixture.commit("delete a.txt");
        assert_eq!(ids(10), vec![fourth, third, first]);
        assert!(repo
            .file_history(&path("never.txt"), None, 10)
            .expect("history")
            .is_empty());
    }

    #[test]
    fn file_history_walks_from_the_requested_revision_not_head() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "base\n");
        let base = fixture.commit("base");
        fixture.git(&["checkout", "-q", "-b", "feature"]);
        fixture.write("a.txt", "feature\n");
        let feature = fixture.commit("feature edit");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.write("a.txt", "main\n");
        let main = fixture.commit("main edit");
        let repo = fixture.open();
        let path = path("a.txt");

        let ids = |rev: Option<Oid>| -> Vec<Oid> {
            repo.file_history(&path, rev, 10)
                .expect("file history")
                .into_iter()
                .map(|meta| meta.id)
                .collect()
        };
        let feature_tip = repo
            .rev_parse("refs/heads/feature")
            .expect("rev parse")
            .expect("feature");
        assert_eq!(feature_tip, feature);
        assert_eq!(
            ids(Some(feature_tip)),
            vec![feature, base],
            "feature history stops at its tip"
        );
        assert_eq!(ids(None), vec![main, base], "absent rev still walks HEAD");

        fixture.git(&["tag", "-a", "v1", "-m", "annotated"]);
        let repo = fixture.open();
        let tag = repo
            .rev_parse("refs/tags/v1")
            .expect("rev parse")
            .expect("tag");
        assert_eq!(
            repo.file_history(&path, Some(tag), 10)
                .expect("tag history")
                .into_iter()
                .map(|meta| meta.id)
                .collect::<Vec<_>>(),
            vec![main, base],
            "an annotated tag peels to its commit before the walk"
        );
    }

    #[test]
    fn reflog_row_parser_reads_both_ends_and_skips_garbage() {
        let row = "1111111111111111111111111111111111111111 \
                   2222222222222222222222222222222222222222 \
                   Test User <test@example.com> 1600000000 +0000\tcommit: subject";
        let parsed = parse_reflog_row(row).expect("well-formed row");
        assert_eq!(
            parsed.id,
            Oid::from_hex("2222222222222222222222222222222222222222").expect("oid")
        );
        assert_eq!(parsed.time, 1_600_000_000);
        assert_eq!(parsed.message, "commit: subject");
        assert_eq!(reflog_action(&parsed.message), "commit");
        // Empty message and a message without a colon still get a label.
        assert_eq!(reflog_action(""), "update");
        assert_eq!(reflog_action("reset: moving to HEAD~1"), "reset");

        for garbage in [
            "",
            "no tab here",
            "abc def Test <t> 1 +0000\tmsg",
            "short short",
        ] {
            assert!(
                parse_reflog_row(garbage).is_none(),
                "{garbage:?} must be rejected"
            );
        }
    }

    #[test]
    fn reflog_reads_newest_first_with_head_selectors() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "one\n");
        let first = fixture.commit("first");
        fixture.write("a.txt", "two\n");
        let second = fixture.commit("second");

        let repo = fixture.open();
        let log = repo.reflog(10).expect("reflog");
        assert_eq!(log.len(), 2, "{log:?}");
        assert_eq!(log[0].selector, "HEAD@{0}");
        assert_eq!(log[0].id, second);
        assert_eq!(log[0].action, "commit");
        assert_eq!(log[0].summary, "commit: second");
        assert_eq!(
            log[0].time,
            repo.commit_meta(second)
                .expect("meta")
                .expect("present")
                .time
        );
        assert_eq!(log[1].selector, "HEAD@{1}");
        assert_eq!(log[1].id, first);
        assert_eq!(log[1].action, "commit");
        assert_eq!(log[1].summary, "commit (initial): first");

        let limited = repo.reflog(1).expect("reflog");
        assert_eq!(limited.len(), 1);
        assert_eq!(limited[0].id, second);
        assert!(repo.reflog(0).expect("reflog").is_empty());
    }

    // ---- GitRead::tree_entries: the same pre-flight on the in-process lane. ----
    //
    // The parser side of the cli lane is proven over captured bytes in
    // `domain::restore`; what these tests own is the gix walk's *answers*. Every
    // expected value below was measured on git 2.56.0.windows.2 through
    // `cat-file --batch-check -z` on the same fixture shape (probes
    // `.tmp/mine-gix/p1` modes and dot components, `p3` dangling subtree,
    // `p4` dangling terminal blob and symlink-to-dangling), and the last test
    // pins the two lanes against each other on a live repository so a future
    // divergence fails rather than changing the user's sentence per engine
    // (4.12.1 "no answer changes with the lane").

    use crate::adapters::cli::CliGit;

    /// Commit holding one entry of every mode the 「取得此版本」 gate distinguishes:
    /// a plain blob, an executable blob, a symlink (120000), a gitlink (160000)
    /// whose commit object does not exist in this repository, one directory and
    /// one pathspec-shaped name.
    ///
    /// The three non-plain modes go through `update-index --cacheinfo` rather
    /// than a real submodule or a real symlink because the test needs the *entry
    /// mode*, not the worktree feature: a Windows checkout cannot produce a
    /// 120000 entry without developer mode, while cacheinfo writes the same
    /// index bytes git does. Measured with `git ls-tree -r` that the modes
    /// survive `commit` (`.tmp/mine-gix/p1`), and measured on this channel that
    /// the gitlink answers `submodule` with an oid the repository has never
    /// seen — so the fixture stays one repository.
    ///
    /// The second commit is written without `add -A`: the cacheinfo entries have
    /// no worktree counterpart, and staging everything would delete them again.
    fn seed_modes(fixture: &Fixture) -> Oid {
        fixture.write("a.txt", "a\n");
        fixture.write("sub/s.txt", "s\n");
        fixture.write("g[1].txt", "bracket\n");
        fixture.commit("files");
        let blob = fixture.rev("HEAD:a.txt").to_hex();
        for (mode, name) in [
            ("100755", "exec.txt"),
            ("120000", "link"),
            ("160000", "linked"),
        ] {
            let oid = if mode == "160000" {
                "0000000000000000000000000000000000000001".to_string()
            } else {
                blob.clone()
            };
            fixture.git(&[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("{mode},{oid},{name}"),
            ]);
        }
        fixture.git(&["commit", "-q", "-m", "modes"]);
        fixture.rev("HEAD")
    }

    fn answers(entries: &TreeEntries) -> Vec<(String, TreeEntry)> {
        entries
            .entries
            .iter()
            .map(|(path, kind)| (path.to_string(), *kind))
            .collect()
    }

    fn path(value: &str) -> RepoPath {
        RepoPath::new(value).expect("fixture path")
    }

    /// Delete a loose object so the object database can no longer hand it out.
    ///
    /// git writes loose objects read-only (measured: `.git/objects/ec/67…` is mode 444).
    /// Unix decides unlink by the write bit of the *parent directory* — which git creates
    /// 755 — so the object's own mode never blocks it there, and going through
    /// `set_readonly(false)` would be worse than useless: std ORs in `0o222`, promoting a
    /// 444 object to world-writable for the width of the test.
    ///
    /// On Windows the attribute is cleared first because Windows documents the read-only
    /// attribute as blocking delete/replace for ordinary callers. Measured honestly: a
    /// probe here (`remove_file` on a file carrying `R`, `.tmp/r92-roprobe/roprobe.log` →
    /// `REMOVE=ok`) did **not** refuse, because this development shell is elevated — the
    /// same confound that already makes read-only measurements on this machine
    /// untrustworthy. So no test in this environment can prove the clear is load-bearing,
    /// and it is kept as the cheap cross-environment guarantee rather than as a fix for a
    /// failure observed here: an installed copy runs as the ordinary user, not elevated.
    fn drop_object(fixture: &Fixture, id: &Oid) {
        let hex = id.to_hex();
        let object = fixture
            .path()
            .join(".git")
            .join("objects")
            .join(&hex[..2])
            .join(&hex[2..]);
        let meta = std::fs::metadata(&object).expect("loose object exists");
        #[cfg(windows)]
        {
            let mut permissions = meta.permissions();
            // The lint's stated harm is the Unix one quoted above; on Windows
            // `set_readonly(false)` clears FILE_ATTRIBUTE_READONLY and touches no
            // permission bits at all, which is exactly the operation the delete needs.
            // `expect` rather than `allow`: if a future clippy stops firing here the
            // unfulfilled expectation fails the gate by itself.
            #[expect(
                clippy::permissions_set_readonly_false,
                reason = "cfg(windows): the lint's premise is Unix's 0o222 OR-promotion, which cannot apply here"
            )]
            permissions.set_readonly(false);
            std::fs::set_permissions(&object, permissions).expect("clear read-only bit");
        }
        #[cfg(not(windows))]
        let _ = meta;
        std::fs::remove_file(&object).expect("drop loose object");
    }

    #[test]
    fn tree_entries_answers_every_entry_mode_in_request_order() {
        let fixture = Fixture::new();
        let commit = seed_modes(&fixture);

        let batch = fixture
            .open()
            .tree_entries(
                commit,
                &[
                    path("a.txt"),
                    path("exec.txt"),
                    path("link"),
                    path("sub"),
                    path("linked"),
                    path("never-committed.txt"),
                ],
            )
            .expect("batch");

        // The executable and the symlink are File, not their own arm: the gate
        // asks "is there file content to fetch" and both have exactly that
        // (restore.rs has no Symlink arm on purpose). The gitlink is Submodule
        // even though its commit object does not exist here — measured `p4`.
        assert_eq!(
            answers(&batch),
            vec![
                ("a.txt".to_string(), TreeEntry::File),
                ("exec.txt".to_string(), TreeEntry::File),
                ("link".to_string(), TreeEntry::File),
                ("sub".to_string(), TreeEntry::Folder),
                ("linked".to_string(), TreeEntry::Submodule),
                ("never-committed.txt".to_string(), TreeEntry::Absent),
            ]
        );
    }

    #[test]
    fn tree_entries_refuses_to_descend_through_a_non_directory() {
        // Measured `p1`: `a.txt/x`, `link/x` and `linked/x` all answer `missing`.
        // The refusal has to be an *absence* rather than an error because the
        // question was answerable — and rather than a hit, because a blob named
        // like a directory has no versions of anything below it.
        let fixture = Fixture::new();
        let commit = seed_modes(&fixture);

        let batch = fixture
            .open()
            .tree_entries(
                commit,
                &[
                    path("a.txt/x"),
                    path("link/x"),
                    path("linked/x"),
                    path("sub/s.txt/deeper"),
                ],
            )
            .expect("batch");

        assert_eq!(
            answers(&batch),
            vec![
                ("a.txt/x".to_string(), TreeEntry::Absent),
                ("link/x".to_string(), TreeEntry::Absent),
                ("linked/x".to_string(), TreeEntry::Absent),
                ("sub/s.txt/deeper".to_string(), TreeEntry::Absent),
            ]
        );
    }

    #[test]
    fn tree_entries_matches_names_and_not_patterns() {
        // The port's "exact paths only" rule on this lane: the bracketed name the
        // user actually selected resolves (measured `p1`), while a glob that
        // would match files stays absent — expanding it would hand the following
        // write a file nobody clicked. Non-ASCII names are matched by bytes.
        let fixture = Fixture::new();
        seed_modes(&fixture);
        fixture.write("说明/文件.txt", "inside\n");
        let named = fixture.commit("cjk");

        let exact = fixture
            .open()
            .tree_entries(
                named,
                &[
                    path("g[1].txt"),
                    path("g*.txt"),
                    path("说明/文件.txt"),
                    path("说明/缺失.txt"),
                ],
            )
            .expect("batch");
        assert_eq!(
            answers(&exact),
            vec![
                ("g[1].txt".to_string(), TreeEntry::File),
                ("g*.txt".to_string(), TreeEntry::Absent),
                ("说明/文件.txt".to_string(), TreeEntry::File),
                ("说明/缺失.txt".to_string(), TreeEntry::Absent),
            ]
        );

        // A commit-existence failure is an error for the whole batch, never a
        // batch of absences: "that file was never in this commit" is the one
        // sentence the user acts on. Measured `p4`: an all-absent batch answers
        // rc 0, so only the peel distinguishes the two.
        let ghost = Oid::from_hex(&"d".repeat(40)).expect("valid-shaped oid");
        let error = fixture
            .open()
            .tree_entries(ghost, &[path("a.txt")])
            .expect_err("an unresolvable commit is not an absence");
        assert_eq!(error.code, E_UNKNOWN_REVISION);
        assert_eq!(error.message_key, "revision.unknown");

        // A tree oid does not peel to a commit, so it is the same honest
        // sentence rather than "every selected path is missing" (measured `p4`).
        let tree = fixture.rev("HEAD^{tree}");
        let error = fixture
            .open()
            .tree_entries(tree, &[path("a.txt")])
            .expect_err("a tree is not a commit");
        assert_eq!(error.code, E_UNKNOWN_REVISION);
        assert_eq!(error.message_key, "revision.unknown");
    }

    #[test]
    fn tree_entries_still_proves_the_commit_when_nothing_is_selected() {
        // The empty batch is the port's degenerate case: zero answers, but the
        // commit probe still runs, so an unborn or garbage oid cannot slip
        // through as "answered, nothing there" (measured `p4`: one query in, one
        // line out).
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        let commit = fixture.commit("seed");
        assert!(fixture
            .open()
            .tree_entries(commit, &[])
            .expect("empty batch")
            .entries
            .is_empty());

        let ghost = Oid::from_hex(&"a".repeat(40)).expect("valid-shaped oid");
        assert_eq!(
            fixture
                .open()
                .tree_entries(ghost, &[])
                .expect_err("the probe still has to resolve")
                .code,
            E_UNKNOWN_REVISION
        );
    }

    #[test]
    fn tree_entries_reports_a_dangling_terminal_object_as_absent() {
        // A directory entry whose tree object is gone answers `missing` for the
        // directory *and* for everything under it (measured `p3`), and a blob or
        // symlink whose blob is gone answers `missing` too (measured `p4`) —
        // never as File, because the content the user would fetch does not exist.
        // The gitlink is the deliberate exception: mode `commit` is answered from
        // the entry alone, in both directions across repositories.
        let fixture = Fixture::new();
        let commit = seed_modes(&fixture);
        let blob = fixture.rev("HEAD:a.txt");
        let subtree = fixture.rev("HEAD:sub");
        drop_object(&fixture, &blob);
        drop_object(&fixture, &subtree);

        // Opened after the damage: the lane must not answer from a handle that
        // already read the object.
        let batch = fixture
            .open()
            .tree_entries(
                commit,
                &[
                    path("a.txt"),
                    path("link"),
                    path("exec.txt"),
                    path("g[1].txt"),
                    path("sub"),
                    path("sub/s.txt"),
                    path("linked"),
                ],
            )
            .expect("batch");

        assert_eq!(
            answers(&batch),
            vec![
                ("a.txt".to_string(), TreeEntry::Absent),
                // The symlink shares the deleted blob, so it dangles the same way.
                ("link".to_string(), TreeEntry::Absent),
                ("exec.txt".to_string(), TreeEntry::Absent),
                ("g[1].txt".to_string(), TreeEntry::File),
                ("sub".to_string(), TreeEntry::Absent),
                ("sub/s.txt".to_string(), TreeEntry::Absent),
                ("linked".to_string(), TreeEntry::Submodule),
            ]
        );
    }

    #[test]
    fn tree_entries_resolves_the_relative_spellings_git_resolves() {
        // A name starting with `./` switches git into its relative mode, where a
        // `.` or empty component names the current directory (`./sub/./s.txt` and
        // `./sub//s.txt` both answer the blob — measured `p1` and follow-up),
        // while the same components *without* the prefix are literal names that
        // no tree holds. Reproducing this matters because a wrong answer here is
        // a wrong refusal: the user is told a file they can see is not there.
        let fixture = Fixture::new();
        let commit = seed_modes(&fixture);
        let repo = fixture.open();

        let relative = repo
            .tree_entries(
                commit,
                &[
                    path("./a.txt"),
                    path("./sub/./s.txt"),
                    path("./sub//s.txt"),
                    path("./."),
                    RepoPath::from_git_output("./sub/.."),
                    path("././a.txt"),
                ],
            )
            .expect("relative batch");
        assert_eq!(
            answers(&relative),
            vec![
                ("./a.txt".to_string(), TreeEntry::File),
                ("./sub/./s.txt".to_string(), TreeEntry::File),
                ("./sub//s.txt".to_string(), TreeEntry::File),
                // `.` names the root tree itself, and `sub/..` walks back to it.
                ("./.".to_string(), TreeEntry::Folder),
                ("./sub/..".to_string(), TreeEntry::Folder),
                // Only one `./` is stripped; the second `.` is a live component.
                ("././a.txt".to_string(), TreeEntry::File),
            ]
        );

        let literal = repo
            .tree_entries(
                commit,
                &[
                    path("sub/./s.txt"),
                    path("sub//s.txt"),
                    path("."),
                    path("sub/."),
                ],
            )
            .expect("literal batch");
        assert_eq!(
            answers(&literal),
            vec![
                ("sub/./s.txt".to_string(), TreeEntry::Absent),
                ("sub//s.txt".to_string(), TreeEntry::Absent),
                (".".to_string(), TreeEntry::Absent),
                ("sub/.".to_string(), TreeEntry::Absent),
            ]
        );

        // `..` mid-path is unreachable from `RepoPath::new` (it rejects the
        // component), so it only arrives through `from_git_output` — an index the
        // user did not author. Measured `./sub/../a.txt` answers a.txt's blob.
        let walked = repo
            .tree_entries(commit, &[RepoPath::from_git_output("./sub/../a.txt")])
            .expect("walked batch");
        assert_eq!(
            answers(&walked),
            vec![("./sub/../a.txt".to_string(), TreeEntry::File)]
        );
    }

    #[test]
    fn tree_entries_agrees_with_the_cli_lane_path_for_path() {
        // The load-bearing test of this lane pair: `read_with_fallback` hands the
        // user whichever engine answered, so the two must not disagree about a
        // single name. Run over the modes fixture and a damaged copy of it —
        // the damaged copy is where a hand-rolled walk would be tempted to guess.
        let fixture = Fixture::new();
        let commit = seed_modes(&fixture);
        let mut paths: Vec<RepoPath> = [
            "a.txt",
            "exec.txt",
            "link",
            "linked",
            "sub",
            "sub/s.txt",
            "g[1].txt",
            "missing",
            "a.txt/x",
            "sub/nope",
            "./a.txt",
            "./sub/./s.txt",
            "sub/./s.txt",
        ]
        .into_iter()
        .map(path)
        .collect();
        // `RepoPath::new` rejects `..`, which is exactly why this spelling is
        // included: it arrives through `from_git_output` from an index the user
        // did not author, and it is the shape where a hand-rolled walk and git's
        // own path parser are most likely to disagree.
        paths.push(RepoPath::from_git_output("./sub/.."));

        let gix_lane = fixture.open().tree_entries(commit, &paths).expect("gix");
        let cli_lane = CliGit::new(fixture.path())
            .tree_entries(commit, &paths)
            .expect("cli");
        assert_eq!(answers(&gix_lane), answers(&cli_lane), "intact fixture");

        let blob = fixture.rev("HEAD:a.txt");
        drop_object(&fixture, &blob);
        let damaged: Vec<RepoPath> = [
            "a.txt",
            "exec.txt",
            "link",
            "linked",
            "g[1].txt",
            "sub/s.txt",
        ]
        .into_iter()
        .map(path)
        .collect();
        let gix_lane = fixture.open().tree_entries(commit, &damaged).expect("gix");
        let cli_lane = CliGit::new(fixture.path())
            .tree_entries(commit, &damaged)
            .expect("cli");
        assert_eq!(
            answers(&gix_lane),
            answers(&cli_lane),
            "dangling blob fixture"
        );
    }

    /// The `seed_modes` tree plus one untracked file and one worktree content
    /// edit, so every [`ModeSource`] arm has a witness: tracked-clean,
    /// tracked-edited, untracked, gitlink, tree, absent.
    fn seed_modes_worktree(fixture: &Fixture) -> Oid {
        let commit = seed_modes(fixture);
        fixture.write("a.txt", "a edited\n");
        fixture.write("new.txt", "new\n");
        commit
    }

    fn mode_answers(
        modes: &std::collections::BTreeMap<String, IndexMode>,
    ) -> Vec<(&'static str, Option<IndexMode>)> {
        [
            "a.txt",
            "exec.txt",
            "link",
            "linked",
            "sub",
            "sub/s.txt",
            "new.txt",
            "missing.txt",
        ]
        .into_iter()
        .map(|name| (name, modes.get(name).copied()))
        .collect()
    }

    #[test]
    fn entry_modes_reads_commit_index_and_worktree_modes() {
        let fixture = Fixture::new();
        let commit = seed_modes_worktree(&fixture);
        let repo = fixture.open();
        let paths: Vec<RepoPath> = [
            "a.txt",
            "exec.txt",
            "link",
            "linked",
            "sub",
            "sub/s.txt",
            "new.txt",
            "missing.txt",
        ]
        .into_iter()
        .map(path)
        .collect();
        let refs: Vec<&RepoPath> = paths.iter().collect();

        // Commit: the tree's own modes; a directory, a gitlink and an unknown
        // name are absent (no file mode to report), never a fabricated 644.
        let commit_modes = repo
            .entry_modes(&refs, ModeSource::Commit(commit))
            .expect("commit");
        assert_eq!(
            mode_answers(&commit_modes),
            vec![
                ("a.txt", Some(IndexMode::Regular)),
                ("exec.txt", Some(IndexMode::Executable)),
                ("link", Some(IndexMode::Symlink)),
                ("linked", None),
                ("sub", None),
                ("sub/s.txt", Some(IndexMode::Regular)),
                ("new.txt", None),
                ("missing.txt", None),
            ]
        );

        // Index: same witness rows (the fixture's index still holds what the
        // commit recorded), plus the batch contract — an unknown commit answers
        // the empty map rather than failing (a GC'd parent must not kill the
        // export patch).
        let index_modes = repo.entry_modes(&refs, ModeSource::Index).expect("index");
        assert_eq!(mode_answers(&index_modes), mode_answers(&commit_modes));
        let bogus = Oid::from_hex("deadbeefdeadbeefdeadbeefdeadbeefdeadbeef").expect("40 hex");
        assert!(repo
            .entry_modes(&refs, ModeSource::Commit(bogus))
            .expect("bogus")
            .is_empty());
        assert!(repo
            .entry_modes(&[], ModeSource::Index)
            .expect("empty batch")
            .is_empty());

        // Worktree: the tracked edits and additions answer what `git add`
        // would record — `a.txt` keeps its index mode (content edits do not
        // change modes; `.tmp/mode-wt/probe2.log` Q1), `new.txt` gets the
        // filesystem heuristic (`100644` on this platform, probe.log P9), and
        // the absent name stays absent. The directory `sub` is in no index, so
        // the filesystem heuristic answers for it in both lanes (a regular
        // non-symlink inode) — never a *different* answer between the lanes.
        let worktree_modes = repo
            .entry_modes(&refs, ModeSource::Worktree)
            .expect("worktree");
        assert_eq!(
            mode_answers(&worktree_modes),
            vec![
                ("a.txt", Some(IndexMode::Regular)),
                ("exec.txt", Some(IndexMode::Executable)),
                ("link", Some(IndexMode::Symlink)),
                ("linked", None),
                ("sub", Some(IndexMode::Regular)),
                ("sub/s.txt", Some(IndexMode::Regular)),
                ("new.txt", Some(IndexMode::Regular)),
                ("missing.txt", None),
            ]
        );
    }

    #[test]
    fn entry_modes_agrees_with_the_cli_lane() {
        // Read-lane parity (4.12.1): `read_with_fallback` hands the user
        // whichever engine answered, so a mode that only one lane can see would
        // make `git apply --cached` record different permissions depending on
        // which engine happened to be primary. Asserted over all three sources
        // on one fixture — the exact rows the patch lanes can ask for, i.e.
        // paths as git itself lists them (status/diff output, always
        // repo-relative and normalized).
        let fixture = Fixture::new();
        let commit = seed_modes_worktree(&fixture);
        let bogus = Oid::from_hex("deadbeefdeadbeefdeadbeefdeadbeefdeadbeef").expect("40 hex");
        let paths: Vec<RepoPath> = [
            "a.txt",
            "exec.txt",
            "link",
            "linked",
            "sub",
            "sub/s.txt",
            "g[1].txt",
            "new.txt",
            "missing.txt",
        ]
        .into_iter()
        .map(path)
        .collect();
        let refs: Vec<&RepoPath> = paths.iter().collect();
        let gix_lane = fixture.open();
        let cli_lane = CliGit::new(fixture.path());
        for source in [
            ModeSource::Commit(commit),
            ModeSource::Commit(bogus),
            ModeSource::Index,
            ModeSource::Worktree,
        ] {
            assert_eq!(
                gix_lane.entry_modes(&refs, source).expect("gix"),
                cli_lane.entry_modes(&refs, source).expect("cli"),
                "lanes disagree at {source:?}"
            );
        }
    }
}
