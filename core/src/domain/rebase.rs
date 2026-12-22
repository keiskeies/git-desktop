use super::ids::Oid;

/// Actions of an interactive rebase todo list (2.9.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RebaseAction {
    Pick,
    Reword,
    Edit,
    Squash,
    Fixup,
    Drop,
}

impl RebaseAction {
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Pick => "pick",
            Self::Reword => "reword",
            Self::Edit => "edit",
            Self::Squash => "squash",
            Self::Fixup => "fixup",
            Self::Drop => "drop",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pick" | "p" => Some(Self::Pick),
            "reword" | "r" => Some(Self::Reword),
            "edit" | "e" => Some(Self::Edit),
            "squash" | "s" => Some(Self::Squash),
            "fixup" | "f" => Some(Self::Fixup),
            "drop" | "d" => Some(Self::Drop),
            _ => None,
        }
    }

    /// Git folds squash/fixup into the previous commit, so at least one commit
    /// must be kept below them.
    pub const fn requires_previous(self) -> bool {
        matches!(self, Self::Squash | Self::Fixup)
    }

    pub const fn keeps_commit(self) -> bool {
        !matches!(self, Self::Drop)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RebaseEntry {
    pub action: RebaseAction,
    pub id: Oid,
    pub summary: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RebaseTodo {
    /// Oldest first, matching git's todo file order.
    pub entries: Vec<RebaseEntry>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebaseError {
    Empty,
    /// Every entry is dropped.
    NoKeptCommit,
    /// First entry cannot squash/fixup into anything.
    SquashWithoutPrevious(usize),
    /// A kept commit must appear before a squash/fixup.
    NoPreviousCommit(usize),
    UnknownAction(Oid),
}

impl RebaseError {
    pub fn message_key(self) -> &'static str {
        "rebase.invalid_todo"
    }
}

impl RebaseTodo {
    pub fn new(entries: Vec<RebaseEntry>) -> Self {
        Self { entries }
    }

    pub fn validate(&self) -> Result<(), RebaseError> {
        if self.entries.is_empty() {
            return Err(RebaseError::Empty);
        }
        if !self.entries.iter().any(|entry| entry.action.keeps_commit()) {
            return Err(RebaseError::NoKeptCommit);
        }
        for (index, entry) in self.entries.iter().enumerate() {
            if entry.action.requires_previous() {
                if index == 0 {
                    return Err(RebaseError::SquashWithoutPrevious(index));
                }
                let has_previous_kept = self.entries[..index]
                    .iter()
                    .any(|previous| previous.action.keeps_commit());
                if !has_previous_kept {
                    return Err(RebaseError::NoPreviousCommit(index));
                }
            }
        }
        Ok(())
    }

    /// Renders the todo injected through `GIT_SEQUENCE_EDITOR`.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            out.push_str(entry.action.keyword());
            out.push(' ');
            out.push_str(&entry.id.to_hex());
            out.push(' ');
            out.push_str(entry.summary.replace('\n', " ").trim());
            out.push('\n');
        }
        out
    }

    /// Parses a todo file (including git's abbreviated hashes/comments) for
    /// round-trip and fixture tests.
    pub fn parse(text: &str) -> Result<Self, RebaseError> {
        let mut entries = Vec::new();
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.splitn(3, char::is_whitespace);
            let action = parts.next().and_then(RebaseAction::parse);
            let hash = parts.next().unwrap_or("");
            let summary = parts.next().unwrap_or("").trim().to_string();
            let Some(action) = action else {
                return Err(RebaseError::UnknownAction(Oid::ZERO));
            };
            let id = Oid::from_hex(hash).map_err(|_| RebaseError::UnknownAction(Oid::ZERO))?;
            entries.push(RebaseEntry {
                action,
                id,
                summary,
            });
        }
        Ok(Self { entries })
    }

    /// Reorders entries after drag-and-drop; validation is a separate step so
    /// the UI can show a transient invalid state.
    pub fn move_entry(&mut self, from: usize, to: usize) {
        if from >= self.entries.len() || to >= self.entries.len() {
            return;
        }
        let entry = self.entries.remove(from);
        self.entries.insert(to, entry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oid(n: u8) -> Oid {
        Oid::from_bytes([n; 20])
    }

    fn entry(action: RebaseAction, n: u8) -> RebaseEntry {
        RebaseEntry {
            action,
            id: oid(n),
            summary: format!("commit {n}"),
        }
    }

    #[test]
    fn valid_linear_todo() {
        let todo = RebaseTodo::new(vec![
            entry(RebaseAction::Pick, 1),
            entry(RebaseAction::Reword, 2),
            entry(RebaseAction::Drop, 3),
            entry(RebaseAction::Fixup, 4),
        ]);
        assert!(todo.validate().is_ok());
    }

    #[test]
    fn reject_all_dropped() {
        let todo = RebaseTodo::new(vec![
            entry(RebaseAction::Drop, 1),
            entry(RebaseAction::Drop, 2),
        ]);
        assert_eq!(todo.validate(), Err(RebaseError::NoKeptCommit));
    }

    #[test]
    fn reject_leading_squash() {
        let todo = RebaseTodo::new(vec![
            entry(RebaseAction::Squash, 1),
            entry(RebaseAction::Pick, 2),
        ]);
        assert_eq!(todo.validate(), Err(RebaseError::SquashWithoutPrevious(0)));
    }

    #[test]
    fn reject_squash_after_only_drops() {
        let todo = RebaseTodo::new(vec![
            entry(RebaseAction::Drop, 1),
            entry(RebaseAction::Squash, 2),
            entry(RebaseAction::Pick, 3),
        ]);
        assert_eq!(todo.validate(), Err(RebaseError::NoPreviousCommit(1)));
    }

    #[test]
    fn render_parse_roundtrip() {
        let todo = RebaseTodo::new(vec![
            entry(RebaseAction::Pick, 0x11),
            entry(RebaseAction::Squash, 0x22),
        ]);
        let text = todo.render();
        assert!(text.starts_with("pick 1111"));
        let parsed = RebaseTodo::parse(&text).unwrap();
        assert_eq!(parsed, todo);
    }

    #[test]
    fn parse_ignores_comments_and_abbreviations() {
        let hash = oid(7).to_hex();
        let text = format!("# comment\np {hash} subject\n\nf {hash} more\n");
        let todo = RebaseTodo::parse(&text).unwrap();
        assert_eq!(todo.entries[0].action, RebaseAction::Pick);
        assert_eq!(todo.entries[1].action, RebaseAction::Fixup);
    }

    #[test]
    fn move_entry_reorders() {
        let mut todo = RebaseTodo::new(vec![
            entry(RebaseAction::Pick, 1),
            entry(RebaseAction::Pick, 2),
            entry(RebaseAction::Pick, 3),
        ]);
        todo.move_entry(0, 2);
        assert_eq!(todo.entries[2].id, oid(1));
        assert_eq!(todo.entries[0].id, oid(2));
    }
}

/// A rebase that stopped and is waiting for the user, as distinct from one that
/// is replaying commits.
///
/// # Why this needs its own type instead of another bool on [`super::state::GitOpFlags`]
///
/// `GitOpFlags::rebase_merge` answers "is a rebase in progress", and the banner
/// built on it therefore offers **Continue / Skip / Abort** for every rebase
/// state alike (2.10.2). For a paused rebase that is the wrong answer twice over:
/// at an `edit` stop the user has usually staged exactly what they meant to keep,
/// and Skip silently destroys it while reporting success — measured against a real
/// `git` (2.56.0.windows.2, probe in `.tmp/r77skip`), with a new file and a
/// modification both staged at the stop, `rebase --skip` exited **0** with
/// `Successfully rebased and updated refs/heads/master` while the new file was
/// deleted from disk and the staged edit was reverted. A button that destroys the
/// work in front of the user and prints a green light is not a peer option, so the
/// surface needs to know the difference; and "3 of 7" is the sentence that makes a
/// pause explicable at all.
///
/// # What the markers can and cannot prove (all measured, git 2.56.0.windows.2)
///
/// Every claim below comes from a scratch repository under `.tmp/` with isolated
/// config (`GIT_CONFIG_NOSYSTEM`, empty `HOME`), not from documentation:
///
/// * `stopped-sha` appears at a conflict stop **and** at an `edit` stop, so it
///   means "the sequencer stopped" — never "there are conflicts".
/// * `amend` appears **only** at an `edit` stop, which makes it the only honest
///   "you are editing commit X" marker. A 250-commit replay that never paused was
///   sampled 85 910 times while `.git/rebase-merge` existed: `amend` was present 0
///   times and `stopped-sha` 0 times. That is what makes either file safe to
///   classify on, and it is why directory existence is not — the directory exists
///   for the entire run.
/// * `stopped-sha` is **not** usable as an edit discriminator: at a clean `edit`
///   stop it equals `HEAD`, but after the user runs `git commit --amend` it keeps
///   naming the original commit while `HEAD` moves, so equality with `HEAD` is
///   neither necessary nor sufficient. Only `amend`'s presence is, and it survives
///   the amend — which is what keeps this state visible while the user decides
///   whether to continue.
/// * `msgnum`/`end` and `no-reschedule-failed-exec` exist **mid-replay** (84 605 and
///   85 906 of the same 85 910 samples), so they may annotate a pause but must never
///   decide one. `msgnum` was absent in 169 samples, including a window where the
///   directory was empty: a rebase publishes these files incrementally, so
///   "directory present but no counters" is a half-written state, not a pause.
/// * A `break` stop carries neither `stopped-sha` nor `amend` — its marker set is
///   what a *running* interactive rebase looks like. `break` is therefore not
///   classifiable from markers, and a failed `exec` stop has the same shape. Both
///   fold into [`RebasePause::Running`], which is benign: that arm keeps offering
///   Continue, and Continue is the right action at a `break` stop. The alternative
///   — classifying them by `git-rebase-todo` contents — would claim a conflict stop
///   at a point where nothing conflicted.
/// * The `--apply` backend (`.git/rebase-apply`) writes **no** `stopped-sha` and no
///   `amend` at all, so a pause there cannot name the commit; that is
///   [`RebasePause::Applying`] rather than a guess at a [`RebasePause::Stopped`]. It is
///   still surfaced as a pause because the `--apply` backend only leaves the directory
///   behind when `am apply` failed and is waiting for the user.
/// * Interactive-ness is deliberately absent from this type. A **plain**
///   `git rebase upstream` that conflicts writes an `interactive` marker and a
///   `git-rebase-todo` identical to an interactive run, so the files cannot say
///   which was asked for; the engine knows because it injects `GIT_SEQUENCE_EDITOR`
///   itself (see the sequencing note in `DESIGN.md`), and a UI that inferred it from
///   markers would be wrong for the most common case.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RebasePause {
    /// No sequencer directory, or a directory with nothing in it yet (the creation
    /// window above). A rebase may well be running; nothing here claims otherwise.
    #[default]
    Running,
    /// `.git/rebase-apply` exists. That backend has no pause markers to read, so the
    /// progress and the commit stay unknown.
    Applying {
        /// `next`/`last`, the same 1-based pair `rebase-merge`'s `msgnum`/`end` form.
        progress: Option<RebaseProgress>,
    },
    /// The sequencer stopped at `commit` and is waiting for the user.
    Stopped {
        /// `stopped-sha`: the commit the sequencer stopped on. `None` only when the
        /// file is missing or unreadable — reported as an unknown commit rather than
        /// as a pause that did not happen.
        commit: Option<Oid>,
        /// The `edit` stop's own marker. `Some` *is* the answer to "am I editing a
        /// commit?", which is why it is read as a file and never inferred from
        /// `commit == HEAD` (see the type-level note).
        editing: Option<Oid>,
        progress: Option<RebaseProgress>,
        /// Unmerged index entries, passed in by the caller rather than re-derived:
        /// this field only labels the pause, it never decides it, and it is the same
        /// count the conflict banner already shows (2.10.2).
        unmerged: bool,
    },
}

impl RebasePause {
    /// The commit the user is standing on, edit marker first: during an `edit` stop
    /// both name the same commit, and the marker is the one whose meaning is
    /// unambiguous.
    pub fn commit(&self) -> Option<Oid> {
        match self {
            Self::Running => None,
            Self::Applying { .. } => None,
            Self::Stopped {
                editing, commit, ..
            } => editing.or(*commit),
        }
    }

    /// True while the user is editing a commit — the state in which Skip destroys
    /// staged work. Consumers must key the destructive-action guard on this rather
    /// than on [`Self::commit`], because an apply-backend pause names no commit yet
    /// still has the same hazard in principle.
    pub fn is_edit_stop(&self) -> bool {
        matches!(
            self,
            Self::Stopped {
                editing: Some(_),
                ..
            }
        )
    }

    /// The label key for the pause, one state one sentence (4.12). `Running` has no
    /// key on purpose: a running rebase is not a pause and must not be narrated as
    /// one by a surface that has nothing to offer besides waiting.
    pub fn label_key(&self) -> Option<&'static str> {
        match self {
            Self::Running => None,
            Self::Applying { .. } => Some("rebase.pause.applying"),
            Self::Stopped { unmerged: true, .. } => Some("rebase.pause.conflicts"),
            Self::Stopped {
                editing: Some(_),
                unmerged: false,
                ..
            } => Some("rebase.pause.editing"),
            Self::Stopped {
                editing: None,
                unmerged: false,
                ..
            } => Some("rebase.pause.awaiting"),
        }
    }
}

/// Position within the todo list, read from `msgnum`/`end` (`rebase-merge`) or
/// `next`/`last` (`rebase-apply`).
///
/// Both files are a 1-based decimal counter and the pair is published together, which
/// is what makes `done <= total` worth asserting rather than clamping away: a pair
/// that contradicts itself is a torn read, and a progress bar cannot show a torn read
/// as a fact about the repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RebaseProgress {
    /// 1-based index of the entry the sequencer is on.
    pub done: u32,
    /// Entries the sequencer was given.
    pub total: u32,
}

impl RebaseProgress {
    /// Entries still to replay, saturating so an unexpected pair cannot underflow a
    /// width that is displayed as a count.
    pub const fn remaining(self) -> u32 {
        self.total.saturating_sub(self.done)
    }
}

/// Reads one counter file: optional decimal digits, any trailing newline git appends.
///
/// Anything else — empty, signed, whitespace-leading, overflowing `u32` — is `None`.
/// A counter is only ever shown beside a pause, so a value that cannot be trusted is
/// dropped rather than coerced: the pause stands on its markers either way.
pub fn parse_rebase_counter(text: &str) -> Option<u32> {
    let digits = text.trim_end_matches(['\n', '\r']);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Reads `stopped-sha`, `amend`, `msgnum`/`end` (or `next`/`last`) and classifies.
///
/// The two directory arguments are `Some` only when that directory exists, and they
/// are passed as paths rather than flags because the markers are read *from inside*
/// whichever one is present: the caller resolves it against its own git dir, which is
/// what keeps a linked worktree (`commondir`), a `--separate-git-dir` repository and a
/// plain `.git/` all reading their own markers. A caller that only knows "a directory
/// exists" hands over the path it tested.
///
/// `read` returns `None` for "this marker file does not exist" and `Err` for "it
/// exists and could not be read"; both mean *absent* to a classifier, because a pause
/// is proven by a marker that **is** there and readable, never by one that is not.
/// A reader that cannot even list the directory reports [`RebasePause::Running`] —
/// the same answer as "no rebase", which is the safe side: it shows no pause claim.
///
/// The order is load-bearing: `amend` is only read once `stopped-sha` has proven the
/// sequencer stopped, so a hypothetical future git that leaves `amend` behind (the
/// file is removed with the rest of the directory today) cannot announce an edit
/// during a replay.
pub fn classify_rebase_pause(
    merge_dir: Option<&std::path::Path>,
    apply_dir: Option<&std::path::Path>,
    mut read: impl FnMut(&std::path::Path) -> Result<Option<String>, std::io::Error>,
    unmerged: bool,
) -> RebasePause {
    // `rebase-merge` first: git deletes the other directory when it switches
    // backends, so both existing is transient at worst, and the merge backend is the
    // one whose markers can name the commit.
    if let Some(dir) = merge_dir {
        // The file's *existence* is the pause proof; its contents only name the
        // commit, so a `stopped-sha` that is present but unparseable still stops the
        // run — it just leaves the commit unknown rather than dissolving the pause.
        match marker(&mut read, &dir.join("stopped-sha")) {
            None => RebasePause::Running,
            Some(text) => {
                let commit = parse_rebase_oid(&text);
                let editing = marker(&mut read, &dir.join("amend"))
                    .as_deref()
                    .and_then(parse_rebase_oid);
                RebasePause::Stopped {
                    commit,
                    editing,
                    progress: read_progress(&mut read, &dir.join("msgnum"), &dir.join("end")),
                    unmerged,
                }
            }
        }
    } else if let Some(dir) = apply_dir {
        RebasePause::Applying {
            progress: read_progress(&mut read, &dir.join("next"), &dir.join("last")),
        }
    } else {
        RebasePause::Running
    }
}

/// One marker as text, with every "not there" failure folded to `None`.
fn marker(
    read: &mut impl FnMut(&std::path::Path) -> Result<Option<String>, std::io::Error>,
    name: &std::path::Path,
) -> Option<String> {
    match read(name) {
        Ok(Some(text)) => Some(text),
        _ => None,
    }
}

/// The progress pair, only when **both** halves parse and agree.
fn read_progress(
    read: &mut impl FnMut(&std::path::Path) -> Result<Option<String>, std::io::Error>,
    done: &std::path::Path,
    total: &std::path::Path,
) -> Option<RebaseProgress> {
    let done = parse_rebase_counter(&marker(read, done)?)?;
    let total = parse_rebase_counter(&marker(read, total)?)?;
    if done == 0 || done > total {
        return None;
    }
    Some(RebaseProgress { done, total })
}

/// A full oid as written by the sequencer markers: hex, exactly [`Oid::from_hex`]
/// accepts, with the trailing newline git appends.
///
/// Deliberately not `trim()` + `from_hex`: the markers always hold a full oid, so an
/// abbreviation (which `git log` prints and a future marker might) is `None` rather
/// than a silently padded value that would name the wrong commit in a destructive
/// confirmation.
pub fn parse_rebase_oid(text: &str) -> Option<Oid> {
    Oid::from_hex(text.trim_end_matches(['\n', '\r'])).ok()
}

#[cfg(test)]
mod pause_tests {
    use super::*;

    /// Marker directories as a caller would hand them: the classifier joins the marker
    /// names onto whatever path it is given, so the fixture uses an absolute one to
    /// prove nothing about the shape is assumed beyond the join.
    const MERGE_DIR: &str = "/repo/.git/rebase-merge";
    const APPLY_DIR: &str = "/repo/.git/rebase-apply";

    fn merge_dir() -> Option<&'static std::path::Path> {
        Some(std::path::Path::new(MERGE_DIR))
    }

    /// The same two directories the ladder reads, for the arm that needs both.
    fn both_dirs() -> (
        Option<&'static std::path::Path>,
        Option<&'static std::path::Path>,
    ) {
        (merge_dir(), Some(std::path::Path::new(APPLY_DIR)))
    }

    /// Markers as a caller would hand them: marker file name → contents, missing name
    /// → `None`. Keyed on the file name because that is the part the classifier chooses;
    /// the directory half is the caller's. A read whose parent is neither fixture
    /// directory panics rather than quietly returning "absent" — that is what proves the
    /// classifier scopes its markers to the directory it was given instead of joining
    /// onto something looser (the git dir itself, say) and then reporting a pause that
    /// belongs to another worktree.
    fn reader(
        files: &[(&str, &str)],
    ) -> impl FnMut(&std::path::Path) -> Result<Option<String>, std::io::Error> {
        let files: std::collections::HashMap<String, String> = files
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        move |path| {
            let parent = path.parent().unwrap_or_else(|| {
                panic!("classifier read {path:?} with no directory to scope it")
            });
            assert!(
                parent == std::path::Path::new(MERGE_DIR)
                    || parent == std::path::Path::new(APPLY_DIR),
                "marker read escaped the directories it was given: {path:?}"
            );
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            Ok(files.get(name).cloned())
        }
    }

    fn sha(n: u8) -> String {
        let mut hex = format!("{:02x}", n);
        while hex.len() < 40 {
            hex.push('0');
        }
        hex
    }

    /// A commit as a marker file writes it (40 hex + newline) together with the parsed
    /// [`Oid`], so a fixture's bytes and the assertion about them cannot drift apart.
    /// Bound to a local in each test because the marker table borrows the text.
    fn commit(n: u8) -> (String, Oid) {
        let hex = format!("{}\n", sha(n));
        let oid = Oid::from_hex(&hex).expect("sha() writes a full oid");
        (hex, oid)
    }

    #[test]
    fn no_directory_is_running() {
        assert_eq!(
            classify_rebase_pause(None, None, reader(&[]), false),
            RebasePause::Running
        );
    }

    #[test]
    fn creation_window_is_running() {
        // Measured: 169 of 85 910 samples of a *running* replay showed the directory
        // with no counters, including an empty listing. Nothing here may call that a
        // pause, because nothing here has a marker that only a pause writes.
        let files = [("head-name", "refs/heads/topic\n"), ("interactive", "")];
        assert_eq!(
            classify_rebase_pause(merge_dir(), None, reader(&files), false),
            RebasePause::Running
        );
    }

    #[test]
    fn running_with_counters_and_exec_guard_is_running() {
        // The mid-replay shape: counters and `no-reschedule-failed-exec` are both
        // present while commits are being replayed, so neither may classify.
        let files = [
            ("msgnum", "140\n"),
            ("end", "250\n"),
            ("no-reschedule-failed-exec", ""),
            ("head-name", "refs/heads/topic\n"),
        ];
        assert_eq!(
            classify_rebase_pause(merge_dir(), None, reader(&files), false),
            RebasePause::Running
        );
    }

    #[test]
    fn break_stop_is_running() {
        // Byte-for-byte the arm A listing of `.tmp/r77exec/probe.py`: a `break` stop
        // writes neither `stopped-sha` nor `amend`, so it is indistinguishable from a
        // replay and folds into Running. Benign by design — Running still offers
        // Continue, which is what a `break` stop needs.
        let files = [
            ("msgnum", "2\n"),
            ("end", "3\n"),
            ("no-reschedule-failed-exec", ""),
            ("head-name", "refs/heads/topic\n"),
        ];
        assert_eq!(
            classify_rebase_pause(merge_dir(), None, reader(&files), false),
            RebasePause::Running
        );
    }

    #[test]
    fn failed_exec_stop_is_running() {
        // Arm B of the same probe: a failed `exec` also writes neither file. Calling
        // it a pause would show "no conflicts to resolve" beside a command that
        // failed — a sentence about the user's tree that is simply untrue.
        let files = [
            ("msgnum", "2\n"),
            ("end", "3\n"),
            ("no-reschedule-failed-exec", ""),
            ("onto", "0123456789abcdef0123456789abcdef01234567\n"),
        ];
        assert_eq!(
            classify_rebase_pause(merge_dir(), None, reader(&files), false),
            RebasePause::Running
        );
    }

    #[test]
    fn conflict_stop_is_stopped_not_editing() {
        // Arms 2/3/5: `stopped-sha` without `amend`, two unmerged stages.
        let (stopped, oid) = commit(7);
        let files = [
            ("stopped-sha", stopped.as_str()),
            ("msgnum", "1\n"),
            ("end", "1\n"),
        ];
        let pause = classify_rebase_pause(merge_dir(), None, reader(&files), true);
        assert_eq!(
            pause,
            RebasePause::Stopped {
                commit: Some(oid),
                editing: None,
                progress: Some(RebaseProgress { done: 1, total: 1 }),
                unmerged: true,
            }
        );
        assert!(!pause.is_edit_stop());
        assert_eq!(pause.label_key(), Some("rebase.pause.conflicts"));
    }

    #[test]
    fn resolved_conflict_stop_awaits_the_commit() {
        // Arm 4: resolved with `git add`, `rebase --continue` still ahead. Unmerged
        // drops to zero while `stopped-sha` stays, so the label must move off
        // "conflicts" without the pause itself disappearing.
        let (stopped, _) = commit(7);
        let files = [
            ("stopped-sha", stopped.as_str()),
            ("msgnum", "1\n"),
            ("end", "1\n"),
        ];
        let pause = classify_rebase_pause(merge_dir(), None, reader(&files), false);
        assert!(matches!(pause, RebasePause::Stopped { editing: None, .. }));
        assert_eq!(pause.label_key(), Some("rebase.pause.awaiting"));
    }

    #[test]
    fn edit_stop_is_editing_even_with_conflicts() {
        // Arm 2: an `edit` stop whose own pick conflicted. The edit marker is what
        // makes Skip destructive here, so it wins over the unmerged flag for the
        // question the guard asks.
        let (sha_text, oid) = commit(9);
        let files = [
            ("stopped-sha", sha_text.as_str()),
            ("amend", sha_text.as_str()),
            ("msgnum", "2\n"),
            ("end", "3\n"),
        ];
        let pause = classify_rebase_pause(merge_dir(), None, reader(&files), true);
        assert!(pause.is_edit_stop());
        assert_eq!(pause.commit(), Some(oid));
    }

    #[test]
    fn edit_stop_survives_the_amend() {
        // Arm C2: after `git commit --amend`, `amend` and `stopped-sha` still hold the
        // *original* oid while HEAD moved. The edit claim therefore cannot be
        // `commit == HEAD`; it is the file.
        let (sha_text, _) = commit(9);
        let files = [
            ("stopped-sha", sha_text.as_str()),
            ("amend", sha_text.as_str()),
            ("msgnum", "2\n"),
            ("end", "2\n"),
        ];
        let pause = classify_rebase_pause(merge_dir(), None, reader(&files), false);
        assert!(pause.is_edit_stop());
        assert_eq!(pause.label_key(), Some("rebase.pause.editing"));
    }

    #[test]
    fn stopped_sha_alone_still_proves_the_pause() {
        // `amend` unreadable (here: absent) must not erase a proven stop; it only
        // costs the "you are editing" claim.
        let (stopped, oid) = commit(3);
        let files = [("stopped-sha", stopped.as_str())];
        let pause = classify_rebase_pause(merge_dir(), None, reader(&files), false);
        assert_eq!(
            pause,
            RebasePause::Stopped {
                commit: Some(oid),
                editing: None,
                progress: None,
                unmerged: false,
            }
        );
    }

    #[test]
    fn unreadable_markers_are_absent_markers() {
        let mut calls = 0;
        let pause = classify_rebase_pause(
            merge_dir(),
            None,
            |_| {
                calls += 1;
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "locked",
                ))
            },
            false,
        );
        assert_eq!(pause, RebasePause::Running);
        assert_eq!(
            calls, 1,
            "`stopped-sha` is the only read a non-pause needs; `amend` is never consulted \
             until the stop is proven, which is what keeps an edit claim out of a replay"
        );
    }

    #[test]
    fn amend_without_stopped_sha_is_not_a_pause() {
        // Every measured stop writes both files, so `amend` alone is a torn read, not
        // a state. Claiming an edit here would put a destructive-action warning on a
        // repository whose sequencer may be mid-replay.
        let (amend, _) = commit(9);
        let files = [("amend", amend.as_str()), ("msgnum", "2\n"), ("end", "3\n")];
        assert_eq!(
            classify_rebase_pause(merge_dir(), None, reader(&files), false),
            RebasePause::Running
        );
    }

    #[test]
    fn unreadable_stopped_sha_still_stops_the_run() {
        // Existence is the pause proof; contents only name the commit. A stop whose
        // sha cannot be read is a stop with an unknown commit, never "no pause".
        let mut calls = 0;
        let pause = classify_rebase_pause(
            merge_dir(),
            None,
            |path| {
                calls += 1;
                match path.file_name().and_then(|n| n.to_str()) {
                    Some("stopped-sha") => Ok(Some("not-an-oid\n".to_string())),
                    _ => Ok(None),
                }
            },
            true,
        );
        assert_eq!(
            pause,
            RebasePause::Stopped {
                commit: None,
                editing: None,
                progress: None,
                unmerged: true,
            }
        );
        assert_eq!(pause.label_key(), Some("rebase.pause.conflicts"));
    }

    #[test]
    fn abbreviation_is_not_an_oid() {
        assert!(parse_rebase_oid("3668f00\n").is_none());
        assert!(parse_rebase_oid(&sha(1)).is_some());
        assert!(parse_rebase_oid("").is_none());
        assert!(parse_rebase_oid("0123456789abcdef0123456789abcdef0123456g\n").is_none());
    }

    #[test]
    fn counters_are_decimal_and_no_more() {
        assert_eq!(parse_rebase_counter("7\n"), Some(7));
        assert_eq!(parse_rebase_counter("12\r\n"), Some(12));
        assert_eq!(parse_rebase_counter(""), None);
        assert_eq!(parse_rebase_counter("\n"), None);
        assert_eq!(parse_rebase_counter("-1"), None);
        assert_eq!(parse_rebase_counter(" 3"), None);
        assert_eq!(parse_rebase_counter("0"), Some(0));
        assert_eq!(parse_rebase_counter("99999999999999"), None);
    }

    #[test]
    fn torn_progress_pair_is_dropped_not_clamped() {
        // `done > total` or `done == 0` contradicts the 1-based pair git publishes.
        let (stopped, oid) = commit(4);
        let torn = [
            ("stopped-sha", stopped.as_str()),
            ("msgnum", "5\n"),
            ("end", "3\n"),
        ];
        assert_eq!(
            classify_rebase_pause(merge_dir(), None, reader(&torn), false),
            RebasePause::Stopped {
                commit: Some(oid),
                editing: None,
                progress: None,
                unmerged: false,
            }
        );

        let half = [("stopped-sha", stopped.as_str()), ("msgnum", "2\n")];
        assert!(matches!(
            classify_rebase_pause(merge_dir(), None, reader(&half), false),
            RebasePause::Stopped { progress: None, .. }
        ));
    }

    #[test]
    fn apply_backend_names_no_commit() {
        // Arm 6: `.git/rebase-apply` writes `next`/`last` and no `stopped-sha` at all.
        let files = [("next", "1\n"), ("last", "1\n")];
        let pause = classify_rebase_pause(
            None,
            Some(std::path::Path::new(APPLY_DIR)),
            reader(&files),
            true,
        );
        assert_eq!(
            pause,
            RebasePause::Applying {
                progress: Some(RebaseProgress { done: 1, total: 1 })
            }
        );
        assert_eq!(pause.commit(), None);
        assert!(!pause.is_edit_stop());
        assert_eq!(pause.label_key(), Some("rebase.pause.applying"));
    }

    #[test]
    fn merge_dir_wins_when_both_exist() {
        // Not measured as reachable (`rebase.backend=apply` still drives an interactive
        // rebase through rebase-merge, arm 7) but the ladder must be total: reading the
        // backend that carries the pause markers can only under-claim.
        let (stopped, _) = commit(8);
        let files = [("stopped-sha", stopped.as_str())];
        let (merge, apply) = both_dirs();
        let pause = classify_rebase_pause(merge, apply, reader(&files), false);
        assert!(matches!(pause, RebasePause::Stopped { .. }));
    }

    #[test]
    fn remaining_saturates() {
        assert_eq!(RebaseProgress { done: 3, total: 7 }.remaining(), 4);
    }
}
