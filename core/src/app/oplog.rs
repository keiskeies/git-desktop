//! Safe undo / operation log (DESIGN.md 2.9.4). Every undoable operation
//! records the head/branch refs before and after it; undo is only offered when
//! the refs still match the recorded "after" state, so later rewrites cannot be
//! clobbered. Persistence is JSONL with a bounded retention window.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Toast affordance lifetime (2.9.4); command-palette history is not limited by
/// this, only the transient toast is.
pub const UNDO_TOAST_TTL_MS: i64 = 30_000;
/// Retention for the JSONL operation log (4.12.7).
pub const OPLOG_MAX_ENTRIES: usize = 1_000;
pub const OPLOG_RETENTION_DAYS: i64 = 30;
/// Ceiling on one 「操作历史」 page, and the clamp the router applies to the
/// caller's `limit` before it reaches [`OpLog::for_repo`].
///
/// # Why 100
///
/// The number is priced by the message cap, not chosen for roundness. Each record
/// carries **two** [`RefSnapshot`]s (`before` and `after`), each holding a full
/// `BTreeMap` of every branch in the repository — this is the one bounded read in
/// the app whose payload grows with the size of the repo rather than with the page
/// (the Log and reflog pages are flat per-row records). [`FRAME_PAYLOAD_MAX_BYTES`]
/// is the cap that matters: an over-cap answer is *split*, so a too-large page here
/// costs frames and a second decode, and at the 64-bit-oid-plus-every-branch shape
/// of these records, 100 rows is the width that stays comfortably inside one frame
/// for a repository with hundreds of branches.
///
/// It is also far above what the retention window can hold usefully: the log itself
/// is capped at [`OPLOG_MAX_ENTRIES`] rows and [`OPLOG_RETENTION_DAYS`] days
/// (4.12.7), and the dialog renders rows at 32 px in a 440 px box — see
/// `HISTORY_PAGE_SIZE` in `ui/src/lib/historyPage.ts`. A page larger than this
/// ceiling would be a page of rows nobody scrolls to.
///
/// [`FRAME_PAYLOAD_MAX_BYTES`]: crate::api::frames::FRAME_PAYLOAD_MAX_BYTES
pub const MAX_OPLOG_PAGE: u32 = 100;
const DAY_MS: i64 = 24 * 60 * 60 * 1_000;
pub const OPLOG_SCHEMA_VERSION: u32 = 1;
/// Width of the abbreviated oid written into an [`UndoRecord::summary`]
/// (DESIGN.md 2.9.4 — the Toast/「操作历史」 rows name the touched commit).
///
/// # Why 8
///
/// Not a Rust-side choice: 8 hex is the display abbreviation the DESIGN.md
/// wireframes render for hashes everywhere (e.g. `90463ffd` in the 5.5 log row
/// and the file-history line), which the UI encodes once as
/// `shortHash` in `ui/src/lib/format.ts`. A summary is read next to those same
/// hashes, so a different width would show the same commit two ways in one
/// view. The check-bindings/check-i18n gates cannot couple a Rust `const` to a
/// TS function, so the number is stated on both sides and this comment is the
/// link — change the wireframe width and both sites change together.
pub const UNDO_SUMMARY_HASH_LEN: usize = 8;

static NONCE: AtomicU64 = AtomicU64::new(0);

/// Abbreviates an oid for an [`UndoRecord::summary`] using
/// [`UNDO_SUMMARY_HASH_LEN`]. Counted in `chars`, not bytes, so the slice
/// cannot panic on a non-ASCII identifier passed by a caller that has not
/// validated hex-ness; git oids are ASCII hex, so the two agree in practice.
pub fn summary_oid(oid: &str) -> String {
    oid.chars().take(UNDO_SUMMARY_HASH_LEN).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UndoKind {
    Checkout,
    Reset,
    Rollback,
    DeleteBranch,
    Amend,
    DropCommit,
    Reword,
    /// Rewinding a finished interactive rebase (DESIGN.md 2.9.4).
    ///
    /// # Why the payload is the generic before/after [`RefSnapshot`] pair
    ///
    /// A completed `git rebase -i` was measured (git 2.56.0.windows.2, probe
    /// under `.tmp/rebaseundo/`) to move exactly two refs: the checked-out
    /// branch and HEAD. Other branches, the remote refs and the stash are
    /// untouched — the rewritten commits only exist on the rebased branch. So
    /// restoring `record.before` (old tip oid + branch name inside the
    /// snapshot) is the complete story, and nothing extra needs to be stored:
    /// `reword` and `reset` likewise keep their old tip only inside `before`,
    /// and a bare "old tip oid + branch name" would be *insufficient* by
    /// itself because it drops HEAD's detached/attached position, which a
    /// rebase started from a detached HEAD does move and `restore_refs`
    /// honours. The full snapshot pair is therefore the minimal payload that
    /// replays correctly for every observed rebase shape.
    ///
    /// # What never gets recorded here
    ///
    /// A rebase that stops on a conflict does move a ref — measured, HEAD
    /// detaches at the FIRST UPSTREAM commit (not the pre-rebase tip), the
    /// branch ref stays put and `.git/rebase-merge` appears while git exits
    /// non-zero. A generic record taken at that stop would therefore see
    /// `before != after` and store the paused state as `after`; while the
    /// sequencer lives, that record is eligible, and `restore_refs` would
    /// rewrite the branch ref (its branch loop runs before its checkout)
    /// under the running sequencer, corrupting it. So the router's start
    /// lane parks its before-snapshot instead of recording, and the record
    /// is appended only when the sequencer completes. Undoing *mid-rebase*
    /// is refused at the router lane for the same reason: aborting is the
    /// sequencer's job, not undo's.
    Rebase,
    /// A finished Update Project (DESIGN.md 2.9.7, 2.9.7).
    ///
    /// # Why the payload is still the generic refs pair
    ///
    /// An update moves refs (the pulled branch, plus whatever the cleanup deleted) and
    /// touches nothing else that refs-based undo can see: the parked work is popped
    /// back into the worktree before the command returns, and the stash entry is gone
    /// by then, so there is nothing left to restore from a ref. `restore_refs` replays
    /// the whole story — it rewinds the pulled branch *and* recreates the branch names
    /// the cleanup deleted, because its branch loop creates a ref that is currently
    /// absent. What it cannot undo is the file-level half (a merge that landed in the
    /// worktree stays in the worktree), which is the same limit every other refs-based
    /// kind has and the reason [`UndoRecord::summary`] for this kind names the branch
    /// rather than a commit.
    ///
    /// # Why the summary is a branch name, not [`summary_oid`]
    ///
    /// An update has no single touched commit: a merge pull creates one commit, a
    /// rebase pull rewrites several, a fast-forward creates none, and the cleanup's
    /// deletions are not commits at all. Naming one oid would present one arbitrary
    /// commit as "the thing that happened". The branch is the identity the user
    /// recognises from the dialog they just confirmed («更新 main»), and it is also
    /// what the undo row has to name for a cleanup-only run, where no commit exists.
    Update,
}

impl UndoKind {
    pub fn label_key(self) -> &'static str {
        match self {
            Self::Checkout => "undo.checkout",
            Self::Reset => "undo.reset",
            Self::Rollback => "undo.rollback",
            Self::DeleteBranch => "undo.delete_branch",
            Self::Amend => "undo.amend",
            Self::DropCommit => "undo.drop_commit",
            Self::Reword => "undo.reword",
            Self::Rebase => "undo.rebase",
            Self::Update => "undo.update",
        }
    }

    /// Push/fetch results and other people's remote refs are never undoable
    /// (2.9.4); the enum only contains safe local kinds by construction.
    pub fn is_undoable(self) -> bool {
        true
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefSnapshot {
    pub head: Option<String>,
    pub head_ref: Option<String>,
    pub branches: BTreeMap<String, String>,
}

impl RefSnapshot {
    pub fn branch(&self, name: &str) -> Option<&String> {
        self.branches.get(name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoRecord {
    pub schema_version: u32,
    pub id: String,
    pub kind: UndoKind,
    pub repo_id: String,
    pub timestamp_ms: i64,
    pub before: RefSnapshot,
    pub after: RefSnapshot,
    /// Optional user-facing summary (subject of an amended commit, deleted branch).
    pub summary: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoEligibility {
    Allowed,
    /// Refs moved since the operation; undo would clobber newer work.
    StaleRefs,
    /// Nothing changed in the first place.
    NoChange,
    /// Push/fetch and similar are not offered.
    NotUndoable,
}

#[derive(Debug, thiserror::Error)]
pub enum OplogError {
    #[error("oplog.io: {0}")]
    Io(#[from] io::Error),
    #[error("oplog.parse: {0}")]
    Parse(String),
}

impl OplogError {
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::Io(_) => "oplog.io",
            Self::Parse(_) => "oplog.parse",
        }
    }
}

impl UndoRecord {
    pub fn new(
        kind: UndoKind,
        repo_id: impl Into<String>,
        before: RefSnapshot,
        after: RefSnapshot,
        now_ms: i64,
    ) -> Self {
        let nonce = NONCE.fetch_add(1, Ordering::Relaxed);
        Self {
            schema_version: OPLOG_SCHEMA_VERSION,
            id: format!("{now_ms}-{nonce}"),
            kind,
            repo_id: repo_id.into(),
            timestamp_ms: now_ms,
            before,
            after,
            summary: None,
        }
    }

    pub fn with_summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = Some(summary.into());
        self
    }

    pub fn toast_available(&self, now_ms: i64) -> bool {
        now_ms.saturating_sub(self.timestamp_ms) <= UNDO_TOAST_TTL_MS
    }

    /// `current` is the repository's ref snapshot right now.
    pub fn eligibility(&self, current: &RefSnapshot) -> UndoEligibility {
        if !self.kind.is_undoable() {
            return UndoEligibility::NotUndoable;
        }
        if self.before == self.after {
            return UndoEligibility::NoChange;
        }
        if current.head != self.after.head || current.head_ref != self.after.head_ref {
            return UndoEligibility::StaleRefs;
        }
        for (name, target) in &self.after.branches {
            if current.branches.get(name) != Some(target) {
                return UndoEligibility::StaleRefs;
            }
        }
        UndoEligibility::Allowed
    }
}

/// In-memory view of `state/oplog.jsonl`.
#[derive(Clone, Debug, Default)]
pub struct Oplog {
    pub records: Vec<UndoRecord>,
    pub skipped_lines: usize,
}

impl Oplog {
    pub fn load(path: &Path, now_ms: i64) -> Result<Self, OplogError> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(OplogError::Io(error)),
        };
        let mut records = Vec::new();
        let mut skipped_lines = 0usize;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            match serde_json::from_str::<UndoRecord>(line) {
                Ok(record) if record.schema_version == OPLOG_SCHEMA_VERSION => records.push(record),
                _ => skipped_lines += 1,
            }
        }
        records.sort_by_key(|record| record.timestamp_ms);
        records.retain(|record| {
            now_ms.saturating_sub(record.timestamp_ms) <= OPLOG_RETENTION_DAYS * DAY_MS
        });
        if records.len() > OPLOG_MAX_ENTRIES {
            let drop = records.len() - OPLOG_MAX_ENTRIES;
            records.drain(0..drop);
        }
        Ok(Self {
            records,
            skipped_lines,
        })
    }

    pub fn latest(&self) -> Option<&UndoRecord> {
        self.records.last()
    }

    pub fn latest_for(&self, repo_id: &str) -> Option<&UndoRecord> {
        self.records
            .iter()
            .rev()
            .find(|record| record.repo_id == repo_id)
    }

    pub fn remove_latest_for(&mut self, repo_id: &str) -> Option<UndoRecord> {
        let index = self
            .records
            .iter()
            .rposition(|record| record.repo_id == repo_id)?;
        Some(self.records.remove(index))
    }

    /// Newest `limit` records for one repository, plus whether any were left behind.
    ///
    /// The flag is a count rather than a probe because the records are already in
    /// memory: `skip(limit).next()` is exact and costs nothing extra, unlike the
    /// bounded repository reads in `session.rs`, which must ask their adapter for
    /// `limit + 1` to learn the same thing.
    pub fn for_repo(&self, repo_id: &str, limit: usize) -> (Vec<UndoRecord>, bool) {
        let mut matching = self
            .records
            .iter()
            .rev()
            .filter(|record| record.repo_id == repo_id);
        let page: Vec<UndoRecord> = matching.clone().take(limit).cloned().collect();
        (page, matching.nth(limit).is_some())
    }

    /// Appends a record and prunes when the file outgrows the retention caps.
    pub fn append(
        &mut self,
        path: &Path,
        record: UndoRecord,
        now_ms: i64,
    ) -> Result<(), OplogError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let line =
            serde_json::to_string(&record).map_err(|error| OplogError::Parse(error.to_string()))?;
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        writeln!(file, "{line}")?;
        self.records.push(record);
        let needs_prune = self.records.len() > OPLOG_MAX_ENTRIES
            || self.records.first().is_some_and(|first| {
                now_ms.saturating_sub(first.timestamp_ms) > OPLOG_RETENTION_DAYS * DAY_MS
            });
        if needs_prune {
            self.prune(path, now_ms)?;
        }
        Ok(())
    }

    /// Rewrites the JSONL atomically with the retained window.
    pub fn prune(&mut self, path: &Path, now_ms: i64) -> Result<(), OplogError> {
        self.records.retain(|record| {
            now_ms.saturating_sub(record.timestamp_ms) <= OPLOG_RETENTION_DAYS * DAY_MS
        });
        if self.records.len() > OPLOG_MAX_ENTRIES {
            let drop = self.records.len() - OPLOG_MAX_ENTRIES;
            self.records.drain(0..drop);
        }
        let mut body = String::new();
        for record in &self.records {
            let line = serde_json::to_string(record)
                .map_err(|error| OplogError::Parse(error.to_string()))?;
            body.push_str(&line);
            body.push('\n');
        }
        let temp = temp_path(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&temp, body)?;
        fs::rename(&temp, path)?;
        Ok(())
    }
}

fn temp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(head: &str, branch: &str) -> RefSnapshot {
        RefSnapshot {
            head: Some(head.into()),
            head_ref: Some(format!("refs/heads/{branch}")),
            branches: BTreeMap::from([(branch.to_string(), head.to_string())]),
        }
    }

    #[test]
    fn eligibility_requires_matching_after_state() {
        let before = snapshot("1111", "main");
        let after = snapshot("2222", "main");
        let record = UndoRecord::new(
            UndoKind::Amend,
            "repo",
            before.clone(),
            after.clone(),
            1_000,
        );
        assert_eq!(record.eligibility(&after), UndoEligibility::Allowed);
        assert_eq!(record.eligibility(&before), UndoEligibility::StaleRefs);
        assert_eq!(
            record.eligibility(&snapshot("3333", "main")),
            UndoEligibility::StaleRefs
        );
    }

    #[test]
    fn no_change_is_not_undoable() {
        let snapshot = snapshot("1111", "main");
        let record = UndoRecord::new(UndoKind::Reset, "repo", snapshot.clone(), snapshot, 1_000);
        assert_eq!(
            record.eligibility(&snapshot_ref()),
            UndoEligibility::NoChange
        );
    }

    fn snapshot_ref() -> RefSnapshot {
        RefSnapshot::default()
    }

    #[test]
    fn toast_ttl_is_thirty_seconds() {
        let record = UndoRecord::new(
            UndoKind::Checkout,
            "repo",
            RefSnapshot::default(),
            RefSnapshot::default(),
            10_000,
        );
        assert!(record.toast_available(10_000));
        assert!(record.toast_available(40_000));
        assert!(!record.toast_available(40_001));
    }

    #[test]
    fn rebase_kind_uses_the_wire_tag_the_dto_serializes() {
        // The undo DTO carries the kind as a plain string (advanced.rs
        // `UndoRecordDto::kind` via `undo_kind_str`); the oplog file and the
        // DTO must agree on one spelling, and the UI resolves the label from
        // `label_key`, which `ui/src/i18n/locales/undo.ts` must define.
        assert_eq!(
            serde_json::to_string(&UndoKind::Rebase).unwrap(),
            "\"rebase\""
        );
        assert_eq!(UndoKind::Rebase.label_key(), "undo.rebase");
        assert!(UndoKind::Rebase.is_undoable());
    }

    #[test]
    fn jsonl_roundtrip_and_skip_corrupt_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state/oplog.jsonl");
        let mut oplog = Oplog::load(&path, 1_000).unwrap();
        let record = UndoRecord::new(
            UndoKind::Checkout,
            "repo",
            snapshot("1111", "main"),
            snapshot("2222", "feature"),
            1_000,
        );
        oplog.append(&path, record.clone(), 1_000).unwrap();
        fs::write(
            &path,
            format!("{}\nnot json\n", serde_json::to_string(&record).unwrap()),
        )
        .unwrap();
        let loaded = Oplog::load(&path, 2_000).unwrap();
        assert_eq!(loaded.records.len(), 1);
        assert_eq!(loaded.skipped_lines, 1);
        assert_eq!(loaded.records[0].id, record.id);
    }

    #[test]
    fn retention_drops_old_entries_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("oplog.jsonl");
        let old = UndoRecord::new(
            UndoKind::Rollback,
            "repo",
            snapshot("1", "main"),
            snapshot("2", "main"),
            0,
        );
        let recent = UndoRecord::new(
            UndoKind::Rollback,
            "repo",
            snapshot("2", "main"),
            snapshot("3", "main"),
            500,
        );
        let body = format!(
            "{}\n{}\n",
            serde_json::to_string(&old).unwrap(),
            serde_json::to_string(&recent).unwrap()
        );
        fs::write(&path, body).unwrap();
        let loaded = Oplog::load(&path, OPLOG_RETENTION_DAYS * DAY_MS + 1).unwrap();
        assert_eq!(loaded.records.len(), 1);
        assert_eq!(loaded.records[0].timestamp_ms, 500);
    }

    #[test]
    fn prune_enforces_max_entries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("oplog.jsonl");
        let mut oplog = Oplog::default();
        // One beyond the cap; append triggers pruning.
        for index in 0..=OPLOG_MAX_ENTRIES {
            let record = UndoRecord::new(
                UndoKind::Reset,
                "repo",
                snapshot(&format!("{index}"), "main"),
                snapshot(&format!("{}", index + 1), "main"),
                index as i64,
            );
            oplog.append(&path, record, index as i64).unwrap();
        }
        assert_eq!(oplog.records.len(), OPLOG_MAX_ENTRIES);
        let reloaded = Oplog::load(&path, OPLOG_MAX_ENTRIES as i64).unwrap();
        assert_eq!(reloaded.records.len(), OPLOG_MAX_ENTRIES);
        assert!(reloaded.records.first().unwrap().timestamp_ms >= 1);
    }

    #[test]
    fn unknown_schema_lines_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("oplog.jsonl");
        let mut value = serde_json::to_value(UndoRecord::new(
            UndoKind::Checkout,
            "repo",
            snapshot("1", "main"),
            snapshot("2", "main"),
            10,
        ))
        .unwrap();
        value["schemaVersion"] = serde_json::json!(99);
        fs::write(&path, format!("{value}\n")).unwrap();
        let loaded = Oplog::load(&path, 20).unwrap();
        assert!(loaded.records.is_empty());
        assert_eq!(loaded.skipped_lines, 1);
    }

    #[test]
    fn summary_oid_abridges_by_chars_not_bytes() {
        // The rebase lane parks `summary_oid(upstream)` (router `start_rebase`);
        // the width must come from the shared const and the slicing must count
        // CHARS — a byte slice at 8 would land mid-codepoint on a non-ASCII oid
        // string and panic the recording path.
        let hex = "0123456789abcdef0123456789abcdef01234567";
        let abridged = summary_oid(hex);
        assert_eq!(abridged, "01234567");
        assert_eq!(abridged.len(), UNDO_SUMMARY_HASH_LEN);

        // Shorter than the window: passed through untouched, no padding.
        assert_eq!(summary_oid("abc"), "abc");
        assert_eq!(summary_oid(""), "");

        // Multibyte prefix: char-wise taking means no panic and an exact width.
        let wide = summary_oid("变基abcdef0123456789");
        assert_eq!(wide.chars().count(), UNDO_SUMMARY_HASH_LEN);
        assert_eq!(wide, "变基abcdef");

        // The router compares this against `UndoRecordDto::summary` verbatim, so
        // the function must stay deterministic across calls.
        assert_eq!(summary_oid(hex), abridged);
    }

    #[test]
    fn for_repo_pages_newest_first_and_names_the_cut() {
        // The 「操作历史」 dialog prints its truncation sentence from this flag, so the
        // three shapes that decide whether a user is told the list is partial all have
        // to hold: a page that is short of the log (complete), a page exactly as deep
        // as the log (complete — the shape a `len == limit` guess would get wrong), and
        // a page with a record left behind (cut). Records are interleaved across two
        // repositories because `for_repo` filters while paging: a per-repo page count
        // computed before filtering would report the other repository's overflow.
        let mut oplog = Oplog::default();
        for index in 0..5 {
            let repo = if index % 2 == 0 { "a" } else { "b" };
            oplog.records.push(UndoRecord::new(
                UndoKind::Reset,
                repo,
                snapshot(&format!("{index}"), "main"),
                snapshot(&format!("{}", index + 1), "main"),
                index,
            ));
        }

        let (page, has_more) = oplog.for_repo("a", 2);
        assert_eq!(
            page.iter().map(|r| r.timestamp_ms).collect::<Vec<_>>(),
            vec![4, 2],
            "the page is newest-first, like the other history reads"
        );
        assert!(has_more, "record 0 belongs to 「a」 and was left behind");

        let (page, has_more) = oplog.for_repo("a", 3);
        assert_eq!(page.len(), 3);
        assert!(
            !has_more,
            "a page exactly as deep as the log is complete, not truncated"
        );

        let (page, has_more) = oplog.for_repo("b", 10);
        assert_eq!(page.len(), 2);
        assert!(
            !has_more,
            "a page deeper than the log asks for nothing extra"
        );

        let (page, has_more) = oplog.for_repo("missing", 10);
        assert!(page.is_empty());
        assert!(
            !has_more,
            "an empty answer must not claim a continuation the empty state contradicts"
        );
    }

    #[test]
    fn rebase_record_eligibility_tracks_the_after_snapshot() {
        // `eligibility_of` builds on this per-record answer before its Rebase
        // pause guard runs; pin the ref-matching half for the Rebase kind
        // specifically, including the short branch names the router's
        // `ref_snapshot` actually produces (not `refs/heads/...`).
        let after = RefSnapshot {
            head: Some("2222".into()),
            head_ref: Some("main".into()),
            branches: BTreeMap::from([("main".to_string(), "2222".to_string())]),
        };
        let before = RefSnapshot {
            head: Some("1111".into()),
            head_ref: Some("main".into()),
            branches: BTreeMap::from([("main".to_string(), "1111".to_string())]),
        };
        let record = UndoRecord::new(UndoKind::Rebase, "repo", before.clone(), after.clone(), 1);

        assert_eq!(record.eligibility(&after), UndoEligibility::Allowed);
        // HEAD moved off the record.
        let mut moved_head = after.clone();
        moved_head.head = Some("3333".into());
        assert_eq!(record.eligibility(&moved_head), UndoEligibility::StaleRefs);
        // HEAD detached where the record says a branch.
        let mut detached = after.clone();
        detached.head_ref = None;
        assert_eq!(record.eligibility(&detached), UndoEligibility::StaleRefs);
        // The branch advanced under an otherwise-matching HEAD.
        let mut drifted = after.clone();
        drifted
            .branches
            .insert("main".to_string(), "4444".to_string());
        assert_eq!(record.eligibility(&drifted), UndoEligibility::StaleRefs);
        // An abort-shaped record (nothing moved) is NoChange, not undoable.
        let noop = UndoRecord::new(UndoKind::Rebase, "repo", before.clone(), before, 2);
        assert_eq!(noop.eligibility(&after), UndoEligibility::NoChange);
    }
}
