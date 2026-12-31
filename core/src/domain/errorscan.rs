//! System-git failure classification (DESIGN.md 2.10.4 预检失败 → 不发命令 /
//! failure-mode catalogue).
//!
//! The CLI adapter ([`crate::adapters::cli`] on the real crate path) shells out
//! to system `git` and, when a command fails, currently surfaces raw stderr as
//! the error context. DESIGN.md 2.10.4 requires user-facing failures to be
//! *classified* into a closed set so the UI can render a localized message and a
//! concrete recovery action. This module owns that classification: it turns
//! `(exit_code, stderr)` into a typed [`Diagnosis`]. Pure domain code: std-only,
//! no `ApiError`, no I/O, no async.
//!
//! # Evidence base
//! Every rule below is driven by verbatim stderr captured from real runs into
//! `.tmp/errcap/corpus.txt` and its follow-up `.tmp/errcap/corpus5.txt` (git
//! 2.56.0.windows.2, `LC_ALL=C`, 154 blocks together — 114 + 40, one block per
//! scenario id). The adapter pins `LC_ALL=C`/`LANG=C` so the English wording is
//! stable. corpus5 (ids prefixed `s1_`–`s5_`) closed the three biggest evidence
//! gaps of the first pass: HTTPS credential refusals, cherry-pick/revert
//! refusals outside a rebase, and the Windows file-busy shapes; the UNMEASURED
//! list at the bottom of `classify` records what *still* has no capture, and the
//! corpus-derived byte statistics in [`MAX_CAPTURED_STDERR`] were re-measured
//! over both files by `.tmp/errcap/measure5.py`. Several corpus ids do *not*
//! match what was actually captured (the capture script's intent diverged from
//! the result); this module classifies the text the corpus *does* contain and
//! names the mismatch in the variant doc. A wrong-but-confident classifier is
//! worse than an unknown, so anything not evidenced falls into
//! [`Diagnosis::Unknown`].
//!
//! Several DESIGN.md 2.10.4 rows have **no measured evidence at all** and are
//! therefore deliberately absent here; each is recorded as an `// UNMEASURED:`
//! note at the bottom of `classify`.
//!
//! # Relation to the adapter's marker lists (no duplication)
//! `adapters/cli.rs` already owns the sync-lane *error-code* decision: its
//! `AUTH_MARKERS`/`NETWORK_MARKERS` feed `classify_push_error`/`classify_fetch_error`/
//! `classify_pull_error`/`classify_clone_error`, which pick the per-command
//! `E_*_AUTH` / `E_*_NETWORK` / `E_*_FAILED` code *before* this module is ever
//! consulted. This module complements that lane instead of re-deciding it:
//! - it is command-neutral (it never learns which git subcommand ran), so its
//!   [`Diagnosis::TransportFailure`] deliberately does not split auth from
//!   network — the adapter did that, and re-deciding it here from a weaker
//!   command-free view would contradict the adapter's codes;
//! - one state crosses the boundary in the other direction: the credential
//!   helper failing to run ([`credential_helper_failure`] /
//!   [`Diagnosis::CredentialHelperFailed`]) is decided here and the adapter's
//!   four sync classifiers consult it *before* their `AUTH_MARKERS`, because the
//!   helper's stderr closes with the same `could not read Username …` line that
//!   marker list reads as a refused credential;
//! - it covers every *other* CLI failure the adapter only wraps in generic
//!   `E_GIT_FAILED` (locks, identity, unmerged state, pathspec, hooks, …);
//! - it adds the recovery descriptor the adapter's flat codes do not carry.
//!   It also does not duplicate the checkout *pre-check*: [`crate::domain::checkout`]
//!   analyses the worktree before sending a command; [`Diagnosis::CheckoutBlocked`]
//!   is the after-the-fact net for the race where the command was actually run.

use std::borrow::Cow;

/// Ceiling on how many stderr bytes an unrecognized diagnosis may carry.
///
/// Basis: measured over all 154 blocks of `.tmp/errcap/corpus.txt` +
/// `.tmp/errcap/corpus5.txt` by `.tmp/errcap/measure5.py` (2026-12 re-measure
/// after corpus5), the largest single stderr is 1 152 bytes (`longpaths_add`,
/// dominated by one repeated pathological directory name, not by information)
/// and the runner-up is 1 123 bytes (`longpath_exist_add_false`, same shape);
/// the longest stderr that is *not* a long-path echo is 1 077 bytes
/// (`s3_update_init_missing`, the submodule clone that retried the same failure
/// twice), ahead of the previous non-long-path maximum 947
/// (`ssh_changed_host_key`). corpus5's own longest is that same 1 077, so no new
/// scenario changes the ceiling. Counts include the trailing newline git writes,
/// i.e. the bytes as they reach [`GitFailure::stderr`]. 2 048 is the next power
/// of two above the measured maximum, so every measured scenario survives the
/// clip intact while the payload travelling inside an IPC error frame stays
/// bounded — the same bounding argument `MAX_BLOCKED_PATHS` makes for the
/// checkout dialog (checkout.rs): a pathological repository must not turn one
/// routine failure into a megabyte of toast text. Clipping happens on a `char`
/// boundary.
pub const MAX_CAPTURED_STDERR: usize = 2048;

/// Exit code of a merge/rebase/pull that stopped on conflicts.
///
/// Basis: `adapters/cli.rs` `EXIT_CONFLICT` documents "git pull exits 1 when the
/// merge/rebase stopped on conflicts: a normal outcome, not a failure (2.10.1)",
/// and the corpus measured exactly that shape (`merge_conflict`: rc 1, empty
/// stderr). Only *with empty stderr and conflict text on stdout* may the code
/// carry that meaning: rc 1 with empty stderr is also what `git commit` prints
/// when there is simply nothing to do (`rebase_clean_commit`,
/// `perm_ro_index_commit` — measured rc 1, empty stderr), and what a sequencer
/// left with a clean index prints (`rebase_clean_pull`, rc 1 with its own
/// detached-HEAD text). Rule 24 therefore reads stdout to tell the two apart and
/// falls through to `Unknown` rather than guessing; the text rules all sit above
/// it (`precommit_fail` is rc 1 with arbitrary hook text).
const EXIT_STOPPED_ON_CONFLICT: i32 = 1;

/// Exit code of a child killed by SIGSEGV (128 + 11).
///
/// Basis: `lfs_missing` measured rc 139 with empty stderr — the value unix
/// convention assigns to 128 + SIGSEGV(11); on this capture host the missing
/// `git-lfs` filter surfaced through exactly that code. A crash is representable
/// as a diagnosis, but nothing safe can be retried automatically.
const EXIT_SIGSEGV: i32 = 139;

/// Raw result of one system-`git` invocation, as the adapter hands it over.
///
/// The adapter passes bytes so it never has to parse anything; the lossy decode
/// mirrors `adapters/cli.rs`'s `decode_locale` step (stderr is already decoded
/// there today — the byte constructor exists so the gix/git2 lanes can hand over
/// raw captures unchanged). `stdout` is not decoration: four of the most
/// user-visible rc-1 shapes (`merge_conflict`, the rebase stop, a commit on a
/// clean tree, and a commit with changes left unstaged) report their whole
/// explanation on stdout with *empty stderr*, so the exit code and stderr
/// together cannot tell a conflict from a no-op — see rules 27/28 and
/// [`Diagnosis::NothingToCommit`]. A lane that has no stdout leaves `None`,
/// which keeps those two rules silent rather than guessing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitFailure<'a> {
    pub exit_code: i32,
    pub stderr: Cow<'a, str>,
    pub stdout: Option<&'a [u8]>,
}

impl<'a> GitFailure<'a> {
    pub fn new(exit_code: i32, stderr: &'a [u8]) -> Self {
        Self {
            exit_code,
            stderr: String::from_utf8_lossy(stderr),
            stdout: None,
        }
    }

    /// Attaches stdout so rules 27/28 can read the reports git puts there with
    /// empty stderr. Optional by design: a caller that only keeps stderr (the
    /// gix/git2 lanes may) still gets every stderr rule, and only the two
    /// exit-code-driven arms degrade to [`Diagnosis::Unknown`] — a wrong guess
    /// there would show a conflict dialog over a no-op commit.
    pub fn with_stdout(mut self, stdout: &'a [u8]) -> Self {
        self.stdout = Some(stdout);
        self
    }
}

/// What the UI can offer after a classified failure. Each arm is a *button
/// contract*: the action key names the label and the typed payload says what the
/// command layer needs to perform it. Two rules govern who may mint one:
/// - an action is offered only when the measured stderr itself points at it (git's
///   own `Please …`/`git config …` lines), so the button is git's documented
///   remedy rather than a guess;
/// - an action is never offered when the safe move needs a *choice* the user must
///   make with information the failure cannot carry — deleting a `.lock` while git
///   warns "Another git process seems to be running" can corrupt the index, and
///   a reset to a good commit throws away unpushed work. Those arms answer
///   [`Recovery::NoSafeAction`] and let the localized message do the work.
///
/// [`Recovery::RunFsck`] is the one exception to the first rule because it is
/// read-only: for 「对象损坏」 DESIGN.md 2.10.4 lists 「运行 fsck·重新克隆」 and a
/// diagnostic is the only half of that pair safe to automate.
/// [`Recovery::CloneFromOrigin`] is the second half and *not* an exception to
/// either rule: the engine never mints it from `recovery()` (which stays
/// single-valued with [`Recovery::RunFsck`] — fsck first, because it is free,
/// read-only and its verdict is what proves re-clone necessary). It exists so
/// the surface that shows the fsck verdict can offer 「重新克隆」 as the follow-up
/// exit with the engine-owned label and destructiveness flag, on the same
/// contract every other button rides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Recovery {
    /// Show the message and the raw (clipped) text; invent no button.
    NoSafeAction,
    /// "Retry with authentication" — re-run after the credential dialog. Produced
    /// by [`Diagnosis::SshKeyRejected`] (measured `git@github.com: Permission
    /// denied (publickey).`) and [`Diagnosis::CredentialRejected`] (measured
    /// `fatal: Authentication failed for 'https://…'` and
    /// `fatal: could not read Username for 'https://…'`) — both are credential
    /// refusals. The adapter's `AUTH_MARKERS` still own the *per-command*
    /// `E_*_AUTH` code on the sync lane (push/fetch/pull/clone); this arm is the
    /// state answer for every other command that reaches an HTTPS remote.
    RetryWithAuthentication,
    /// Set `setting = value` and re-run the exact command.
    SetConfigAndRetry {
        setting: &'static str,
        value: &'static str,
    },
    /// `git pull` (integrate the remote tip) then push again — offered because
    /// the measured `non_fast_forward` stderr itself instructs: `use 'git pull'
    /// before pushing again`.
    PullThenRetry,
    /// Park the conflicting local changes via the Smart Checkout stash
    /// (`domain::checkout::smart_stash_message`) and re-run the checkout; the
    /// measured refusal text says `Please commit your changes or stash them`.
    StashThenRetry,
    /// Open the identity dialog (the measured refusal prints the exact
    /// `git config --global user.email/user.name` commands).
    SetIdentity,
    /// Open the Manage Remotes dialog — the measured refusal prints
    /// `git remote add <name> <url>` as its own instruction.
    OpenRemoteSetup,
    /// Jump to the conflict banner (DESIGN.md 2.10.2); the resolution UI, not a
    /// button here, owns the actual fixing.
    OpenConflictResolution,
    /// Append the repository's path to the *global* `safe.directory` list, then
    /// re-run. Separate from [`Recovery::SetConfigAndRetry`] because the scope
    /// and the value differ: `core.longpaths` is a repo-level boolean switch,
    /// while ownership trust is a global allow-list that takes the repository
    /// path as its value (`dubious_ownership` measured git printing exactly
    /// `git config --global --add safe.directory <path>`). The path is not
    /// carried here: the command layer already knows which repository it was
    /// asked about, and re-deriving it from git's message would trust parsed
    /// output over the session's own state.
    TrustRepository,
    /// Jump to the in-progress merge/rebase/cherry-pick notice, where *continue*
    /// and *abort* both live. DESIGN.md 2.10.4 asks for 「继续·中止」 as the
    /// recovery for 「操作进行中」 — two verbs, so one button cannot own them;
    /// sending the user to the notice that already offers both is the honest
    /// single action. Measured refusals: `fatal: It seems that there is already
    /// a rebase-merge directory` and `fatal: cannot switch branch while
    /// rebasing`.
    OpenOperationStatus,
    /// Move the blocking untracked files aside, then re-run. Destructive-adjacent
    /// (the measured refusal prints `Please move or remove them before you
    /// switch branches`), so the contract on the UI is a confirmation naming
    /// every path *before* anything is deleted — a plain retry button would
    /// silently discard work the repository has never seen.
    DiscardUntrackedAndRetry,
    /// `git fsck` and show what it reports. Read-only by definition, which is
    /// why it is offered where re-clone is not: DESIGN.md 2.10.4 pairs 「对象损坏」
    /// with 「运行 fsck·重新克隆」, and only the first half is safe to hand the
    /// user as a button. Measured refusals: `fatal: loose object … is corrupt`,
    /// `fatal: packed object … is corrupt`, `pack checksum mismatch`.
    RunFsck,
    /// Open the clone dialog prefilled with the damaged repository's remote —
    /// DESIGN.md 2.10.4 「对象损坏 → 重新克隆」, the second exit, reached only
    /// *after* [`Recovery::RunFsck`] has reported damage. It is never the
    /// automatic `recovery()` of a diagnosis: one diagnosis mints one automatic
    /// action, and fsck is the one that proves this exit is needed.
    ///
    /// The product contract, in full, because a button that deletes is one
    /// comment away from existing: this arm **never deletes or overwrites the
    /// damaged directory**, and the three reasons are load-bearing:
    /// ① a damaged repository can still hold **local-only objects** — commits
    ///    never pushed, stash entries, dangling work — and deleting the folder
    ///    destroys them irreversibly; object corruption disables reads, not the
    ///    possibility of a later surgical `git cat-file`/bundle rescue;
    /// ② the original directory is **diagnostic evidence**: the user may take it
    ///    to support or run a second fsck with different options, and a
    ///    vanished folder cannot be re-interrogated;
    /// ③ a 「fix」 button that silently `rm -rf`s the user's repository is a
    ///    commercial trust disaster no feature is worth.
    /// So the shape is: prefill the clone dialog, touch zero bytes of the
    /// original, and let the user decide where the new copy lands and when (if
    /// ever) the old folder goes. Non-destructive by construction — the only
    /// filesystem write is inside the fresh destination the user picks.
    ///
    /// The remote URL is resolved on the UI side from the `remotes` command,
    /// never guessed by the engine: with several remotes, defaulting to the
    /// first would clone the wrong repository, which is worse than an empty
    /// field the user fills in honestly.
    CloneFromOrigin,
    /// Open the SSH host-key fingerprint dialog (DESIGN.md 2.10.4 「SSH host
    /// key…指纹对话框」, the two cells of the same table row). Shown for both
    /// the never-seen key and the changed key:
    /// comparing the fingerprint the dialog prints is the only safe way through
    /// either, and the changed-key case must never auto-accept. Measured:
    /// `Host key verification failed.` with and without the
    /// `REMOTE HOST IDENTIFICATION HAS CHANGED` banner.
    ReviewHostKey,
    /// Point at the Git LFS installer. DESIGN.md 2.10.4 「LFS 不可用 → 安装
    /// LFS·以指针展示」; the measured refusal is the shell's own
    /// `git-lfs: command not found` inside a failed `lfs` clean/smudge filter.
    /// Installing software is never automatic, so this opens a guidance panel
    /// rather than running anything.
    InstallLfs,
    /// Re-run the exact command unchanged. The one transient cause in the
    /// measured taxonomy: a full disk (`No space left on device`) is fixed
    /// outside git, and git writes refs and the index through a lock-and-rename
    /// that leaves the previous content intact on failure, so the same command
    /// is the correct next step once space exists again. Nothing else gets this
    /// arm — an automatic retry loop is explicitly ruled out by DESIGN.md 2.10.4.
    RetrySameCommand,
    /// `git fetch --unshallow <remote>`: download the history a shallow clone
    /// never fetched, then let the user re-run what failed. DESIGN.md 2.10.4
    /// mints this row as 「浅克隆缺对象 → Fetch --unshallow」, and
    /// [`Diagnosis::PushShallowRejected`] is the only measured text that proves
    /// the diagnosis rather than merely permitting it.
    ///
    /// Non-destructive by construction: unshallow only *adds* objects and refs
    /// (`measured: .tmp/shallowprobe4.sh` — a depth-1 repo became complete, and
    /// its working tree, index and commits were untouched). It is nevertheless
    /// *not* offered automatically, because it is the one recovery whose cost is
    /// unbounded — a `--depth 1` clone of a large repository can be many
    /// gigabytes — so the dialog states that plainly and the user presses the
    /// button. Retry is left to the user rather than chained here: the unshallow
    /// may take minutes, and a dialog that then silently re-runs the push is a
    /// network write nobody confirmed.
    FetchUnshallow,
    /// Open the settings page that reports the signing program, the signing key
    /// and `gpg.format`. DESIGN.md 2.10.4 mints this row as 「签名失败 → 打开签名
    /// 设置·本次不签名（确认）」, and the action is the page rather than a command
    /// because every fix a signing refusal can mean is a *setting*: the program
    /// that will not start (`gpg.program`), the key that is missing or expired
    /// (`user.signingkey`), the format that is not openpgp (`gpg.format`). None of
    /// them is a value this app may write on the user's behalf — choosing a signing
    /// key for somebody is precisely the guess this lane refuses to make (see
    /// [`crate::domain::gpg`]'s key-selection rule), so the button navigates and
    /// the user decides.
    ///
    /// The other verb on that design row, 「本次不签名」, is deliberately *not* an
    /// engine action: it is a per-commit decision about the caller's own unsent
    /// request, and only the surface holding that request can perform it. The UI
    /// renders it next to this one when it can.
    ///
    /// The one arm whose trigger is not stderr: it is attached from
    /// [`crate::domain::gpg::SignFailure`], whose own classification ladder is built
    /// from measured gpg/git text, so the "git's own message points at it" rule is
    /// satisfied one level earlier rather than broken here.
    OpenSigningSettings,
}

impl Recovery {
    /// i18n key for the action label. `NoSafeAction` has one too: the honest
    /// "no automatic fix" line the dialog shows instead of a button.
    pub fn action_key(self) -> &'static str {
        match self {
            Self::NoSafeAction => "recovery.none",
            Self::RetryWithAuthentication => "recovery.retry_with_auth",
            Self::SetConfigAndRetry { .. } => "recovery.set_config_and_retry",
            Self::PullThenRetry => "recovery.pull_then_retry",
            Self::StashThenRetry => "recovery.stash_then_retry",
            Self::SetIdentity => "recovery.set_identity",
            Self::OpenRemoteSetup => "recovery.open_remote_setup",
            Self::OpenConflictResolution => "recovery.open_conflict_resolution",
            Self::TrustRepository => "recovery.trust_repository",
            Self::OpenOperationStatus => "recovery.open_operation_status",
            Self::DiscardUntrackedAndRetry => "recovery.discard_untracked_and_retry",
            Self::RunFsck => "recovery.run_fsck",
            Self::CloneFromOrigin => "recovery.clone_from_origin",
            Self::ReviewHostKey => "recovery.review_host_key",
            Self::InstallLfs => "recovery.install_lfs",
            Self::RetrySameCommand => "recovery.retry_same_command",
            Self::FetchUnshallow => "recovery.fetch_unshallow",
            Self::OpenSigningSettings => "recovery.open_signing_settings",
        }
    }

    /// `true` when performing this recovery can lose bytes the user has not
    /// committed. The dialog must confirm and name the affected paths before
    /// running a destructive action (DESIGN.md 2.12.5 asks the same of every
    /// irreversible row action); non-destructive arms run on one click. This is
    /// a property of the *action*, not of the diagnosis, so the UI gate cannot be
    /// forgotten by a caller that switches which diagnosis maps to which button.
    pub fn is_destructive(self) -> bool {
        matches!(self, Self::DiscardUntrackedAndRetry)
    }
}

/// Classified outcome of one failed system-`git` invocation.
///
/// Every arm's doc names the corpus scenario id(s) it was measured from and
/// quotes the identifying stderr fragment verbatim (git 2.56.0.windows.2,
/// `LC_ALL=C`). `#[non_exhaustive]`: the corpus is expected to grow and new
/// measured arms must not break downstream matches.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Diagnosis {
    /// rc 0 with nothing to report. Measured: `push_ok` (progress text on
    /// stderr), `checkout_untracked` and `corrupt_object_status`/
    /// `corrupt_object_fsck`/`precommit_bypass`/`lfs_add` (empty stderr) — all
    /// exited 0, so the "failures" those scenario ids intended never happened.
    Success,
    /// `not_a_repo`: `fatal: not a git repository (or any of the parent
    /// directories): .git` (rc 128).
    NotARepository,
    /// `identity_unknown`, `identity_autodetect`, `identity_committer_unknown`:
    /// `Author identity unknown` … `fatal: empty ident name (for <>) not
    /// allowed`, or the same block closed by `fatal: unable to auto-detect email
    /// address (got '…(none)')`, or headed by `Committer identity unknown`
    /// (rc 128). All three shapes share one meaning — git refused to invent an
    /// author — and one fix, so they share this arm; rule 7 matches all four
    /// headers/marks.
    IdentityMissing,
    /// `index_lock`, `index_lock_commit`: `fatal: Unable to create
    /// '<repo>/.git/index.lock': Is a directory` (rc 128).
    IndexLock,
    /// `ref_lock`: `error: cannot lock ref 'HEAD': Unable to create
    /// '<repo>/.git/HEAD.lock': File exists.` followed by `Another git process
    /// seems to be running in this repository, or the lock file may be stale`
    /// (rc 128).
    RefLock,
    /// Any write refused while the index holds conflicts. Measured with five
    /// wordings for the same state: `merge_head_exists` (`error: Merging is not
    /// possible because you have unmerged files.`), `merge_in_progress_add` /
    /// `merge_prog_commit` / `rebase_prog_commit` (`error: Committing is not
    /// possible because you have unmerged files.`), `rebase_prog_pull` /
    /// `merge_prog_pull` / `s3_pull_unmerged` / corpus5 `s2_cpick_pull` /
    /// `s2_revert_pull` (`error: Pulling is not possible because you have
    /// unmerged files.`), `checkout_blocked_local` and `rebase_prog_checkout`
    /// (`error: you need to resolve your current index first`), and
    /// `rebase_prog_checkout_file` (`error: path 'a.txt' is unmerged`). The
    /// first three close with `fatal: Exiting because of an unresolved
    /// conflict.` (rc 128 / 1). One arm because one fix: resolve the conflicts.
    /// The same sentence under the *cherry-pick* and *revert* verbs is measured
    /// too (`s2_cpick_cpick_again` / `s2_revert_revert_again`: `error:
    /// Cherry-picking/Reverting is not possible because you have unmerged
    /// files.`, closing with `fatal: cherry-pick failed` / `fatal: revert
    /// failed` instead of the `Exiting …` line) — rule 14's first marker catches
    /// both, and rule 16b stays below 14 so those blocks report conflicts, not
    /// the sequencer.
    UnmergedFiles,
    /// rc [`EXIT_STOPPED_ON_CONFLICT`] with empty stderr *and* the conflict
    /// report on stdout — the stop git announces through the exit code. Measured
    /// (`merge_conflict`, `s3_merge_conflict`): stdout is `Auto-merging a.txt` /
    /// `CONFLICT (content): Merge conflict in a.txt` / `Automatic merge failed;
    /// fix conflicts and then commit the result.`, stderr empty (the earlier
    /// capture wrote only the newline of stderr and predates stdout capture,
    /// which is exactly why the stdout read became load-bearing). rc 1 with empty
    /// stderr is *also* what `git commit` prints when there is nothing to do
    /// (`rebase_clean_commit`, `perm_ro_index_commit`, `s3_nothing_to_commit`),
    /// so the code alone cannot carry this meaning — see
    /// [`Diagnosis::NothingToCommit`] and rule 27. A lane that hands over no
    /// stdout at all therefore cannot be resolved and stays
    /// [`Diagnosis::Unknown`]: guessing a conflict dialog over a no-op commit
    /// would send the user looking for conflicts that do not exist.
    /// `precommit_fail` (rc 1 + hook text) is not this either: text wins.
    MergeStoppedOnConflict,
    /// The user's own uncommitted changes block the operation. Measured under
    /// three verbs and two shapes: `checkout_overwrite` and `s4_pull_local_blocked`
    /// (`error: Your local changes to the following files would be overwritten by
    /// checkout:` / `…by merge:`, rc 1) and `s4_rebase_unstaged` /
    /// `s4_rebase_index_dirty` / corpus5 `s2_cpick_rebase` (`error: cannot
    /// rebase: You have unstaged changes.` / `… Your index contains uncommitted
    /// changes.`, rc 1;
    /// `merge_prog_rebase` prints *both* tails in one block). The race the
    /// pre-check ([`crate::domain::checkout::CheckoutPlan`]) could not see.
    /// Folded across verbs on purpose: the wording differs but the state and the
    /// remedy are identical — commit or stash, then retry — so a fourth
    /// "rebase-refused-dirty" variant would only split the same user's dialog
    /// into three translatable strings for one button
    /// ([`Recovery::StashThenRetry`]).
    CheckoutBlocked,
    /// The target version would replace a file git does not track, so nothing on
    /// disk is recoverable after the switch. Measured both verbs
    /// (`s3_untracked_checkout` rc 1, `s3_untracked_merge` rc **2**):
    /// `error: The following untracked working tree files would be overwritten
    /// by checkout:` / `…by merge:` then the path list and `Please move or
    /// remove them before you switch branches.` / `…before you merge.` +
    /// `Aborting`. DESIGN.md 2.10.4 gives it its own row (「未跟踪文件将被覆盖」)
    /// apart from [`Diagnosis::CheckoutBlocked`] because the safe action
    /// differs: modified tracked files can be stashed and come back, an
    /// untracked file has no other copy anywhere, so the only honest button
    /// discards it *after* naming it ([`Recovery::DiscardUntrackedAndRetry`],
    /// [`Recovery::is_destructive`]).
    UntrackedBlocked,
    /// The branch a checkout/switch names is checked out in another worktree.
    /// Measured (corpus5 `s5_worktree_checkout` / `s5_worktree_switch`, rc 128):
    /// `fatal: 'wtbranch' is already used by worktree at
    /// 'D:/item/ai-git/.tmp/errcap/probe/s5/s5_wt2'`. DESIGN.md 2.10.4 gives
    /// branch-in-use its own row and the *worktree* lane already ships
    /// `worktree.branch_in_use` for the same git wording inside `git worktree`
    /// output (`domain/worktree.rs`, `classify_worktree_error`); this arm is the
    /// checkout/switch side of that row (rule 16f) and reuses the state-meaning
    /// key/code the git2 adapter already mints for "this branch is in use"
    /// (`branch.checked_out`/`E_BRANCH_CHECKED_OUT`, `adapters/git2.rs`). Not
    /// folded into [`Diagnosis::CheckoutBlocked`]: nothing about the working
    /// tree is dirty and a stash would not help — the user switches to the
    /// other worktree or starts a new branch, neither of which this dialog may
    /// press for them ([`Recovery::NoSafeAction`]).
    BranchCheckedOut,
    /// rc 0 but the listing is incomplete: `longpaths_status` — `warning: could
    /// not open directory '<10×40 a-dir>…': Filename too long`. The command
    /// "succeeded"; the answer is silently partial, which is why it is a
    /// diagnosis and not `Success`.
    LongPathsWarning,
    /// rc ≠ 0 driven by the same warning: `longpaths_add` — the
    /// `warning: … Filename too long` line *plus* the downstream `fatal:
    /// pathspec '…' did not match any files`. The pathspec miss is the effect;
    /// the long path is the cause, so this must beat [`Diagnosis::PathspecNoMatch`].
    LongPathsBlocked,
    /// `permission_denied` **measured a mismatch**: instead of a permission
    /// error, the read-only-directory scenario produced `fatal: pathspec
    /// 'ro/denied.txt' did not match any files` (rc 128) — git never reached
    /// the ACL. This arm classifies that *measured* text; the genuine
    /// permission-denied stderr remains UNMEASURED (see `classify`).
    PathspecNoMatch,
    /// `unknown_revision`, `bad_revision_log`: `fatal: ambiguous argument
    /// 'nope-rev': unknown revision or path not in the working tree.` (rc 128).
    UnknownRevision,
    /// `rebase_in_progress` **measured a mismatch**: instead of an in-progress
    /// rebase, `git rebase nonexistent-branch` produced `fatal: invalid
    /// upstream 'nonexistent-branch'` (rc 128). Classified as measured; the
    /// genuine rebase-in-progress refusal is UNMEASURED.
    UpstreamInvalid,
    /// `corrupt_object_cat` **measured a mismatch**: no corruption diagnostic,
    /// just `fatal: Not a valid object name ` (rc 128, note git's trailing
    /// space after the empty name). Classifies the name-resolution failure, not
    /// corruption — the real corruption evidence moved to
    /// [`Diagnosis::ObjectCorrupt`] once the corpus captured it.
    InvalidObject,
    /// `shallow_fetch_deepen`: `fatal: --unshallow on a complete repository
    /// does not make sense` (rc 128). The corpus measured the *opposite* of a
    /// shallow-need: the repo was already complete, so an "unshallow-then-retry"
    /// recovery is deliberately not minted.
    UnshallowRedundant,
    /// `gpg_missing`: `error: cannot spawn definitely-not-gpg: No such file or
    /// directory` / `error: gpg failed to sign the data:` / `fatal: failed to
    /// write commit object` (rc 128).
    GpgSignFailed,
    /// `am_bogus`: `fatal: unsupported porcelain version '3'` (rc 128) — the
    /// installed git is older than the output format we asked for. The adapter
    /// pre-checks `MIN_GIT_MAJOR`/`MIN_GIT_MINOR`, so reaching this means a
    /// version-dependent format request slipped past the floor check.
    PorcelainUnsupported,
    /// `non_fast_forward`, `push_rejected_fetch_first`: ` ! [rejected]  …
    /// (non-fast-forward)` + `error: failed to push some refs to '<url>'` +
    /// `hint: Updates were rejected because the tip of your current branch is
    /// behind` (rc 1).
    PushNonFastForward,
    /// `remote_hook_declined`: ` ! [remote rejected] HEAD -> master (pre-receive
    /// hook declined)` with the server line `remote: remote: protected branch
    /// rule: main is read-only` (rc 1).
    PushHookDeclined,
    /// A shallow clone pushed history the remote cannot accept:
    /// ` ! [remote rejected] HEAD -> main (shallow update not allowed)` +
    /// `error: failed to push some refs to '…'` (rc 1). Measured in this
    /// workspace (`.tmp/shallowprobe3.sh`): a `--depth 1` clone pushing to a
    /// remote that has never seen its base commit.
    ///
    /// DESIGN.md 2.10.4 lists this row as 「浅克隆缺对象 → Fetch --unshallow」, and
    /// it is the *only* shallow failure in the measured corpus that announces
    /// itself: the read paths either fail with the same text a misspelled
    /// revision produces (`fatal: bad revision 'HEAD~1'`) or succeed with
    /// silently truncated output (`git log --follow`, `git blame`,
    /// `rev-list --count` all returned rc 0 on a depth-1 clone). Minting a
    /// recovery from those texts would offer to unshallow a repository over a
    /// typo, so the honest signal is this refusal plus the repository's own
    /// shallow flag — never a guess from read output.
    PushShallowRejected,
    /// The push target is a non-bare repository whose *checked-out* branch was
    /// named: `remote: error: refusing to update checked out branch:
    /// refs/heads/main` … ` ! [remote rejected] main -> main (branch is
    /// currently checked out)` (rc 1, measured in `.tmp/shallowprobe4.sh` setup
    /// against a local `git init` remote — a shape developers hit constantly
    /// when they use a plain folder as "origin").
    ///
    /// Split out of [`Diagnosis::PushHookDeclined`] because no hook ran: the
    /// remote's own `receive.denyCurrentBranch` default refused. Telling this
    /// user a server-side hook rejected them sends them to an administrator who
    /// knows nothing about it, which is the failure mode DESIGN.md 2.10.4's
    /// 「可执行动作」 column exists to prevent.
    PushRemoteCheckedOut,
    /// `no_upstream`: `fatal: No configured push destination.` (rc 128).
    NoPushDestination,
    /// Transport died before any protocol exchange: `auth_no_prompt` measured
    /// `fatal: unable to access 'https://…': TLS connect error: error:
    /// 0A000126:SSL routines::unexpected eof while reading` (rc 128) and
    /// `ssh_strict` measured `ssh: connect to host 127.0.0.1 port 1: Connection
    /// timed out` (rc 128). Both are transport, not auth: no corpus scenario
    /// ever produced an `AUTH_MARKERS` fragment. `Could not read from remote
    /// repository` is not a marker of this arm — same reasoning as the adapter's
    /// `NETWORK_MARKERS` comment: git prints it for a plain missing path too.
    /// A documented negative, measured in corpus5: an HTTP **403** never
    /// produces auth wording — `s1_https403_authfail` shows `fatal: unable to
    /// access '…': The requested URL returned error: 403` with no `Authentication
    /// failed` line, so a 403 stays this arm even though the server was
    /// "forbidden": git relayed the reply, it did not fail a credential check
    /// (contrast `s1_https401_authfail`, which prints `Authentication failed`
    /// and belongs to [`Diagnosis::CredentialRejected`]).
    TransportFailure,
    /// SSH could not verify the server's host key, so it refused to connect at
    /// all. Measured both shapes (`ssh_unknown_host_strict`,
    /// `ssh_changed_host_key`, rc 128): `No ED25519 host key is known for
    /// github.com and you have requested strict checking.` and the
    /// `WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!` banner, each closing
    /// with `Host key verification failed.` DESIGN.md 2.10.4 gives this row its
    /// own 「指纹对话框」 — a single arm covers both because the safe move is
    /// identical (compare the fingerprint), and the changed-key case must never
    /// silently re-accept. Kept apart from [`Diagnosis::TransportFailure`]
    /// because the fix is a key decision, not a retry.
    HostKeyUnverified,
    /// The remote refused the presented SSH key. Measured
    /// (`ssh_accept_new_publickey_denied`, rc 128): `git@github.com: Permission
    /// denied (publickey).` after `Warning: Permanently added 'github.com' …`.
    /// Distinct from a filesystem refusal even though the bytes contain
    /// "Permission denied" — the parenthetical names an auth mechanism, and the
    /// fix (choose/add a key) is nothing like fixing an ACL. Rule 2a runs this
    /// arm before [`Diagnosis::WriteBlocked`] precisely to keep that split.
    /// Overlaps the adapter's `AUTH_MARKERS` (`permission denied (publickey)`)
    /// by design: that lane names the *command* that failed (`E_PUSH_AUTH`),
    /// this one names the *state* for the failure dialog.
    SshKeyRejected,
    /// The HTTPS remote refused the credential, or git could not even ask for
    /// one. Measured four shapes (all rc 128): `s1_https401_authfail` /
    /// `s1_http401_authfail` / `s1_fetch401_authfail` — `fatal: Authentication
    /// failed for 'https://…'` (and the `http://` variant) after a `remote:`
    /// line — `s1_https401_noprompt` — `fatal: could not read Username for
    /// 'https://…': terminal prompts disabled` — and `s1_https401_notty`, where
    /// the prompt helper itself died: `bash: line 1: /dev/tty: No such device or
    /// address` / `error: failed to execute prompt script (exit code 1)` /
    /// `fatal: could not read Username for 'https://…': No such file or
    /// directory`. The last two share one meaning with the first two — the
    /// exchange stopped at the credential step — even though their strerror
    /// tails (`terminal prompts disabled`, `No such file or directory`) read
    /// like environment or filesystem problems: rule 3c runs ahead of the
    /// write-blocked rule (13) precisely so the `No such file or directory` tail
    /// is not misread as a broken path (same reasoning as rules 3b and 12).
    /// Kept apart from [`Diagnosis::SshKeyRejected`] because the button leads to
    /// the credential dialog, not the SSH key picker, and from
    /// [`Diagnosis::TransportFailure`] because the connection *worked* — the
    /// server answered 401 (see `s1_https403_authfail` for the contrast). From
    /// [`Diagnosis::CredentialHelperFailed`]: that arm is git's credential helper
    /// failing to start, which shares this arm's closing `could not read Username
    /// …` line but is answered by rule 3c-bis ahead of 3c.
    /// The adapter's sync-lane `AUTH_MARKERS` still mint the per-command
    /// `E_*_AUTH` codes for push/fetch/pull/clone before this module is
    /// consulted; this arm is the state answer for every other command
    /// (module doc).
    CredentialRejected,
    /// Git could not run the configured credential helper, so no credential was
    /// sent at all. Measured (`.tmp/helperprobe169`, rc 128, all closing with
    /// `fatal: could not read Username for 'https://example.invalid': terminal
    /// prompts disabled`): `git: 'credential-nonexistent-thing' is not a git
    /// command. See 'git --help'.`; `f get: line 1: f: command not found`;
    /// `C:/nonexistent/helper.exe get: line 1: …: No such file or directory`;
    /// `…/adir get: line 1: …: Is a directory`; `exit 1 get: line 1: exit: too
    /// many arguments`; `warning: invalid credential line: hi get`; and the MSYS
    /// runtime dying before the helper started — `sh (…): *** fatal error -
    /// NtCreateDirectoryObject(\BaseNamedObjects\msys-2.0S5-…): 0xC0000022`
    /// (the low-integrity incident this arm exists for). The closing line is the
    /// same `could not read Username …: terminal prompts disabled` rule 3c reads,
    /// so rule 3c-bis runs strictly ahead of 3c: the helper lines are the
    /// producer, and answering them with the login dialog would send the user to
    /// a credential form whose save path goes through the same broken helper.
    /// The closing line is also the gate: the MSYS fatal line alone does not
    /// prove a credential helper was involved. On this machine the repository
    /// directory once carried a Low integrity label, which made every Rust test
    /// process run at low integrity; the MSYS runtime then dies the same way for
    /// any spawn, including git's own `sh.exe` starting a local
    /// `git-receive-pack` (closing with `Could not read from remote repository`,
    /// no credential step). That block stays `E_PUSH_FAILED`. The label was
    /// raised to Medium, but the gate stays: only the credential-step closer
    /// makes the helper the producer.
    /// Kept apart from [`Diagnosis::CredentialRejected`] because the remote was
    /// never asked: the credential step itself failed. The adapter's sync-lane
    /// `AUTH_MARKERS` still mint `E_*_AUTH` unless the sync classifiers consult
    /// [`credential_helper_failure`] first — they do, ahead of every marker list.
    CredentialHelperFailed,
    /// The remote or path a command named is not a repository. Measured five
    /// shapes, all rc 128, in `.tmp/r97-cloneprobe/work` and `.tmp/r97-http404`
    /// (git 2.56.0.windows.2, `LC_ALL=C`) across three wordings: an absolute path
    /// with nothing behind it (`fatal: '/nonexistent/deep/path.git' does not appear
    /// to be a git repository`), an existing directory that is not a repository
    /// (**byte-identical** to the previous shape), a relative path with no such
    /// entry and an existing *empty* directory (both
    /// `fatal: repository './plain' does not exist`), and a smart-HTTP 404 whose
    /// host answers but whose path is unknown (`fatal: repository
    /// 'http://127.0.0.1:8901/missing.git/' not found`, measured against a local
    /// server — GitHub itself is unreachable from this box, so a local 404 stands in
    /// for the same git-side handling of a `404`/`410` smart-HTTP reply).
    ///
    /// Named for the *state*, not the command that hit it, because the state is
    /// not clone-specific: measured with the same bytes are `git ls-remote
    /// ./plain`, `git fetch` inside a clone whose source directory was deleted, and
    /// `git ls-remote` against the 404 server. That is also what makes this arm worth
    /// having — a fetch whose remote folder vanished, or a clone of a moved URL, is
    /// currently reported as 「fetch/clone failed」 with a 重试 button, which sends the
    /// user to re-run a command git had already refused.
    ///
    /// A separate arm from [`Diagnosis::TransportFailure`] and from
    /// [`Diagnosis::NotARepository`], and the reason is the advice the user gets.
    /// The first sends them to check a proxy; git prints
    /// `Could not read from remote repository` under the first two shapes, and that
    /// sentence is precisely why the transport family must not claim them — the
    /// transport worked, the far end answered, and what it said was *no such
    /// repository* (the same reasoning that keeps that sentence out of the adapter's
    /// `NETWORK_MARKERS` and out of rule 20's markers). The second means *this
    /// directory* is not a repository, whose action is 打开父目录/初始化仓库
    /// (DESIGN.md 2.10.4 row 1); here the user was pointing somewhere else, and
    /// initialising it would create a repository nobody asked for.
    ///
    /// The HTTP 401 refusal (`fatal: Authentication failed for '<url>'`, measured
    /// against the same local server) is **not** this arm — it is caught by the auth
    /// lane above, and none of this arm's needles match it.
    ///
    /// Not split into "path missing" versus "directory is not a repo": git prints
    /// identical bytes for both (measured), so any distinction would be invented
    /// rather than observed.
    SourceNotARepository,
    /// The directory chosen as a destination cannot receive anything. Measured
    /// four shapes, all rc 128 (`.tmp/r97-cloneprobe/work`), all with the identical
    /// sentence `fatal: destination path '<name>' already exists and is not an empty
    /// directory.`: a directory holding a file, a directory holding only an empty
    /// subdirectory, a plain file, and — the one worth stating — a **complete
    /// repository from an earlier clone of the same URL**. git refuses the second
    /// clone with the same words it uses for a half-empty folder.
    ///
    /// That last measurement is why the copy must not say 「该目录已有一个仓库」: the
    /// engine cannot tell an occupied-by-repo destination from an occupied-by-junk one
    /// (git's output is identical), and a dialog that guesses gets it wrong for the
    /// most likely case — a user re-running a clone they already did. The honest
    /// sentence names the fact that *is* known: git will not write into a non-empty
    /// directory, so pick an empty one.
    ///
    /// Recovery is [`Recovery::NoSafeAction`], deliberately: 「重试」 would re-run the
    /// identical command onto the identical path and is guaranteed to fail again,
    /// which DESIGN.md 2.10.4's no-auto-retry rule forbids even as a button. Only the
    /// user can choose a different destination, and the clone dialog keeps the URL and
    /// the options, so choosing one is a single field edit.
    DestinationOccupied,
    /// A repository object on disk cannot be read. Measured four shapes
    /// (`corrupt_loose_catfile2`/`corrupt_loose_gc` rc 128,
    /// `corrupt_loose_fsck2` rc **3**, `corrupt_pack_log`/`corrupt_pack_gc`
    /// rc 128, `corrupt_pack_fsck` rc **19**, `corrupt_pack_verify` rc 1):
    /// `fatal: loose object <oid> (stored in .git/objects/…) is corrupt`,
    /// `fatal: packed object <oid> (stored in …pack) is corrupt`,
    /// `error: … object corrupt or missing: .git/objects/…`,
    /// `pack checksum mismatch` / `index CRC mismatch for object …` /
    /// `cannot unpack <oid> from …`, `error: header for <oid> too long, exceeds
    /// 32 bytes`, `fatal: pack has bad object at offset 979: inflate returned
    /// -5`. The exit codes are all over the place (1/3/19/128), so this is a
    /// text-only arm — the code carries no information here. The `header for …
    /// too long` and `unable to unpack header` lines also appear with a trailing
    /// `fatal: Not a valid object name <oid>` (`corrupt_loose_catfile2`), which
    /// is why rule 9 must beat [`Diagnosis::InvalidObject`].
    ObjectCorrupt,
    /// Git could not write where it needed to: an ACL or a missing/broken path.
    /// Measured (`perm_ro_dir_create_denied` rc **255**, `perm_objects_add`
    /// rc 128, `perm_objects_commit` rc 128, `perm_init_chdir_denied` rc 128,
    /// `writefail_enoent_drive` rc 128): `error: unable to create file
    /// rodir/inside.txt: Permission denied`, `error: insufficient permission for
    /// adding an object to repository database .git/objects`, `error: unable to
    /// open loose object <oid>: Permission denied`, `fatal: cannot chdir to
    /// …: Permission denied`, `fatal: Invalid path 'Z:/nope': No such file or
    /// directory`. DESIGN.md 2.10.4 「文件被占用·无权限」. The exit code is
    /// useless for this family (255 and 128 both measured), which is why the
    /// text decides. Note the `No such file or directory` variant: a
    /// non-writable *location* is the same user problem (fix the path or the
    /// permissions), and both messages are `strerror` text, so one arm and one
    /// message carry them. The `perm_gitdir_denied_status` scenario proves the
    /// limit of this arm: when `.git` itself is unreadable, git reports
    /// `fatal: not a git repository` and no permission text survives — that
    /// lands in [`Diagnosis::NotARepository`], and the message for that arm has
    /// to stay honest about "or I could not read it" (recorded in UNMEASURED
    /// below as a known, unresolvable-from-text ambiguity).
    WriteBlocked,
    /// The filesystem the repository lives on is full. DESIGN.md 2.10.4
    /// 「磁盘空间不足」. The marker is `strerror(ENOSPC)` verbatim — measured on
    /// this host as `No space left on device` — which is exactly how git relays
    /// a full disk (`error: unable to write file …: No space left on device`).
    /// **The scenario is measured too** (`.tmp/diskspace-agent/out.log` B2, a 56 MB
    /// dynamic volume, git 2.56.0.windows.2): `init` (copying a hook sample),
    /// `add` of a 40 MB object, `clone` of a 60 MB repository, and `checkout` that
    /// could not append to `.git/logs/HEAD` all failed with rc 128 and **every one
    /// of those strings contains the lowercase marker**, so one rule covers the
    /// lanes rather than one rule per sentence. Two side-effects worth knowing
    /// because they bound the damage of a wrong classification: the full-disk `add`
    /// left a `.git/objects/xx/tmp_obj_*` file behind but `git fsck` and
    /// `git status` both returned 0 — the repository was *not* corrupted — and the
    /// failed `clone` removed its own destination directory. The claim this arm
    /// makes («清理后重试») is therefore both true and checkable by the user in one
    /// glance; note that a commit whose only writes are lock-and-rename of the
    /// index and refs still succeeded at 139 KB free, so this arm is not the way to
    /// predict *which* operation a given amount of space will break.
    DiskFull,
    /// The repository directory is owned by someone else, so git refuses to
    /// touch it. Measured (`dubious_ownership`, rc 128): `fatal: detected dubious
    /// ownership in repository at '<path>'` followed by the owner/current-user
    /// pair and git's own instruction `git config --global --add
    /// safe.directory <path>`. DESIGN.md 2.10.4 「仓库属主不安全 → 信任此仓库」.
    /// A separate arm from [`Diagnosis::WriteBlocked`] because nothing about the
    /// disk is wrong: the fix is an explicit trust decision the user must make
    /// (git's `--global` wording is why [`Recovery::TrustRepository`] exists as
    /// its own contract).
    UnsafeOwnership,
    /// A sequencer (rebase/cherry-pick/revert) is mid-flight and refuses the new
    /// command. Measured (`rebase_prog_rebase_again`/`rebase_clean_rebase_again`
    /// rc 128, `rebase_prog_switch` rc 128, corpus5 `s2_cpick_switch_main` and
    /// `s2_revert_switch_side` rc 128): `fatal: It seems that there is
    /// already a rebase-merge directory, and I wonder if you are in the middle
    /// of another rebase.`, `fatal: cannot switch branch while rebasing` /
    /// `Consider "git rebase --quit" or "git worktree add".` and the two
    /// sibling refusals `fatal: cannot switch branch while cherry-picking` /
    /// `reverting`, each closing with the matching `Consider "git cherry-pick
    /// --quit" or "git worktree add".` / `… git revert --quit …`. DESIGN.md
    /// 2.10.4 「操作进行中 → 继续·中止」. All three sequencer verbs are now
    /// measured; the *conflicted* sibling refusals are *not* this arm (they are
    /// [`Diagnosis::UnmergedFiles`] — rule 14 keeps that precedence because
    /// conflicts are the blocking fact).
    OperationInProgress,
    /// A rebase — or a cherry-pick, which is the same sequencer machinery under
    /// the same sentence — stopped on a conflict. Measured (`rebase_start_conflict`
    /// rc 1: `Rebasing (1/2)error: could not apply <sha>… <subject>` plus the four
    /// `hint:` lines and the `Could not apply <sha>… # <subject>` tail, and corpus5
    /// `s2_cpick_stop` rc 1: the same `error: could not apply <sha>… <subject>`
    /// opener with `hint: … "git cherry-pick --continue"` lines instead; stdout
    /// carries the `CONFLICT (content)` lines in both). The two are one arm on
    /// purpose: rule 16c's marker is git's *shared* opener, and inventing a
    /// cherry-pick arm from identical first bytes would split one measured meaning
    /// into two unmeasured ones — the hints that differ are in the dialog's raw
    /// context anyway. Separate from
    /// [`Diagnosis::MergeStoppedOnConflict`] for the UX reason: a merge stop and
    /// a rebase stop need different instructions (continue-the-rebase versus
    /// commit-the-merge), and reusing the merge arm would print merge prose over
    /// a rebase state. Recovery stays [`Recovery::OpenConflictResolution`] —
    /// resolving the block is the same act either way.
    RebaseStoppedOnConflict,
    /// A revert stopped on a conflict. Measured (corpus5 `s2_revert_stop`, rc 1):
    /// `error: could not revert <sha>… <subject>` plus the five `hint:` lines
    /// naming `git revert --continue/--skip/--abort`; stdout again carries the
    /// `CONFLICT (content)` lines. A *separate* arm from
    /// [`Diagnosis::RebaseStoppedOnConflict`] — unlike cherry-pick, revert has its
    /// own measured opener (`could not revert `, which `could not apply ` is not a
    /// substring of), so the corpus itself forces the split, and the split is also
    /// right: the continue/abort buttons a revert stop needs are the revert
    /// sequencer's, and printing "continue the rebase" over a revert state is the
    /// exact lie the merge/rebase split above exists to prevent. Recovery is the
    /// same [`Recovery::OpenConflictResolution`] — resolving the block is one act.
    RevertStoppedOnConflict,
    /// HEAD is detached, so the command had nothing sensible to act on. Measured
    /// (`merge_prog_pull`, `rebase_clean_pull`, `s4_detach_pull`, rc 1):
    /// `You are not currently on a branch.` / `Please specify which branch you
    /// want to merge with.` — a detached HEAD, which during a rebase is the
    /// *expected* state, so "the pull failed" is a lie the generic path would
    /// tell. DESIGN.md 2.10.1 lists detached HEAD as a normal outcome, and 2.10.4
    /// asks that the message name the real reason; the answer is "pick a branch",
    /// not "fix an error". Note that a plain `git checkout <sha>` exits 0 — the
    /// detached state itself is never an error, only a command that needs a
    /// branch name is.
    DetachedHead,
    /// The command had nothing to do, and git says so with a normal exit-code-1
    /// message rather than an error. Measured two wordings
    /// (`s3_nothing_to_commit`: rc 1, stderr empty, stdout `On branch master` /
    /// `nothing to commit, working tree clean`; `s4_commit_unstaged`: rc 1, stderr
    /// empty, stdout `On branch main` / `Changes not staged for commit:` /
    /// `no changes added to commit (use "git add" …)`). Two further corpus blocks
    /// have the identical *stderr* shape — `rebase_clean_commit` and
    /// `perm_ro_index_commit` — but their stdout was never captured, so they can
    /// only be shown to be *consistent* with this arm, not to prove it. Not an
    /// error at all — the user pressed commit with nothing staged, which the UI
    /// reaches far more often than any of the failure arms, and DESIGN.md 2.10.4's
    /// principle 「不把 git 原文直接丢给用户」 is served by calling this what it is
    /// instead of showing "git command failed". Requires the stdout text: rc 1
    /// with *both* streams empty cannot be told apart from a silent conflict stop,
    /// so that shape stays [`Diagnosis::Unknown`] (rule 27).
    NothingToCommit,
    /// `git amend`/`git commit --amend` had no commit to amend. Measured (corpus5
    /// `s5_amend_unborn`, rc 128): `fatal: You have nothing to amend.` on an
    /// unborn HEAD; the two sibling scenarios `s5_amend_nothing_staged` and
    /// `s5_amend_clean` both exit **0** (rule 1 → `Success`), so this wording only
    /// ever appears with no HEAD. Reuses the git2 adapter's existing meaning —
    /// `commit.amend_no_head`/`E_AMEND_NO_HEAD` is exactly "there is no commit to
    /// amend" (`adapters/git2.rs`, pre-flight check) — so this arm is the
    /// after-the-fact net for the same state through the CLI lane, not a new
    /// meaning. Kept apart from [`Diagnosis::NothingToCommit`] although the user
    /// feeling is similar: that arm is rc 1 with the report on stdout ("nothing
    /// was staged"), this one is rc 128 and names a missing HEAD, and the honest
    /// answer differs ("make a commit first" versus "there was nothing to do") —
    /// which is also why it reuses the amend key rather than the commit one.
    NothingToAmend,
    /// rc [`EXIT_SIGSEGV`] with empty stderr — the child died on a signal
    /// (`lfs_missing`). Not to be confused with [`Diagnosis::LfsUnavailable`]:
    /// that arm is git *reporting* a missing `git-lfs` in words, this one is a
    /// process dying without words, and only the first has a documented fix.
    Crashed,
    /// The `git-lfs` filter is missing or cannot serve the content, so git
    /// refused the checkout/add/pull. Measured (`lfs_missing_binary_add2` /
    /// `lfs_missing_binary_checkout` rc 128, `lfs_filter_spawn_fail` rc 128,
    /// `lfs_smudge_download_fail` rc 128, `lfs_pull_fail` rc **2**,
    /// `lfs_unknown_command` rc **127**): `git-lfs filter-process: line 1:
    /// git-lfs: command not found` + `fatal: big.bin: clean filter 'lfs' failed`
    /// / `smudge filter lfs failed`, `error: external filter '…' failed 127`,
    /// `Error downloading object: … Smudge error: …`, `Failed to fetch some
    /// objects from ''`, `Error: unknown command "…" for "git-lfs"`. DESIGN.md
    /// 2.10.4 「LFS 不可用 → 安装 LFS·以指针展示」; the capability probe already
    /// knows the version (`GitCapabilitiesDto::lfs_version`), so the dialog can
    /// state "LFS is not installed" as a fact rather than an inference.
    /// `lfs_checkout_skip_missing` exits **0** with `Skipped checkout for
    /// "big.bin", content not local. Use fetch to download.` and therefore stays
    /// [`Diagnosis::Success`] — a skip the user can see in the file list, not a
    /// failure. LFS scope is DESIGN Q4/Q10 (both still 待定), which is why this
    /// arm only classifies and offers guidance; no LFS *operation* is implied.
    LfsUnavailable,
    /// Not in the measured catalogue. Carries the clipped raw text so the UI can
    /// still show something real; this is the honest default and no rule maps
    /// onto a plausible-looking arm to avoid an unknown. Measured evidence that
    /// the unknown bucket is load-bearing: `precommit_fail` (rc 1,
    /// `commit message lint failed: subject too short`) — hook output is
    /// arbitrary user text and must never be guessed at.
    Unknown { exit_code: i32, stderr: String },
}

impl Diagnosis {
    /// Stable dotted i18n key, one per variant. Reuses an existing key where the
    /// meaning already ships: `error.not_a_repository`/`E_NOT_A_REPOSITORY` and
    /// `error.git_failed`/`E_GIT_FAILED` (`ports/mod.rs`, `adapters/cli.rs`),
    /// `identity.missing`/`E_AUTHOR_IDENTITY` and `error.index_lock`/
    /// `E_INDEX_LOCK` (`adapters/git2.rs`), `push.rejected`/`E_PUSH_REJECTED`
    /// (`adapters/cli.rs`), `checkout.block.local_changes`
    /// (`domain::checkout::BlockReason`). `branch.checked_out`/`E_BRANCH_CHECKED_OUT`
    /// and `commit.amend_no_head`/`E_AMEND_NO_HEAD` come from `adapters/git2.rs`,
    /// reused by [`Diagnosis::BranchCheckedOut`] and [`Diagnosis::NothingToAmend`].
    /// Everything else is a genuinely new meaning minted here.
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::Success => "error.none",
            Self::NotARepository => "error.not_a_repository",
            Self::IdentityMissing => "identity.missing",
            Self::IndexLock => "error.index_lock",
            Self::RefLock => "ref.locked",
            Self::UnmergedFiles => "conflict.unmerged_files",
            Self::MergeStoppedOnConflict => "merge.stopped_on_conflict",
            Self::RebaseStoppedOnConflict => "rebase.stopped_on_conflict",
            Self::RevertStoppedOnConflict => "revert.stopped_on_conflict",
            Self::OperationInProgress => "error.operation_in_progress",
            Self::DetachedHead => "head.detached",
            Self::NothingToCommit => "commit.nothing_to_commit",
            Self::NothingToAmend => "commit.amend_no_head",
            Self::CheckoutBlocked => "checkout.block.local_changes",
            Self::UntrackedBlocked => "checkout.block.untracked",
            Self::BranchCheckedOut => "branch.checked_out",
            Self::LongPathsWarning => "longpaths.warning",
            Self::LongPathsBlocked => "longpaths.blocked",
            Self::PathspecNoMatch => "pathspec.no_match",
            Self::UnknownRevision => "revision.unknown",
            Self::UpstreamInvalid => "upstream.invalid",
            Self::InvalidObject => "object.invalid",
            Self::UnshallowRedundant => "fetch.unshallow_redundant",
            Self::GpgSignFailed => "commit.gpg_failed",
            Self::PorcelainUnsupported => "error.porcelain_unsupported",
            Self::PushNonFastForward => "push.rejected",
            Self::PushHookDeclined => "push.hook_declined",
            Self::PushShallowRejected => "push.shallow_rejected",
            Self::PushRemoteCheckedOut => "push.remote_checked_out",
            Self::NoPushDestination => "push.no_destination",
            Self::TransportFailure => "error.transport_failed",
            Self::HostKeyUnverified => "error.host_key_unverified",
            Self::SshKeyRejected => "error.ssh_key_rejected",
            Self::CredentialRejected => "error.credential_rejected",
            Self::CredentialHelperFailed => "error.credential_helper_failed",
            Self::SourceNotARepository => "error.source_not_a_repository",
            Self::DestinationOccupied => "error.destination_occupied",
            Self::ObjectCorrupt => "error.object_corrupt",
            Self::WriteBlocked => "error.write_blocked",
            Self::DiskFull => "error.disk_full",
            Self::UnsafeOwnership => "error.unsafe_ownership",
            Self::LfsUnavailable => "error.lfs_unavailable",
            Self::Crashed => "error.crashed",
            Self::Unknown { .. } => "error.git_failed",
        }
    }

    /// `E_…` code in the `ports/mod.rs` convention. `Success` is not an error;
    /// `E_OK` is its stable sentinel so callers can map every diagnosis without
    /// a special case.
    pub fn error_code(&self) -> &'static str {
        match self {
            Self::Success => crate::ports::E_OK,
            Self::NotARepository => crate::ports::E_NOT_A_REPOSITORY,
            Self::IdentityMissing => crate::ports::E_AUTHOR_IDENTITY,
            Self::IndexLock => crate::ports::E_INDEX_LOCK,
            Self::RefLock => crate::ports::E_REF_LOCK,
            Self::UnmergedFiles => crate::ports::E_UNMERGED_FILES,
            Self::MergeStoppedOnConflict => crate::ports::E_MERGE_CONFLICT,
            Self::RebaseStoppedOnConflict => crate::ports::E_REBASE_CONFLICT,
            Self::RevertStoppedOnConflict => crate::ports::E_REVERT_CONFLICT,
            Self::OperationInProgress => crate::ports::E_OPERATION_IN_PROGRESS,
            Self::DetachedHead => crate::ports::E_DETACHED_HEAD,
            Self::NothingToCommit => crate::ports::E_NOTHING_TO_COMMIT,
            Self::NothingToAmend => crate::ports::E_AMEND_NO_HEAD,
            Self::CheckoutBlocked => crate::ports::E_CHECKOUT_BLOCKED,
            Self::UntrackedBlocked => crate::ports::E_UNTRACKED_BLOCKED,
            Self::BranchCheckedOut => crate::ports::E_BRANCH_CHECKED_OUT,
            Self::LongPathsWarning => crate::ports::E_LONG_PATHS,
            Self::LongPathsBlocked => crate::ports::E_LONG_PATHS,
            Self::PathspecNoMatch => crate::ports::E_PATHSPEC_NO_MATCH,
            Self::UnknownRevision => crate::ports::E_UNKNOWN_REVISION,
            Self::UpstreamInvalid => crate::ports::E_INVALID_UPSTREAM,
            Self::InvalidObject => crate::ports::E_INVALID_OBJECT,
            Self::UnshallowRedundant => crate::ports::E_UNSHALLOW_REDUNDANT,
            Self::GpgSignFailed => crate::ports::E_GPG_FAILED,
            Self::PorcelainUnsupported => crate::ports::E_UNSUPPORTED_PORCELAIN,
            Self::PushNonFastForward => crate::ports::E_PUSH_REJECTED,
            Self::PushHookDeclined => crate::ports::E_PUSH_HOOK_DECLINED,
            Self::PushShallowRejected => crate::ports::E_PUSH_SHALLOW_REJECTED,
            Self::PushRemoteCheckedOut => crate::ports::E_PUSH_REMOTE_CHECKED_OUT,
            Self::NoPushDestination => crate::ports::E_NO_PUSH_DESTINATION,
            Self::TransportFailure => crate::ports::E_TRANSPORT_FAILED,
            Self::HostKeyUnverified => crate::ports::E_HOST_KEY_UNVERIFIED,
            Self::SshKeyRejected => crate::ports::E_SSH_KEY_REJECTED,
            Self::CredentialRejected => crate::ports::E_CREDENTIAL_REJECTED,
            Self::CredentialHelperFailed => crate::ports::E_CREDENTIAL_HELPER_FAILED,
            Self::SourceNotARepository => crate::ports::E_SOURCE_NOT_A_REPOSITORY,
            Self::DestinationOccupied => crate::ports::E_DESTINATION_OCCUPIED,
            Self::ObjectCorrupt => crate::ports::E_OBJECT_CORRUPT,
            Self::WriteBlocked => crate::ports::E_WRITE_BLOCKED,
            Self::DiskFull => crate::ports::E_DISK_FULL,
            Self::UnsafeOwnership => crate::ports::E_UNSAFE_OWNERSHIP,
            Self::LfsUnavailable => crate::ports::E_LFS_UNAVAILABLE,
            Self::Crashed => crate::ports::E_GIT_CRASHED,
            Self::Unknown { .. } => crate::ports::E_GIT_FAILED,
        }
    }

    /// The suggested action for the dialog (see [`Recovery`] for why the
    /// empty-handed arms refuse to invent one).
    pub fn recovery(&self) -> Recovery {
        match self {
            Self::Success | Self::Unknown { .. } => Recovery::NoSafeAction,
            // Opening/creating a repository is navigation the router owns, not a
            // retry of the failed command; the message alone is the fix.
            Self::NotARepository => Recovery::NoSafeAction,
            Self::IdentityMissing => Recovery::SetIdentity,
            // Deleting a lock file while another git process may hold it would
            // corrupt the index/ref; git's own text warns of exactly that.
            Self::IndexLock | Self::RefLock => Recovery::NoSafeAction,
            Self::UnmergedFiles
            | Self::MergeStoppedOnConflict
            | Self::RebaseStoppedOnConflict
            | Self::RevertStoppedOnConflict => Recovery::OpenConflictResolution,
            Self::OperationInProgress => Recovery::OpenOperationStatus,
            Self::CheckoutBlocked => Recovery::StashThenRetry,
            Self::UntrackedBlocked => Recovery::DiscardUntrackedAndRetry,
            Self::UnsafeOwnership => Recovery::TrustRepository,
            Self::ObjectCorrupt => Recovery::RunFsck,
            Self::DiskFull => Recovery::RetrySameCommand,
            Self::HostKeyUnverified => Recovery::ReviewHostKey,
            Self::SshKeyRejected => Recovery::RetryWithAuthentication,
            // Same button as the SSH key refusal — the state says "the credential
            // step failed", the dialog owns which credential surface to open.
            Self::CredentialRejected => Recovery::RetryWithAuthentication,
            // No button: the login dialog this app could open saves through the
            // same helper chain that just failed to run, and no automatic fix can
            // edit the user's `credential.helper` setting without guessing which
            // one they meant. The message names the check; `git config --get-all
            // credential.helper` is the user's command, not ours.
            Self::CredentialHelperFailed => Recovery::NoSafeAction,
            Self::LfsUnavailable => Recovery::InstallLfs,
            // DESIGN.md 2.10.4's 签名失败 row, reached from the *system-git* lane (the
            // libgit2 signing lane attaches the same arm from its own, far finer,
            // `SignFailure` classification). This diagnosis fires on git's own
            // `error: gpg failed to sign the data`, so the stderr does point at the
            // signing setup and the minting rule holds. It is coarser than the other
            // lane — one marker, nine causes beneath it — which is exactly why the
            // action is "go and look" rather than anything automatic.
            Self::GpgSignFailed => Recovery::OpenSigningSettings,
            // `core.longpaths` is git's documented setting for this exact
            // Windows failure; setting it and re-running is byte-for-byte the
            // measured scenario's remedy.
            Self::LongPathsWarning | Self::LongPathsBlocked => Recovery::SetConfigAndRetry {
                setting: "core.longpaths",
                value: "true",
            },
            Self::PathspecNoMatch
            | Self::UnknownRevision
            | Self::UpstreamInvalid
            | Self::InvalidObject
            | Self::UnshallowRedundant
            | Self::PorcelainUnsupported
            | Self::PushHookDeclined
            | Self::DetachedHead
            // The commit simply had nothing to do: an action would invent work
            // the user never asked for, so the message is the whole answer.
            | Self::NothingToCommit
            // Nothing to amend either: the honest next step ("make a commit
            // first") is a different command than the one that failed, so no
            // retry button may exist here.
            | Self::NothingToAmend
            // The branch lives in another worktree: switching there is
            // navigation the router owns (and only the user knows which
            // worktree they meant); pressing anything from this dialog —
            // detaching, force-checking-out — would be a state change nobody
            // asked for.
            | Self::BranchCheckedOut
            // Permissions are fixed with a file manager or an admin, outside
            // this application; no button here can name the ACL to change.
            | Self::WriteBlocked
            // Both clone refusals below happen *before* git contacts or writes
            // anything, so there is no state to fix and nothing to retry: the
            // user edits one field of the dialog that is already open. A retry
            // button here would re-run the identical command onto the identical
            // path, which DESIGN.md 2.10.4's no-auto-retry rule forbids.
            | Self::SourceNotARepository
            | Self::DestinationOccupied
            | Self::Crashed => Recovery::NoSafeAction,
            Self::PushNonFastForward => Recovery::PullThenRetry,
            Self::PushShallowRejected => Recovery::FetchUnshallow,
            // The remote is a working copy sitting on the very branch the user
            // pushed. Nothing local fixes that — the honest answer is the
            // message, which names the two real options (push a different
            // branch, or point at a bare repository). Inventing a button here
            // would mean either pushing to a branch nobody asked for or
            // re-configuring someone else's repository.
            Self::PushRemoteCheckedOut => Recovery::NoSafeAction,
            Self::NoPushDestination => Recovery::OpenRemoteSetup,
            // Auth may be the root cause, but no measured text in this arm says
            // so — the adapter's sync-lane markers own the auth split, and
            // RetryWithAuthentication now comes from the one credential refusal
            // the corpus *did* capture (`SshKeyRejected`). Here: no safe action,
            // because "check your network" is not a command.
            Self::TransportFailure => Recovery::NoSafeAction,
        }
    }

    /// `false` only for [`Diagnosis::Unknown`]: the representable "we do not
    /// know", so callers can show the raw text prominently instead of a
    /// confident localized lie.
    pub fn is_recognized(&self) -> bool {
        !matches!(self, Self::Unknown { .. })
    }
}

/// Clips stderr to [`MAX_CAPTURED_STDERR`] without splitting a UTF-8 char.
///
/// `pub(crate)` because the fsck lane reports the same kind of captured git text
/// ([`crate::domain::repair::FsckVerdict`]) and one ceiling must govern both: two
/// independent limits would mean a long fsck report could be longer than anything
/// the failure dialog is designed to scroll.
pub(crate) fn clip(text: &str) -> String {
    if text.len() <= MAX_CAPTURED_STDERR {
        return text.to_string();
    }
    let mut end = MAX_CAPTURED_STDERR;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// Whether one lowercased, credential-scrubbed stderr block says git could not
/// *get* the credential step running — as opposed to the remote refusing a
/// credential ([`Diagnosis::CredentialRejected`]).
///
/// Measured in `.tmp/helperprobe169` (git 2.56.0.windows.2, `LC_ALL=C`,
/// `GIT_TERMINAL_PROMPT=0`, `git credential fill` with a broken
/// `credential.helper`): every shape closes with the same
/// `fatal: could not read Username for '…': terminal prompts disabled` line the
/// refused-credential lane matches, so the difference is the line(s) *above*
/// it. Four families were captured:
/// - the helper is not a git subcommand (`credential.helper=nonexistent-thing`,
///   including a path that is not executable):
///   `git: 'credential-nonexistent-thing' is not a git command. See 'git --help'.`
/// - the helper reached the shell but its first command failed: a bare
///   `credential.helper=!f` gives `f get: line 1: f: command not found`, a
///   nonexistent path gives `<path> get: line 1: <path>: No such file or
///   directory`, a directory gives `…: Is a directory`, and `!exit 1` gives
///   `exit 1 get: line 1: exit: too many arguments`. The ` get: line 1: ` slice
///   is the shell's own report for the `credential-helper-get` script, so it
///   cannot match the `bash: line 1: /dev/tty` of the `s1_https401_notty`
///   refusal, which stays `CredentialRejected`.
/// - the helper ran but printed something the credential protocol cannot parse:
///   `warning: invalid credential line: hi get` (also what a non-executable file
///   or a script echoing junk produces).
/// - the MSYS runtime died before the helper started (the low-integrity incident
///   that motivated this arm): `sh (…): *** fatal error -
///   NtCreateDirectoryObject(\BaseNamedObjects\msys-2.0S5-…): 0xC0000022`.
///
/// Deliberately *not* matched: a helper whose exit status is the only signal
/// (`!false`, `!true`, a script ending `exit 3`) prints nothing but the closing
/// fatal line, so it is indistinguishable from an ordinary refused credential
/// and stays on rule 3c's arm — a wrong-but-confident classifier is worse than
/// an imprecise one. The localized GCM warnings (`manager` on an unreachable
/// host) are not matchable by English needles either and stay unclassified.
///
/// Every family is only a helper failure when the block actually stops at the
/// credential step (the closing `could not read Username` / `could not read
/// Password` / `terminal prompts disabled` / `authentication failed` line is
/// present). The MSYS fatal line alone is not enough: when this repository
/// directory carried a Low integrity label, every test process ran at low
/// integrity and the MSYS runtime died the same way for any spawn — including
/// git's own `sh.exe` starting a local `git-receive-pack`, which printed the
/// identical `*** fatal error - NtCreateDirectoryObject(…)` line followed by
/// `fatal: Could not read from remote repository.` with no credential helper
/// involved. That block must stay a plain push failure
/// (`push_to_unreachable_remote_is_a_plain_failure`); the label was raised to
/// Medium, and the credential-step gate stays as the honest test of who failed.
pub fn credential_helper_failure(stderr_lower: &str) -> bool {
    let msys_fatal = stderr_lower.contains("*** fatal error - ")
        && (stderr_lower.contains("ntcreatedirectoryobject(")
            || (stderr_lower.contains("msys-2.0") && stderr_lower.contains("0xc0000022")));
    let helper_not_a_command =
        stderr_lower.contains("git: 'credential-") && stderr_lower.contains("is not a git command");
    let shell_slice_failed = stderr_lower.contains(" get: line 1: ")
        && (stderr_lower.contains("no such file or directory")
            || stderr_lower.contains("command not found")
            || stderr_lower.contains("too many arguments")
            || stderr_lower.contains("is a directory"));
    let invalid_protocol_output = stderr_lower.contains("warning: invalid credential line:");
    let credential_step = stderr_lower.contains("could not read username")
        || stderr_lower.contains("could not read password")
        || stderr_lower.contains("terminal prompts disabled")
        || stderr_lower.contains("authentication failed");
    credential_step
        && (msys_fatal || helper_not_a_command || shell_slice_failed || invalid_protocol_output)
}

/// One push refusal, recognised through the same ladder as [`classify`], without
/// a process exit code.
///
/// The push lane of the sync adapter reports a refusal as a *value* — the run
/// completed, the remote said no — so that caller holds stderr but never builds a
/// [`GitFailure`], while the ladder is the only place this project decides that
/// `shallow update not allowed` is a different answer from a plain
/// `[remote rejected]` (rules 17a/17b). Copying those two markers into the
/// adapter instead would put one user-visible refusal under two owners, which is
/// the drift the single-classifier rule exists to prevent.
///
/// Deliberately narrow: `Some` only for the refusals that change what the app
/// should *do*. Non-fast-forward, hook decline, auth and transport stay `None`,
/// because the sync lane already owns those with markers this ladder has no
/// opinion about — `stale info` is a rejection the ladder does not recognise at
/// all, and an auth refusal is transport-shaped text whose login affordance is
/// chosen by the adapter's own marker list. A `None` here therefore means "keep
/// the answer you were about to give", never "nothing was recognised".
///
/// Takes the text the caller is about to display (already credential-scrubbed on
/// the adapter side): no rule below reads userinfo bytes, so scrubbing first
/// cannot cost a match — the same argument the sync lane makes for scrubbing
/// before it classifies.
pub fn push_refusal(stderr: &str) -> Option<Diagnosis> {
    // Exit code 1 is the shape of every measured refusal (`git push` exits 1 when
    // the remote refuses, as opposed to 128 for its own fatal errors). Pinning it
    // here rather than threading the real code keeps the ladder's exit-code-driven
    // arms — which read *stdout*, a stream the sync lane does not retain — out of
    // the answer instead of letting them degrade a text rule to `Unknown`.
    match classify(&GitFailure::new(1, stderr.as_bytes())) {
        diagnosis @ (Diagnosis::PushShallowRejected | Diagnosis::PushRemoteCheckedOut) => {
            Some(diagnosis)
        }
        _ => None,
    }
}

/// One worktree refusal of an integrate, recognised through the same ladder as
/// [`classify`], without a process exit code.
///
/// Same shape of caller as [`push_refusal`]: the sync lane reports a refusal as a
/// *value*, so the pull call site holds stderr and never builds a [`GitFailure`],
/// while rules 15/16 are the only place this project decides that
/// `would be overwritten by merge` is a different answer from the
/// `E_PULL_FAILED` catch-all. The pull lane is where those two rules matter most —
/// their corpus ids carry the pull and merge verb (`s4_pull_local_blocked`,
/// `s3_untracked_merge`) precisely because integrating is where a user meets them.
///
/// The meaning is shared with the checkout lane on purpose, the copy is not (rules
/// 15/16 map to `checkout.block.*`, which reads 「…会被目标分支覆盖」, and an update
/// switches no branch): a refusal returned here is re-keyed by the adapter through
/// [`crate::adapters::cli::pull_refusal_copy`]. Keeping the diagnosis in this module
/// and the sentence in the caller is the same split the sync lane already uses to
/// pick `E_PULL_AUTH` over a command-neutral transport code — the ladder says what
/// the state is, the command that asked decides how the sentence names itself.
///
/// Three arms, and only these:
/// - [`Diagnosis::CheckoutBlocked`] / [`Diagnosis::UntrackedBlocked`]: the refusal
///   DESIGN.md 2.10.4 lists under the update row, and each changes what the app does
///   next (stash-and-retry / delete-and-retry) rather than merely its wording.
/// - [`Diagnosis::DetachedHead`]: a detached HEAD is a state the *user* can leave in
///   one click (checkout a branch, then update again), so it must not arrive as the
///   generic 「更新失败」 line with no button. The measured text
///   (`rebase_clean_pull`/`merge_prog_pull`/`s4_detach_pull`) is one instruction —
///   `Please specify which branch you want to merge with` — and rule 24's own doc
///   calls answering it 「the pull failed」 a lie.
///
/// Everything else is `None`, meaning "keep the answer you were about to give",
/// never "nothing was recognised". In particular **conflict states are excluded**,
/// unlike [`push_refusal`]: a conflicted pull already has a dedicated surface (the
/// conflict banner and editor, 2.10.5), and a modal would compete with it.
///
/// Unlike [`push_refusal`] this entry takes the real exit code rather than pinning
/// one, because a pull refusal has no single code to pin: rules 15/16 are text-only,
/// but the family they guard reaches them at rc 1 from `git pull` *and* rc 2 from the
/// standalone merge engine (`s3_untracked_merge`), and every code-driven rule above
/// them reads the value this entry supplies. Pinning a number would therefore assert
/// a fact the corpus contradicts, and would feed a fiction to rules this function has
/// no opinion about — the failure direction [`classify`]'s own doc calls out about
/// stdout. A `None` code (the process died on a signal) answers `None` for the same
/// reason: without the code the code-driven half of the ladder cannot be evaluated at
/// all, and the adapter's text-driven verdict is the safe answer.
///
/// Takes the same credential-scrubbed text the caller is about to display, for the
/// reason spelled out on [`push_refusal`].
pub fn pull_refusal(stderr: &str, exit_code: Option<i32>) -> Option<Diagnosis> {
    // `git pull` exits 1 for the refusals in rules 15/16 (both measured) but 2 for
    // the untracked refusal raised by the standalone merge engine
    // (`s3_untracked_merge`), and rule 16 exists partly because that second shape
    // reaches it at rc 2 — so a pinned code here would drop a refusal this ladder
    // demonstrably recognises.
    let failure = match exit_code {
        Some(code) => GitFailure::new(code, stderr.as_bytes()),
        None => return None,
    };
    match classify(&failure) {
        diagnosis @ (Diagnosis::CheckoutBlocked
        | Diagnosis::UntrackedBlocked
        | Diagnosis::DetachedHead) => Some(diagnosis),
        _ => None,
    }
}

/// One refusal of a fetch, recognised through the same ladder as [`classify`].
///
/// Same shape of problem as [`push_refusal`] and [`pull_refusal`]: the fetch lane
/// classifies with its own marker list and never consults the ladder, so rule 25 —
/// the only place this project decides that `--unshallow on a complete repository`
/// is a different answer from a failed download — sat unreachable behind the lane's
/// `E_FETCH_FAILED` catch-all. A user who pressed 「拉全历史」 on a repository that
/// already has full history was told 「fetch failed」, which is false twice over:
/// nothing failed to fetch, and there is nothing to fix.
///
/// Deliberately narrow: `Some` only for [`Diagnosis::UnshallowRedundant`], the one
/// fetch answer that is a *state* rather than a transport event. Auth stays `None`
/// because the login affordance is chosen from the adapter's `AUTH_MARKERS` and an
/// answer here would put a dialog in front of a form (the same division
/// [`push_refusal`] documents); the transport family stays `None` because
/// `fetch.failed` plus the adapter's network recovery already own it, and rule 25
/// is a pure stderr rule that no transport text reaches. A `None` here therefore
/// means "keep the answer you were about to give", never "nothing was recognised".
///
/// Unlike [`push_refusal`] this entry threads the real exit code instead of
/// pinning one — the decision [`pull_refusal`] records, for the fetch lane's own
/// facts. The fetch call site *has* the code (the spawn retains it), so threading
/// is honest where pinning would not be: rule 25 reads only stderr and is reached
/// before every exit-code-driven arm, so pinning the measured rc 128 would assert
/// a fact the matched rule never consults, and the fetch family is not confined to
/// one code the way the measured push refusals are confined to rc 1. A `None` code
/// (the process died on a signal) answers `None` for [`pull_refusal`]'s reason: the
/// code-driven half of the ladder cannot be evaluated, and the adapter's text
/// verdict is the safe answer.
///
/// Takes the same credential-scrubbed text the caller is about to display, for the
/// reason spelled out on [`push_refusal`].
pub fn fetch_refusal(stderr: &str, exit_code: Option<i32>) -> Option<Diagnosis> {
    let failure = match exit_code {
        Some(code) => GitFailure::new(code, stderr.as_bytes()),
        None => return None,
    };
    match classify(&failure) {
        diagnosis @ Diagnosis::UnshallowRedundant => Some(diagnosis),
        _ => None,
    }
}

/// One refusal of a clone, recognised through the same ladder as [`classify`].
///
/// The clone lane is the last sync lane that never consulted this ladder: it
/// matched its own two marker lists (`AUTH_MARKERS` / `NETWORK_MARKERS` in the
/// adapter) and fell through to `E_CLONE_FAILED` for everything else. For the
/// majority of clone failures that answer is honest — a clone is one long
/// download, and "it did not complete" is what happened. It is a lie for two
/// shapes, both measured in `.tmp/r97-cloneprobe/work`: a remote that is not a
/// repository, and a destination that cannot receive anything. In both, git wrote
/// nothing and contacted nothing; the failure dialog's 「克隆失败」 plus a 重试
/// button told the user to re-run the exact command that git had refused in
/// advance.
///
/// Deliberately narrow, for the same reason as [`fetch_refusal`]: `Some` only for
/// [`Diagnosis::SourceNotARepository`] and [`Diagnosis::DestinationOccupied`].
///
/// * **Auth stays `None`** — the Clone dialog expands its credential form on the
///   adapter's `clone.auth_failed` key (measured dependency: `CloneDialog` branches
///   on it), which is the only way a user can finish an authentication refusal. A
///   modal in front of that form would replace the one working action with a dialog.
///   Rule 3c's `CredentialRejected` therefore remains unreachable from this entry.
/// * **The transport family stays `None`** — `clone.network_failed` plus
///   `RetrySameCommand` already own it, and 2.10.4's 「检查代理与证书 / 重试」 row is
///   written for exactly that state. Nothing here improves it.
/// * **`HostKeyUnverified` stays `None`** — the host-key dialog is reached through
///   the adapter's `Recovery::ReviewHostKey`, which `sync_recovery` already attaches
///   ahead of this consult; returning a diagnosis here would put the failure dialog
///   in front of the fingerprint dialog DESIGN.md 2.10.4 promises.
/// * **A `None` code answers `None`** — [`pull_refusal`]'s reason: without the code
///   the code-driven half of the ladder cannot be evaluated, and the adapter's
///   text-driven verdict is the safe answer. Unlike [`push_refusal`] this entry
///   threads rather than pins: the measured clone refusals here are all rc 128, but
///   `parent_is_usable`'s partial-success path reaches this classifier at rc 1, and
///   pinning 128 would feed a fiction to every rule this function has no opinion
///   about.
///
/// Takes the same credential-scrubbed text the caller is about to display, for the
/// reason spelled out on [`push_refusal`].
pub fn clone_refusal(stderr: &str, exit_code: Option<i32>) -> Option<Diagnosis> {
    let failure = match exit_code {
        Some(code) => GitFailure::new(code, stderr.as_bytes()),
        None => return None,
    };
    match classify(&failure) {
        diagnosis @ (Diagnosis::SourceNotARepository | Diagnosis::DestinationOccupied) => {
            Some(diagnosis)
        }
        _ => None,
    }
}

/// Classify one system-`git` result. The single entry point.
///
/// The rules form an ordered ladder evaluated against a lowercased stderr
/// (lowercasing mirrors the adapter's marker matching; `LC_ALL=C` keeps the
/// wording stable). Each rule's position is a decision, justified inline, and the
/// numbering is the source of truth for the ordering tests below. The ladder must
/// terminate in [`Diagnosis::Unknown`] — no fallback arm may guess.
///
/// # Why order matters at all
/// Several measured blocks contain *two* recognizable causes at once
/// (`longpaths_add` = long path + pathspec miss; `corrupt_loose_catfile2` =
/// corruption + "not a valid object name"; `perm_objects_commit` = permission +
/// "could not parse HEAD"). In each pair one cause *produced* the other, and the
/// ladder's job is to return the producer, because that is the one the user can
/// act on. Where the producer cannot be told from the text, the ladder returns
/// `Unknown` instead of choosing.
pub fn classify(failure: &GitFailure<'_>) -> Diagnosis {
    let lower = failure.stderr.to_lowercase();
    // stdout is decoded lazily and only where a rule reads it (rules 27/28), so
    // the common all-text path pays nothing for it.
    let stdout = || {
        failure
            .stdout
            .map(|bytes| String::from_utf8_lossy(bytes).to_lowercase())
    };

    // 1. rc 0 first: a zero exit is never a failure diagnosis (DESIGN 2.10.1),
    //    but rc 0 with the long-path warning is a *partial* answer and must be
    //    reported — it precedes every other rule because no non-zero rule may
    //    fire on a successful command (measured: `longpaths_status` rc 0,
    //    `push_ok`/`checkout_untracked` rc 0 with stderr text of their own).
    if failure.exit_code == 0 {
        return if lower.contains("filename too long") {
            Diagnosis::LongPathsWarning
        } else {
            Diagnosis::Success
        };
    }

    // 2. Long path (`longpaths_add`) above the pathspec rule: the measured
    //    stderr carries *both* "Filename too long" and "did not match any
    //    files"; the pathspec miss is produced by the path git could not open,
    //    so classifying it as a plain pathspec typo would hide the fix.
    if lower.contains("filename too long") {
        return Diagnosis::LongPathsBlocked;
    }

    // 3. SSH host-key refusal ahead of everything that reads generic apology
    //    text. Measured `ssh_unknown_host_strict` and `ssh_changed_host_key`
    //    (rc 128) both close with `Host key verification failed.` and both
    //    contain `Please make sure you have the correct access rights` — the
    //    same tail the transport lane prints — plus `Please contact your system
    //    administrator` in the changed-key case. Position here is a stability
    //    choice for the host-key line itself; the *next* rule is a correctness
    //    requirement.
    if lower.contains("host key verification failed") {
        return Diagnosis::HostKeyUnverified;
    }

    // 3b. SSH key refusal, strictly ahead of the write-blocked rule (13): the
    //     measured bytes are `git@github.com: Permission denied (publickey).`,
    //     which *contains* rule 13's `permission denied` marker. Run in the
    //     other order and a wrong SSH key is reported as a filesystem
    //     permission problem — the two have nothing in common (an ACL fix versus
    //     picking another key), so the parenthetical naming the auth mechanism
    //     must win. Measured `ssh_accept_new_publickey_denied` (rc 128); the
    //     host-key blocks contain neither `publickey` nor `permission denied`,
    //     so rules 3 and 3b cannot compete for the same block.
    if lower.contains("permission denied (publickey)") {
        return Diagnosis::SshKeyRejected;
    }

    // 3c-bis. Git could not run the credential helper, strictly ahead of 3c:
    //     every measured helper failure (`credential_helper_failure` documents
    //     the four families) closes with the same `fatal: could not read
    //     Username for '…': terminal prompts disabled` line 3c matches, and the
    //     helper's own diagnostic sits above it. Run 3c first and a helper that
    //     could not start is reported as a refused credential, which sends the
    //     user to a login dialog whose save path goes through that same helper —
    //     the incident this arm exists for. The ` get: line 1: ` needle is the
    //     shell's report for `credential-helper-get`, so it cannot catch the
    //     `bash: line 1: /dev/tty` of `s1_https401_notty`, which stays 3c.
    if credential_helper_failure(&lower) {
        return Diagnosis::CredentialHelperFailed;
    }

    // 3c. HTTPS credential refusal, with the same correctness requirement as 3b:
    //     `s1_https401_notty` ends with `fatal: could not read Username for
    //     'https://…': No such file or directory` — rule 13's marker. Run below 13
    //     and a refused credential is reported as a broken path. The two markers
    //     are the measured refusals of the credential step itself:
    //     `fatal: Authentication failed for '…'` (s1_https401_authfail,
    //     s1_http401_authfail, s1_fetch401_authfail) and `could not read Username
    //     for '…'` (s1_https401_noprompt, s1_https401_notty, s1_fetch401_noprompt).
    //     Neither appears in the 403 block `s1_https403_authfail` (its only fatal
    //     line is `unable to access …: The requested URL returned error: 403`), so
    //     an HTTP-level refusal stays rule 20's TransportFailure — measured, not
    //     assumed. Below rules 3/3b by disjointness (no measured HTTPS block
    //     contains the host-key or publickey text), and strictly below 3c-bis:
    //     a helper that could not run shares this rule's closing line and is the
    //     distinct state `CredentialHelperFailed` names. The adapter's sync-lane
    //     AUTH_MARKERS still mint `E_*_AUTH` for push/fetch/pull/clone first
    //     (module doc), so on those commands this arm is a backstop, and on every
    //     other command it is the only credential answer there is.
    if lower.contains("authentication failed for") || lower.contains("could not read username") {
        return Diagnosis::CredentialRejected;
    }

    // 3d. A remote that is not a repository, and a destination that cannot
    //     receive anything. Both are state-shaped refusals git writes with no
    //     shared vocabulary, measured in `.tmp/r97-cloneprobe/work` and
    //     `.tmp/r97-http404` (git 2.56.0.windows.2, `LC_ALL=C`,
    //     `GIT_TERMINAL_PROMPT=0`), all rc 128. The remote has three wordings:
    //     `fatal: '<abs>' does not appear to be a git repository` (a nonexistent
    //     absolute path and an existing non-repository directory, byte-identical),
    //     `fatal: repository '<rel>' does not exist` (a relative miss and an
    //     existing empty directory), and `fatal: repository '<url>' not found` (the
    //     smart-HTTP 404, measured against a local server — the single most common
    //     result of a mistyped or moved remote URL, and until now it fell through to
    //     the generic `clone.failed` catch-all with a 重试 button). The destination
    //     is `fatal: destination path '<name>' already exists and is not an empty
    //     directory.`
    //
    //     The rule is named for the *state*, not for clone, because the bytes are
    //     not clone-specific: `git ls-remote ./plain` prints the identical
    //     「does not appear to be a git repository」 block, `git fetch` in a clone
    //     whose source directory was deleted prints it too, and `git ls-remote`
    //     against the 404 server prints the identical 「not found」 line (all
    //     measured). A clone-named diagnosis would tell a user who fetched from a
    //     vanished share that their clone was misconfigured.
    //
    //     The HTTP 401 refusal — `fatal: Authentication failed for '<url>'`
    //     (measured against the same server in `401` mode) — is deliberately NOT
    //     this rule's: it is caught by the auth lane above (rule 3c and the
    //     adapter's `AUTH_MARKERS`), and this rule's needles never match it.
    //
    // Placement is load-bearing in three directions:
    // * **above rule 4** — the two needles are disjoint today: git's wording
    //   「does not appear to be a git repository」 contains the *string* 「a git
    //   repository」 but not rule 4's needle 「not a git repository」 (the negation
    //   sits in 「does not appear」), so neither rule can steal the other's measured
    //   text. The order still decides a case that can genuinely arrive: git prints
    //   several fatal lines in one block, and a future git that *adds* 「is not a
    //   git repository」 phrasing to a remote-not-found block (or a command that
    //   runs both checks and prints both verdicts) would match both needles. Rule
    //   4's recovery is 打开父目录/初始化仓库 — advice for *this* folder — so the
    //   rule naming the *remote* must win, and putting it first guarantees that
    //   without anyone re-deriving the intent later.
    // * **above rule 20** — the remote shapes carry
    //   `Could not read from remote repository`, and rule 20 must stay free of
    //   that sentence for the reason its own comment and the adapter's
    //   `NETWORK_MARKERS` both give. The transport-shaped texts this rule could
    //   steal are disjoint: rule 20 needs `unable to access` / `connect to host`
    //   / `connection timed out` / `tls connect error`, none of which appear in
    //   the measured not-a-repository blocks (measured DNS/refused shapes D, H, I
    //   all carry one of those four and none of this rule's needles).
    // * **below rules 3/3b/3c** — a credential or host-key refusal names the
    //   auth/host-key state explicitly, and every measured refusal of that
    //   family (`Permission denied (publickey).`, `Host key verification
    //   failed.`) ends with `Could not read from remote repository` *plus* this
    //   rule's neighbour sentence 「and the repository exists」 — which is exactly
    //   why this rule must not key on that trailer. It keys only on the two
    //   needles above, neither of which any measured auth/host-key block
    //   contains.
    //
    // The destination rule shares the slot because the two are mutually
    // exclusive by construction: git refuses an occupied destination before it
    // reads the remote, so its block never carries remote wording. It stays a
    // separate diagnosis rather than a variant of the first because the two need
    // opposite advice — one asks for a different source, the other for a
    // different directory — and the copy is keyed off this enum, not off the text.
    //
    // The two bare-word needles are anchored to git's own quoting — `' does not
    // exist` and `' not found`, each led by the ASCII apostrophe git wraps the
    // offending name in (`fatal: repository '<x>' does not exist` / `not found`,
    // both measured). A bare `does not exist` would also match git's filesystem
    // errno text and any future sentence reusing the phrase; anchoring makes the
    // needle mean "git's repository-not-found verdict for a quoted name" and
    // nothing else. The measured cost is nil — every captured repository-not-found block
    // quotes the name — and it drops the false positive the corpus grep only *counted*
    // absent: 0 `does not exist`, 0 `' not found` in `.tmp/errcap/corpus.txt`,
    // `.tmp/errcap/corpus5.txt`, `.tmp/errcap/s4.blocks.txt`; the 3 `command not found`
    // lines there are filter output and match neither needle.
    if lower.contains("does not appear to be a git repository")
        || lower.contains("' does not exist")
        || lower.contains("' not found")
        || lower.contains("already exists and is not an empty directory")
    {
        return if lower.contains("already exists and is not an empty directory") {
            Diagnosis::DestinationOccupied
        } else {
            Diagnosis::SourceNotARepository
        };
    }

    // 4. Not a repository: text is unique and the state invalidates every later
    //    rule (nothing else can be true outside a repo), so it goes early.
    if lower.contains("not a git repository") {
        return Diagnosis::NotARepository;
    }

    // 5. Index lock before the ref-lock rule: both share git's
    //    `Unable to create '<path>': …` shape; the file name disambiguates
    //    (`index.lock` vs `cannot lock ref`), the order only fixes which text
    //    wins if a future git build blurs that (the index answer is the more
    //    actionable one, mapping to the existing E_INDEX_LOCK code).
    if lower.contains("unable to create") && lower.contains("index.lock") {
        return Diagnosis::IndexLock;
    }

    // 6. Ref lock (`ref_lock`).
    if lower.contains("cannot lock ref") {
        return Diagnosis::RefLock;
    }

    // 7. Identity. Measured three closings of the same block: `fatal: empty ident
    //    name (for <>) not allowed` (`identity_unknown`), `fatal: unable to
    //    auto-detect email address (got '…(none)')` (`identity_autodetect`,
    //    `identity_committer_unknown`) — and two headers, `Author identity
    //    unknown` and `Committer identity unknown` (the committer variant has
    //    *no* "author" text at all, so a header-only rule would miss it). All
    //    three measured at rc 128. Ahead of the gpg rule (12): a signing failure
    //    with missing identity prints identity text too, and identity is the
    //    actionable half.
    if lower.contains("author identity unknown")
        || lower.contains("committer identity unknown")
        || lower.contains("empty ident name")
        || lower.contains("unable to auto-detect email address")
    {
        return Diagnosis::IdentityMissing;
    }

    // 8. Git LFS ahead of the corruption, write-blocked and transport rules.
    //    Measured six shapes: `lfs_missing_binary_add2`/`lfs_missing_binary_
    //    checkout` (rc 128, `git-lfs filter-process: line 1: git-lfs: command
    //    not found` + `fatal: big.bin: clean filter 'lfs' failed` / `smudge
    //    filter lfs failed`), `lfs_filter_spawn_fail` (rc 128, `error: external
    //    filter '…' failed 127`), `lfs_smudge_download_fail` (rc 128, `error:
    //    external filter 'git-lfs filter-process' failed`), `lfs_pull_fail` (rc
    //    **2**, `Failed to fetch some objects from ''`), `lfs_unknown_command`
    //    (rc **127**, `Error: unknown command "…" for "git-lfs"`). The exit
    //    codes span 2/127/128, so only text can identify the family. It must
    //    precede the transport rule (20) because `lfs_pull_fail` — whose whole
    //    stderr is `batch request: missing protocol: ""` / `Failed to fetch some
    //    objects from ''` — is captured by this rule's third marker and reads
    //    like a fetch failure to a weaker rule. The LFS answer is the actionable
    //    one (install the tool) whereas the transport answer is "check the
    //    network". Today the two marker sets are disjoint (measured: no LFS block
    //    contains `unable to access`/`connect`/`tls`), so the order is a policy
    //    that keeps them that way. `lfs_checkout_skip_missing` exits **0** and is
    //    already `Success` by rule 1 — that skip is not a failure.
    if lower.contains("git-lfs")
        || lower.contains("filter 'lfs'")
        || lower.contains("external filter")
        || lower.contains("failed to fetch some objects")
    {
        return Diagnosis::LfsUnavailable;
    }

    // 9. Object corruption ahead of the invalid-object-name rule (24): measured
    //    `corrupt_loose_catfile2` prints `error: header for <oid> too long,
    //    exceeds 32 bytes` and then `fatal: Not a valid object name <oid>` — the
    //    name-resolution failure is *produced by* the unreadable object, and
    //    telling the user "that object name is wrong" would send them to the
    //    one place there is nothing to fix. Markers are the six measured shapes
    //    across `corrupt_loose_*`/`corrupt_pack_*`; rc is 1, 3, 19 or 128 there,
    //    so no code check is possible. `corrupt_object_cat` (rc 128, `fatal: Not
    //    a valid object name `) contains none of these markers and correctly
    //    falls through to rule 24.
    if lower.contains("is corrupt")
        || lower.contains("object corrupt or missing")
        || lower.contains("pack checksum mismatch")
        || lower.contains("index crc mismatch")
        || lower.contains("cannot unpack ")
        || lower.contains("inflate returned")
        || lower.contains("header for ")
        || lower.contains("unable to unpack header")
    {
        return Diagnosis::ObjectCorrupt;
    }

    // 10. Full disk, keyed to `strerror(ENOSPC)` because git relays the C-library
    //     string (`error: unable to write file …: No space left on device`).
    //     UNMEASURED — see the variant doc and the list at the bottom; this is
    //     the one documented exception to the evidence rule. Ahead of the
    //     write-blocked rule (13) purely so that the two filesystem arms have a
    //     fixed precedence if git ever phrases a full disk as a permission
    //     failure: "free space and retry" is a different instruction from "fix
    //     your ACL", and a disk-full user who is told to edit permissions loses
    //     time.
    if lower.contains("no space left on device") {
        return Diagnosis::DiskFull;
    }

    // 11. Unsafe ownership ahead of the write-blocked rule: `dubious_ownership`
    //     (rc 128) contains no permission marker today, so this is a stability
    //     position, but the two states must never collapse — nothing is
    //     un-writable here, and the remedy is a trust decision the user makes
    //     explicitly (`git config --global --add safe.directory <path>`, printed
    //     verbatim by git).
    if lower.contains("dubious ownership") {
        return Diagnosis::UnsafeOwnership;
    }

    // 12. GPG signing, ahead of the write-blocked rule for a measured reason:
    //     `gpg_missing` starts with `error: cannot spawn definitely-not-gpg: No
    //     such file or directory`, which contains rule 13's `no such file or
    //     directory` marker. Run in the other order and a broken `gpg.program`
    //     is reported as a filesystem problem. The marker chosen is git's own
    //     signing line; `fatal: failed to write commit object` is deliberately
    //     not a marker — it is the generic post-signature tail and would be
    //     wrong for a genuine write failure.
    if lower.contains("gpg failed to sign the data") {
        return Diagnosis::GpgSignFailed;
    }

    // 13. Write refused by the filesystem (`perm_ro_dir_create_denied` rc
    //     **255**, `perm_objects_add`/`perm_objects_commit`/`perm_init_chdir_
    //     denied`/`writefail_enoent_drive` rc 128, corpus5 `s4_busy_index_add`/
    //     `s4_busy_index_commit`/`s4_busy_index_status` rc 128, `s4_busy_file_
    //     restore` rc **255**): `Permission denied`, `insufficient permission for
    //     adding an object`, `cannot chdir to …:
    //     Permission denied`, `fatal: Invalid path 'Z:/nope': No such file or
    //     directory`, and the Windows file-busy shapes — `fatal: .git/index:
    //     index file open failed: Permission denied` (an app holds the index
    //     open, so opening it is refused with EACCES) and `error: unable to
    //     unlink old 'a.txt': Invalid argument` (a held file cannot be
    //     unlinked). Both land in this arm because DESIGN.md 2.10.4 「文件被占
    //     用·无权限」 is one row: "another program holds this file or you lack
    //     the rights" is the same user question, and the measured rc proves the
    //     code cannot split or confirm anything anyway: the same
    //     `index file open failed: Permission denied` text carries 128 in all
    //     three `s4_busy_index_*` blocks, the same unlink text exits **1** in
    //     `s4_busy_file_force` — where the switch itself completed and stderr
    //     also reads `Switched to branch 'other'` — and **255** in
    //     `s4_busy_file_restore`. Note what the corpus proves this arm must NOT
    //     claim: no measured block ever prints `device or resource busy` or
    //     `Resource temporarily busy` — Windows surfaces a held file as
    //     `Permission denied`/`Invalid argument`, so those strings are not
    //     markers and the UNMEASURED row below records the negative.
    //     Below the unmerged rules on purpose (14): `rebase_prog_*`
    //     prints its own remedy and the conflict state is what the user must
    //     clear first, so if a future git build prints both, the conflict wins.
    //     `No such file or directory` is included because a broken *location* is
    //     the same user problem as an ACL, and both strings are `strerror` text;
    //     rules 3b, 3c and 12 have already taken the three measured texts that
    //     share those markers for another meaning.
    if lower.contains("permission denied")
        || lower.contains("insufficient permission")
        || lower.contains("cannot chdir")
        || lower.contains("invalid path")
        || lower.contains("no such file or directory")
        || lower.contains("unable to unlink")
    {
        return Diagnosis::WriteBlocked;
    }

    // 14. Unmerged index ahead of every other "you cannot do that yet" rule.
    //     Measured five wordings for the same state (`merge_head_exists`,
    //     `merge_prog_commit`, `rebase_prog_commit`, `s3_commit_unmerged`,
    //     `s3_pull_unmerged`, `merge_prog_pull`, `checkout_blocked_local`,
    //     `s3_checkout_index`, `rebase_prog_checkout_file`): `… is not possible
    //     because you have unmerged files.`, `error: you need to resolve your
    //     current index first`, `error: path 'a.txt' is unmerged`, and the shared
    //     closing `fatal: Exiting because of an unresolved conflict.` The conflict
    //     state is the blocking fact in all of them, so it must beat the sequencer
    //     refusal (16b) — a user mid-rebase who runs `git merge` is blocked by
    //     *conflicts*, not by the sequencer, and the fix offered differs.
    if lower.contains("you have unmerged files")
        || lower.contains("resolve your current index first")
        || lower.contains("exiting because of an unresolved conflict")
        || lower.contains("is unmerged")
    {
        return Diagnosis::UnmergedFiles;
    }

    // 15. Checkout/merge refusal caused by the user's own changes. Measured
    //     `checkout_overwrite` (`Your local changes to the following files would
    //     be overwritten by checkout:`) and `s4_pull_local_blocked` (`… would be
    //     overwritten by merge:`) — checkout, merge and pull all end in the same
    //     "commit or stash first" instruction, so both verbs map to this arm and
    //     to `Recovery::StashThenRetry`. It must precede 16 because the untracked
    //     refusal shares `would be overwritten by` and differs only in the word
    //     before the colon, so the two are told apart by the longer phrase.
    if lower.contains("would be overwritten by checkout")
        || lower.contains("would be overwritten by merge")
    {
        return if lower.contains("untracked working tree files") {
            Diagnosis::UntrackedBlocked
        } else {
            Diagnosis::CheckoutBlocked
        };
    }

    // 16. Untracked files would be replaced (`s3_untracked_checkout` rc 1,
    //     `s3_untracked_merge` rc **2**): `error: The following untracked working
    //     tree files would be overwritten by checkout:` / `…by merge:`. Reached
    //     only when 15's shorter phrase did not match — measured text contains
    //     both, so in practice this arm is the net for a future git build that
    //     drops the verb from the header line; keeping it means the family cannot
    //     silently fall to `Unknown`. Different arm from 15 because the safe
    //     action is irreversible: an untracked file has no second copy anywhere,
    //     so the button must delete *named* paths after confirmation
    //     (`Recovery::DiscardUntrackedAndRetry`, `Recovery::is_destructive`)
    //     rather than offer a stash that would never contain them.
    if lower.contains("untracked working tree files would be overwritten") {
        return Diagnosis::UntrackedBlocked;
    }

    // 16b. A sequencer is mid-flight and refuses the new command
    //     (`rebase_prog_rebase_again`/`rebase_clean_rebase_again`,
    //     `rebase_prog_switch`, corpus5 `s2_cpick_switch_main` and
    //     `s2_revert_switch_side`, all rc 128): `fatal: It seems that there is already a
    //     rebase-merge directory`, `fatal: cannot switch branch while
    //     rebasing` / `cherry-picking` / `reverting` — all three verbs measured,
    //     each cherry-pick/revert refusal closing with its own
    //     `Consider "git <verb> --quit" or "git worktree add".` line. Below 14 so
    //     the conflicted case stays `UnmergedFiles` (the
    //     measured `rebase_prog_merge`/`_pull`/`_commit` and the corpus5
    //     `s2_cpick_*`/`s2_revert_*` unmerged blocks print the unmerged
    //     wording, not this one), and below 15/16 because `merge_prog_rebase` and
    //     the s4 captures are blocked by local changes, not by the sequencer.
    if lower.contains("already a rebase-merge directory")
        || lower.contains("cannot switch branch while rebasing")
        || lower.contains("cannot switch branch while cherry-picking")
        || lower.contains("cannot switch branch while reverting")
    {
        return Diagnosis::OperationInProgress;
    }

    // 16c. A rebase or cherry-pick stopped on a conflict (`rebase_start_conflict`,
    //     `s3_rebase_stop`, corpus5 `s2_cpick_stop`, rc 1): `error: could not apply
    //     <sha>… <subject>` plus the `hint:` lines. Ahead of 16c-bis and 16d because
    //     all three read as "the sequencer would not proceed", but this one already
    //     started and left conflicts: the user is *inside* the operation, not
    //     outside it, and the resolution UI owns what comes next. The marker is
    //     git's shared opener for rebase and cherry-pick (`s2_cpick_stop` prints
    //     exactly `error: could not apply 5f8bbf7... s2c`), which is why one arm
    //     covers both verbs; revert's different opener gets 16c-bis.
    if lower.contains("could not apply ") {
        return Diagnosis::RebaseStoppedOnConflict;
    }

    // 16c-bis. A revert stopped on a conflict (corpus5 `s2_revert_stop`, rc 1):
    //     `error: could not revert <sha>… <subject>` plus the
    //     `hint: … "git revert --continue"` lines, stdout carrying the same
    //     `CONFLICT (content)` report. Immediately after 16c because the two openers
    //     are mutually exclusive by git's own wording (`could not revert ` never
    //     contains `could not apply `), so the order is a readability choice — but
    //     the *separation* is forced by the corpus, not chosen: a revert stop needs
    //     the revert sequencer's continue/abort, and printing continue-the-rebase
    //     prose over it is the lie the merge/rebase split already exists to prevent
    //     (variant doc).
    if lower.contains("could not revert ") {
        return Diagnosis::RevertStoppedOnConflict;
    }

    // 16d. The rebase could not start because the worktree or index is dirty
    //     (`s4_rebase_unstaged`, `s4_rebase_index_dirty`, and the double-marker
    //     `merge_prog_rebase`, all rc 1): `error: cannot rebase: You have unstaged
    //     changes.` / `…Your index contains uncommitted changes.` + `error: Please
    //     commit or stash them.` Same meaning and remedy as 15 (`StashThenRetry`)
    //     but a different sentence, so it needs its own marker; `merge_prog_rebase`
    //     proves the two markers co-occur, which is why one rule tests the shared
    //     prefix instead of each tail.
    if lower.contains("cannot rebase:") {
        return Diagnosis::CheckoutBlocked;
    }

    // 16e. Detached HEAD: the command had nothing sensible to do
    //     (`rebase_clean_pull`, `merge_prog_pull`, `s4_detach_pull`, rc 1): `You
    //     are not currently on a branch.` / `Please specify which branch you want
    //     to merge with.` This is a *normal state* (DESIGN.md 2.10.1 lists it as
    //     one) — during a rebase it is the expected one — so the generic path
    //     would tell a lie ("the pull failed") where the truth is "pick a branch".
    //     What matters here is that it is a text rule, so the rc-1 arms below never
    //     have to guess it from the code.
    if lower.contains("you are not currently on a branch") {
        return Diagnosis::DetachedHead;
    }

    // 16f. The wanted branch is checked out in another worktree (corpus5
    //      `s5_worktree_checkout` / `s5_worktree_switch`, rc 128): `fatal:
    //      'wtbranch' is already used by worktree at '<path>'` — one line, no
    //      other marker, so no measured block competes with it; the position among
    //      the 16x refusals just keeps the "a checkout was refused for a state
    //      reason" family together (variant doc). Not the worktree lane: that one
    //      (`domain/worktree.rs::classify_worktree_error`) classifies `git worktree
    //      …` output before this module runs and keeps its own
    //      `worktree.branch_in_use` key for it; this arm is the checkout/switch
    //      side of the same DESIGN.md 2.10.4 row and carries the state-level
    //      meaning (`branch.checked_out`, reused from `adapters/git2.rs`).
    if lower.contains("is already used by worktree") {
        return Diagnosis::BranchCheckedOut;
    }

    // 16g. Amending with no commit to amend (corpus5 `s5_amend_unborn`, rc 128):
    //      `fatal: You have nothing to amend.` — a lone line whose only competitor
    //      in the ladder would be rule 28's stdout check for `nothing to commit`
    //      (different stream, different sentence, and rule 28 cannot fire because
    //      this stderr is not empty). Placed with the other state refusals; the
    //      marker is git's whole sentence rather than the looser `nothing to
    //      amend` fragment so a future hook printing that phrase in advice text
    //      cannot trip the arm (same caution rules 12/16x apply to their openers).
    if lower.contains("you have nothing to amend") {
        return Diagnosis::NothingToAmend;
    }

    // 17a. Shallow push refusal, ahead of the generic `[remote rejected]` catch
    //      below: the measured refusal reuses that exact status line, and the
    //      parenthetical reason is the only part that changes the advice. Left
    //      to rule 17 it becomes "a hook declined your push" + a Pull & Retry
    //      button, and both are wrong — no hook ran, and fetching cannot make a
    //      shallow history complete. Measured: ` ! [remote rejected] HEAD ->
    //      main (shallow update not allowed)`.
    if lower.contains("shallow update not allowed") {
        return Diagnosis::PushShallowRejected;
    }

    // 17b. Remote's checked-out-branch refusal, same reasoning as 17a: it also
    //      carries `[remote rejected]`, but its reason is the remote's own
    //      `receive.denyCurrentBranch` default, measured as
    //      `(branch is currently checked out)` plus the `refusing to update
    //      checked out branch` block. Marker is the parenthetical only, because
    //      the `remote: `-prefixed block is user-configurable wording on a
    //      machine we do not control while the status reason is protocol text.
    if lower.contains("branch is currently checked out") {
        return Diagnosis::PushRemoteCheckedOut;
    }

    // 17. Hook decline ahead of non-fast-forward: both measured pushes end with
    //     the shared line `error: failed to push some refs to …`, so the common
    //     marker must not lead; `pre-receive hook declined` is the specific one
    //     and the rejection-status line `! [remote rejected]` never contains the
    //     nff marker `! [rejected] ` as a substring — ordering keeps that
    //     non-overlap a policy, not a coincidence. The two other measured
    //     `[remote rejected]` reasons are handled above (17a/17b) for the same
    //     reason this rule sits above 18: the catch-all must not speak for
    //     refusals whose advice is different.
    if lower.contains("pre-receive hook declined") || lower.contains("[remote rejected]") {
        return Diagnosis::PushHookDeclined;
    }

    // 18. Non-fast-forward (`non_fast_forward`, `push_rejected_fetch_first`).
    if lower.contains("non-fast-forward") {
        return Diagnosis::PushNonFastForward;
    }

    // 19. No push destination (`no_upstream`). Ahead of the transport rule:
    //     both concern pushing without a remote, but this text proves the local
    //     config failed before any connection was attempted.
    if lower.contains("no configured push destination") {
        return Diagnosis::NoPushDestination;
    }

    // 20. Transport (`auth_no_prompt`, `ssh_strict`). Markers are the lowercase
    //     forms of the measured fragments; `Could not read from remote
    //     repository` is excluded with the adapter's NETWORK_MARKERS reasoning
    //     (git prints it for a plain missing path too). Deliberately does not
    //     re-split auth vs network — the adapter's sync-lane codes own that
    //     (module doc).
    if lower.contains("unable to access")
        || lower.contains("tls connect error")
        || lower.contains("connection timed out")
        || lower.contains("connect to host")
    {
        return Diagnosis::TransportFailure;
    }

    // 21. Unknown revision ahead of the pathspec rule: git's `ambiguous
    //      argument` text contains "not in the working tree", and a future git
    //      build might phrase the miss as a non-match; the revision reading is
    //      the more specific claim and must not be pre-empted (measured text is
    //      disjoint from "did not match any files", so today the order is a
    //      stability choice, not a correctness one).
    if lower.contains("unknown revision or path not in the working tree") {
        return Diagnosis::UnknownRevision;
    }

    // 22. Invalid upstream name (`rebase_in_progress` measured a mismatch — see
    //     the variant doc). Ahead of pathspec: disjoint today, but "invalid
    //     upstream" names a precise config-level failure.
    if lower.contains("invalid upstream") {
        return Diagnosis::UpstreamInvalid;
    }

    // 23. Pathspec no-match (`permission_denied` measured a mismatch — see the
    //     variant doc). Reached only after the long-path rule (2) so a
    //     long-path-caused miss never lands here.
    if lower.contains("did not match any files") {
        return Diagnosis::PathspecNoMatch;
    }

    // 24. Invalid object name (`corrupt_object_cat` measured a mismatch: this
    //     is name resolution, not corruption).
    if lower.contains("not a valid object name") {
        return Diagnosis::InvalidObject;
    }

    // 25. Unshallow on a complete repository (`shallow_fetch_deepen`).
    if lower.contains("--unshallow on a complete repository") {
        return Diagnosis::UnshallowRedundant;
    }

    // 26. Porcelain version (`am_bogus`).
    if lower.contains("unsupported porcelain version") {
        return Diagnosis::PorcelainUnsupported;
    }

    // 27. Conflict stop announced only through the exit code. `merge_conflict`
    //     and the second capture of the same state exit 1 with *empty stderr*
    //     and the conflict report on stdout, so the code alone is not evidence:
    //     rc 1 with both streams empty is equally [`Diagnosis::Unknown`], and rc
    //     1 with empty stderr is *also* what a no-op commit produces
    //     (`s3_nothing_to_commit`, `s4_commit_unstaged`). Hence the stdout read.
    //     Below every stderr rule on purpose — `precommit_fail` measures rc 1
    //     with arbitrary hook text, and a hook that prints to stdout while
    //     echoing a conflict-shaped summary must not outrank its own stderr.
    if failure.exit_code == EXIT_STOPPED_ON_CONFLICT && failure.stderr.trim().is_empty() {
        let out = stdout();
        if let Some(out) = out.as_deref() {
            // `Automatic merge failed` is git's closing line of the same report
            // (`merge_conflict`); a future git build may print one and not the
            // other, so either phrase proves the stop.
            if out.contains("merge conflict in") || out.contains("automatic merge failed") {
                return Diagnosis::MergeStoppedOnConflict;
            }

            // 28. Nothing was committed (`s3_nothing_to_commit`,
            //     `s4_commit_unstaged`). Both are exit-1 "your command was
            //     understood but there was nothing to do", and both print the
            //     whole explanation on stdout with empty stderr. They use
            //     different phrases — `nothing to commit, working tree clean`
            //     for a clean tree, `no changes added to commit` when files are
            //     modified but unstaged — so a commit flow needs both to avoid
            //     falling through to Unknown. Separated from 27 rather than
            //     merged into one "exit 1, nothing else matched" arm because the
            //     remedies differ: 27 opens conflict resolution, 28 is an
            //     information card with no action at all.
            if out.contains("nothing to commit") || out.contains("no changes added to commit") {
                return Diagnosis::NothingToCommit;
            }
        }
    }

    // 29. Signal death (`lfs_missing`): rc 139 with empty stderr is the one
    //     measured crash. Kept separate from the rc-1 arm because a segfault is
    //     not a git diagnosis at all and must not borrow conflict semantics.
    if failure.exit_code == EXIT_SIGSEGV && failure.stderr.trim().is_empty() {
        return Diagnosis::Crashed;
    }

    // 30. Honest default. Everything unmatched — including unrecognized text
    //     with rc 128, empty stderr with other codes, and hook output like
    //     `precommit_fail`'s — lands here with the clipped raw text.
    //
    // UNMEASURED: rows DESIGN.md 2.10.4 lists but the corpus never captured —
    // each needs a dedicated capture before a variant may exist here.
    // corpus5 (`s1_*`–`s5_*`) closed two former rows of this list — HTTPS
    // credential refusal (now rule 3c) and cherry-pick/revert refusals outside a
    // rebase (now rule 16b) — and turned the 「文件被占用」 row into the measured
    // negative below; the rest still has no capture:
    // - submodule failures are *captured* now (corpus5 `s3_update_*`) but are
    //   deliberately not this ladder's: `fatal: transport 'file' not allowed` and
    //   `Direct fetching of that commit failed` are already classified by the
    //   submodule lane (`domain/submodule.rs::classify_submodule_error` →
    //   `submodule.transport_blocked` / `submodule.commit_missing`), which runs
    //   before `Output::failure` for every submodule command; adding rules here
    //   would mint a second, competing answer for one state (module doc's
    //   no-duplication rule).
    // - LFS smudge skipped but the command succeeding (`lfs_skip_pull`'s
    //   `Skipped checkout for "big.bin"` rides on rc 0, so rule 1 short-circuits
    //   it; DESIGN 2.10.4 wants a warning, not a failure — needs a dedicated
    //   warning lane, not an error variant).
    // - full disk is measured only through `strerror(ENOSPC)` (rule 10). The
    //   「文件被占用」 sibling is measured now (corpus5 `s4_busy_*`) and its
    //   measured *negative* is recorded in rule 13: this platform never prints
    //   `device or resource busy` or `Resource temporarily busy` for a held
    //   file — git relays the Win32 refusal as `Permission denied` (index held
    //   open) or `Invalid argument` (unlink blocked), so those two strerror
    //   strings stay unmarked and a hypothetical Linux build's wording of the
    //   same state is an open question, not a rule.
    Diagnosis::Unknown {
        exit_code: failure.exit_code,
        stderr: clip(&failure.stderr),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Corpus-shaped input (the adapter hands bytes over; tests borrow &str).
    fn failure<'a>(exit_code: i32, stderr: &'a str) -> GitFailure<'a> {
        GitFailure::new(exit_code, stderr.as_bytes())
    }

    /// The corpus builds its long-path fixtures by repeating characters:
    /// `longpaths_status`/`longpaths_add` warn about 10 directory components of
    /// 40 `a` each (measured: component length 40, 10 components, trailing
    /// separator), and `longpaths_add`'s pathspec adds 200 `b` plus ".txt"
    /// under the capture repo root `D:/item/ai-git/.tmp/errcap/r`. Tests
    /// rebuild those names exactly instead of pasting 1 KB literals.
    fn long_dir() -> String {
        "a".repeat(40)
    }

    fn long_warning() -> String {
        format!(
            "warning: could not open directory '{}': Filename too long",
            (long_dir() + "/").repeat(10)
        )
    }

    #[test]
    fn not_a_repo() {
        let d = classify(&failure(
            128,
            "fatal: not a git repository (or any of the parent directories): .git\n",
        ));
        assert_eq!(d, Diagnosis::NotARepository);
        assert_eq!(d.message_key(), "error.not_a_repository");
        assert_eq!(d.error_code(), "E_NOT_A_REPOSITORY");
    }

    #[test]
    fn identity_unknown() {
        let stderr = "Author identity unknown\n\n*** Please tell me who you are.\n\nRun\n\n  git config --global user.email \"you@example.com\"\n  git config --global user.name \"Your Name\"\n\nto set your account's default identity.\nOmit --global to set the identity only in this repository.\n\nfatal: empty ident name (for <>) not allowed\n";
        let d = classify(&failure(128, stderr));
        assert_eq!(d, Diagnosis::IdentityMissing);
        assert_eq!(d.recovery(), Recovery::SetIdentity);
        assert_eq!(d.error_code(), "E_AUTHOR_IDENTITY");
    }

    #[test]
    fn index_lock() {
        let stderr = "fatal: Unable to create 'D:/item/ai-git/.tmp/errcap/r/.git/index.lock': Is a directory\n";
        // `index_lock` and `index_lock_commit` captured byte-identical text.
        assert_eq!(classify(&failure(128, stderr)), Diagnosis::IndexLock);
        assert_eq!(classify(&failure(128, stderr)).error_code(), "E_INDEX_LOCK");
    }

    #[test]
    fn ref_lock() {
        let stderr = "error: cannot lock ref 'HEAD': Unable to create 'D:/item/ai-git/.tmp/errcap/r/.git/HEAD.lock': File exists.\n\nAnother git process seems to be running in this repository, or the lock file may be stale\nfatal: unable to update HEAD\n";
        let d = classify(&failure(128, stderr));
        assert_eq!(d, Diagnosis::RefLock);
        assert_eq!(d.message_key(), "ref.locked");
        // git's own "Another git process…" warning is why no delete-the-lock
        // button exists.
        assert_eq!(d.recovery(), Recovery::NoSafeAction);
    }

    #[test]
    fn unmerged_files() {
        // Three measured wordings for the same state.
        let merge = "error: Merging is not possible because you have unmerged files.\nhint: Fix them up in the work tree, and then use 'git add/rm <file>'\nhint: as appropriate to mark resolution and make a commit.\nfatal: Exiting because of an unresolved conflict.\n";
        let add = "error: Committing is not possible because you have unmerged files.\nhint: Fix them up in the work tree, and then use 'git add/rm <file>'\nhint: as appropriate to mark resolution and make a commit.\nfatal: Exiting because of an unresolved conflict.\n";
        let checkout = "error: you need to resolve your current index first\n";
        assert_eq!(classify(&failure(128, merge)), Diagnosis::UnmergedFiles);
        assert_eq!(classify(&failure(128, add)), Diagnosis::UnmergedFiles);
        assert_eq!(classify(&failure(1, checkout)), Diagnosis::UnmergedFiles);
        assert_eq!(
            classify(&failure(128, merge)).recovery(),
            Recovery::OpenConflictResolution
        );
    }

    #[test]
    fn merge_stopped_on_conflict_needs_the_stdout_report() {
        // `merge_conflict` (rc 1, stderr holds one newline) predates stdout
        // capture, and `rebase_clean_commit`/`perm_ro_index_commit` have the same
        // stderr shape for the opposite meaning. Without stdout the two are
        // genuinely indistinguishable, so the honest answer is Unknown.
        let d = classify(&failure(1, "\n"));
        assert!(
            matches!(d, Diagnosis::Unknown { exit_code: 1, .. }),
            "rc 1 + empty stderr + no stdout must not guess: {d:?}"
        );
        assert!(!d.is_recognized());

        // `s3_merge_conflict`: same rc and empty stderr, stdout proves the stop.
        let out = "Auto-merging a.txt\nCONFLICT (content): Merge conflict in a.txt\nAutomatic merge failed; fix conflicts and then commit the result.\n";
        let d = classify(&GitFailure::new(1, "\n".as_bytes()).with_stdout(out.as_bytes()));
        assert_eq!(d, Diagnosis::MergeStoppedOnConflict);
        assert_eq!(d.message_key(), "merge.stopped_on_conflict");
        assert_eq!(d.error_code(), "E_MERGE_CONFLICT");
        assert!(d.is_recognized());
    }

    #[test]
    fn nothing_to_commit_is_not_a_failure() {
        // `s3_nothing_to_commit` (clean tree) and `s4_commit_unstaged` (files
        // modified but unstaged) — two different stdout phrases, rc 1, empty
        // stderr. Both are the commit button doing nothing, which the UI hits far
        // more often than any real failure.
        let clean = "On branch pre\nnothing to commit, working tree clean\n";
        let unstaged = "On branch main\nChanges not staged for commit:\n  (use \"git add <file>...\" to update what will be committed)\n  (use \"git restore <file>...\" to discard changes in working directory)\n\tmodified:   a.txt\n\nno changes added to commit (use \"git add\" and/or \"git commit -a\")\n";
        for out in [clean, unstaged] {
            let d = classify(&GitFailure::new(1, "".as_bytes()).with_stdout(out.as_bytes()));
            assert_eq!(d, Diagnosis::NothingToCommit, "for stdout {out:?}");
        }
        let d = Diagnosis::NothingToCommit;
        assert_eq!(d.message_key(), "commit.nothing_to_commit");
        assert_eq!(d.error_code(), "E_NOTHING_TO_COMMIT");
        // Not an error, so the dialog must not offer a repair.
        assert_eq!(d.recovery(), Recovery::NoSafeAction);
        assert!(d.is_recognized());

        // Conflict phrases outrank the no-op phrases when both appear on stdout
        // (rc 1 with a stop is never "nothing happened").
        let both = "Auto-merging a.txt\nCONFLICT (content): Merge conflict in a.txt\nno changes added to commit\n";
        assert_eq!(
            classify(&GitFailure::new(1, "".as_bytes()).with_stdout(both.as_bytes())),
            Diagnosis::MergeStoppedOnConflict
        );

        // rc 1, empty stderr, stdout that proves neither → still Unknown.
        assert!(matches!(
            classify(&GitFailure::new(1, "".as_bytes()).with_stdout(b"On branch main\n")),
            Diagnosis::Unknown { exit_code: 1, .. }
        ));
    }

    #[test]
    fn detached_head_names_the_real_reason() {
        // `rebase_clean_pull` / `merge_prog_pull` / `s4_detach_pull`: identical
        // text. A normal state, not a fault — the answer is "pick a branch".
        let stderr = "You are not currently on a branch.\nPlease specify which branch you want to merge with.\nSee git-pull(1) for details.\n\n    git pull <remote> <branch>\n";
        let d = classify(&failure(1, stderr));
        assert_eq!(d, Diagnosis::DetachedHead);
        assert_eq!(d.message_key(), "head.detached");
        assert_eq!(d.error_code(), "E_DETACHED_HEAD");
        assert_eq!(d.recovery(), Recovery::NoSafeAction);
    }

    #[test]
    fn dirty_worktree_blocks_checkout_merge_and_rebase() {
        // `checkout_overwrite` / `s4_pull_local_blocked` (the "would be
        // overwritten by …" shape) and `s4_rebase_unstaged` /
        // `s4_rebase_index_dirty` / `merge_prog_rebase` (the "cannot rebase:"
        // shape). One diagnosis because one remedy, whatever the verb.
        let overwrite_checkout = "error: Your local changes to the following files would be overwritten by checkout:\n\ta.txt\nPlease commit your changes or stash them before you switch branches.\nAborting\n";
        let overwrite_merge = "error: Your local changes to the following files would be overwritten by merge:\n\ta.txt\nPlease commit your changes or stash them before you merge.\nAborting\n";
        let rebase_unstaged = "error: cannot rebase: You have unstaged changes.\nerror: Please commit or stash them.\n";
        let rebase_index = "error: cannot rebase: Your index contains uncommitted changes.\nerror: Please commit or stash them.\n";
        // `merge_prog_rebase` prints both tails in one block.
        let rebase_both = "error: cannot rebase: You have unstaged changes.\nerror: additionally, your index contains uncommitted changes.\nerror: Please commit or stash them.\n";
        for stderr in [
            overwrite_checkout,
            overwrite_merge,
            rebase_unstaged,
            rebase_index,
            rebase_both,
        ] {
            let d = classify(&failure(1, stderr));
            assert_eq!(d, Diagnosis::CheckoutBlocked, "for {stderr:?}");
            assert_eq!(d.recovery(), Recovery::StashThenRetry);
            assert!(!d.recovery().is_destructive());
        }
    }

    #[test]
    fn untracked_files_get_the_destructive_recovery() {
        // `s3_untracked_checkout` rc 1 and `s3_untracked_merge` rc **2**: same
        // meaning, different verbs and codes. Split from CheckoutBlocked because
        // the only honest button deletes a file with no other copy anywhere.
        let checkout = "error: The following untracked working tree files would be overwritten by checkout:\n\ts3-only.txt\nPlease move or remove them before you switch branches.\nAborting\n";
        let merge = "error: The following untracked working tree files would be overwritten by merge:\n\ts3-only.txt\nPlease move or remove them before you merge.\nAborting\nMerge with strategy ort failed.\n";
        assert_eq!(classify(&failure(1, checkout)), Diagnosis::UntrackedBlocked);
        assert_eq!(classify(&failure(2, merge)), Diagnosis::UntrackedBlocked);
        let d = Diagnosis::UntrackedBlocked;
        assert!(d.recovery().is_destructive());
        assert_eq!(
            d.recovery(),
            Recovery::DiscardUntrackedAndRetry,
            "the destructive arm must be the one the UI gates"
        );
    }

    #[test]
    fn ssh_host_key_beats_write_blocked() {
        // `ssh_changed_host_key`: the block also contains
        // `Could not read from remote repository`, and rule 3 must fire on
        // `Host key verification failed` — never the transport rule, whose
        // markers this text deliberately lacks.
        let stderr = "@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\n@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\nIT IS POSSIBLE THAT SOMEONE IS DOING SOMETHING NASTY!\nSomeone could be eavesdropping on you right now (man-in-the-middle attack)!\nIt is also possible that a host key has just been changed.\nThe fingerprint for the ED25519 key sent by the remote host is\nSHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU.\nPlease contact your system administrator.\nAdd correct host key in /d/item/ai-git/.tmp/errcap/probe/ssh_hostkey/kh_wrong3 to get rid of this message.\nOffending ED25519 key in /d/item/ai-git/.tmp/errcap/probe/ssh_hostkey/kh_wrong3:1\nHost key for github.com has changed and you have requested strict checking.\nHost key verification failed.\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.\n";
        let d = classify(&failure(128, stderr));
        assert_eq!(d, Diagnosis::HostKeyUnverified);
        assert_eq!(d.recovery(), Recovery::ReviewHostKey);
        assert_eq!(d.error_code(), "E_HOST_KEY_UNVERIFIED");
    }

    #[test]
    fn publickey_denial_beats_filesystem_permission() {
        // `ssh_accept_new_publickey_denied` closes with
        // `git@github.com: Permission denied (publickey).` — a wrong key, not a
        // read-only disk. Ordering is the whole test: run rule 13 first and this
        // user is told to fix their file permissions.
        let stderr = "Warning: Permanently added 'github.com' (ED25519) to the list of known hosts.\ngit@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.\n";
        let d = classify(&failure(128, stderr));
        assert_eq!(d, Diagnosis::SshKeyRejected);
        assert_eq!(d.error_code(), "E_SSH_KEY_REJECTED");
        assert_eq!(d.recovery(), Recovery::RetryWithAuthentication);
        assert_ne!(d, Diagnosis::WriteBlocked);
    }

    #[test]
    fn credential_helper_failures_are_their_own_arm_ahead_of_credential_rejected() {
        // Measured in `.tmp/helperprobe169` (git 2.56.0.windows.2, `LC_ALL=C`,
        // `GIT_TERMINAL_PROMPT=0`, `git credential fill` with a broken
        // `credential.helper`). Every block closes with the same
        // `fatal: could not read Username …: terminal prompts disabled` line that
        // rule 3c reads; the helper's own line above it is the difference.
        let close = "fatal: could not read Username for 'https://example.invalid': terminal prompts disabled\n";
        let shapes = [
            format!("git: 'credential-nonexistent-thing' is not a git command. See 'git --help'.\n{close}"),
            format!("f get: line 1: f: command not found\n{close}"),
            format!("C:/nonexistent/helper.exe get: line 1: C:/nonexistent/helper.exe: No such file or directory\n{close}"),
            format!("C:/Program Files/Git/nonexistent/helper.sh get: line 1: C:/Program: No such file or directory\n{close}"),
            format!("C:/x/adir get: line 1: C:/x/adir: Is a directory\n{close}"),
            format!("exit 1 get: line 1: exit: too many arguments\n{close}"),
            format!("warning: invalid credential line: hi get\n{close}"),
            // Low-integrity incident: the MSYS runtime died before the helper.
            format!("sh (47864) C:\\Program Files\\Git\\usr\\bin\\sh.exe: *** fatal error - NtCreateDirectoryObject(\\BaseNamedObjects\\msys-2.0S5-1888ae32e00d56aa): 0xC0000022\n{close}"),
        ];
        for stderr in &shapes {
            let d = classify(&failure(128, stderr));
            assert_eq!(d, Diagnosis::CredentialHelperFailed, "for {stderr:?}");
            assert_eq!(d.message_key(), "error.credential_helper_failed");
            assert_eq!(d.error_code(), "E_CREDENTIAL_HELPER_FAILED");
            assert_eq!(d.recovery(), Recovery::NoSafeAction);
            // Never the arm that opens the login dialog, and never a path problem
            // (the `No such file or directory` tail is rule 13's marker).
            assert_ne!(d, Diagnosis::CredentialRejected);
            assert_ne!(d, Diagnosis::WriteBlocked);
        }
        // Negative controls: the refused-credential shapes keep rule 3c, including
        // `s1_https401_notty`, whose `bash: line 1: /dev/tty` line must not be
        // caught by the ` get: line 1: ` needle.
        let notty = "Cloning into 's1_c3'...\nbash: line 1: /dev/tty: No such device or address\nerror: failed to execute prompt script (exit code 1)\nfatal: could not read Username for 'https://127.0.0.1:18443': No such file or directory\n";
        let authfail =
            "remote: nope\nfatal: Authentication failed for 'https://127.0.0.1:18443/x.git/'\n";
        let noprompt = "Cloning into 's1_c2'...\nfatal: could not read Username for 'https://127.0.0.1:18443': terminal prompts disabled\n";
        for stderr in [notty, authfail, noprompt] {
            let d = classify(&failure(128, stderr));
            assert_eq!(d, Diagnosis::CredentialRejected, "for {stderr:?}");
            assert_eq!(d.recovery(), Recovery::RetryWithAuthentication);
        }
        // A helper killed only by its exit status (`!false`, a script ending
        // `exit 3`) prints nothing but the closing fatal line and cannot be told
        // apart from a refused credential — it stays 3c rather than guessing.
        assert_eq!(
            classify(&failure(128, close)),
            Diagnosis::CredentialRejected
        );
        assert!(!credential_helper_failure(&notty.to_lowercase()));
        // The MSYS fatal line alone is not enough: at low integrity (this repo
        // directory once carried a Low label) sh.exe dies for any spawn,
        // including git's own receive-pack, whose block ends at `Could not read
        // from remote repository` with no credential step.
        let receive_pack = "      0 [main] sh (54340) C:\\Program Files\\Git\\usr\\bin\\sh.exe: *** fatal error - NtCreateDirectoryObject(\\BaseNamedObjects\\msys-2.0S5-1888ae32e00d56aa): 0xC0000022\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.\n";
        assert!(!credential_helper_failure(&receive_pack.to_lowercase()));
    }

    #[test]
    fn https_credential_refusals_are_one_arm() {
        // Five measured shapes (corpus5, all rc 128): the server answered 401
        // after a `remote:` line (three ids), prompts were disabled, and the
        // prompt helper itself died on a missing /dev/tty. One meaning — the
        // exchange stopped at the credential step — so one arm.
        let authfail_https = "Cloning into 's1_c4'...\nremote: nope\nfatal: Authentication failed for 'https://127.0.0.1:18443/x.git/'\n";
        let authfail_http = "Cloning into 's1_c6'...\nremote: nope\nfatal: Authentication failed for 'http://127.0.0.1:18445/x.git/'\n";
        let authfail_fetch =
            "remote: nope\nfatal: Authentication failed for 'https://127.0.0.1:18443/x.git/'\n";
        let noprompt = "Cloning into 's1_c2'...\nfatal: could not read Username for 'https://127.0.0.1:18443': terminal prompts disabled\n";
        // `s1_https401_notty` also carries the shell's own /dev/tty death lines.
        let notty = "Cloning into 's1_c3'...\nbash: line 1: /dev/tty: No such device or address\nerror: failed to execute prompt script (exit code 1)\nfatal: could not read Username for 'https://127.0.0.1:18443': No such file or directory\n";
        for stderr in [
            authfail_https,
            authfail_http,
            authfail_fetch,
            noprompt,
            notty,
        ] {
            let d = classify(&failure(128, stderr));
            assert_eq!(d, Diagnosis::CredentialRejected, "for {stderr:?}");
            assert_eq!(d.message_key(), "error.credential_rejected");
            assert_eq!(d.error_code(), "E_CREDENTIAL_REJECTED");
            assert_eq!(d.recovery(), Recovery::RetryWithAuthentication);
        }
        // Ordering is the whole point for `notty`: its tail contains rule 13's
        // `no such file or directory`, and a refused credential must never be
        // reported as a broken path.
        assert_ne!(classify(&failure(128, notty)), Diagnosis::WriteBlocked);
        // And a credential refusal is not the transport arm: the connection worked.
        assert_ne!(
            classify(&failure(128, authfail_https)),
            Diagnosis::TransportFailure
        );
    }

    #[test]
    fn https_403_stays_transport_and_never_claims_credentials() {
        // `s1_https403_authfail`: the ONLY fatal line is
        // `unable to access …: The requested URL returned error: 403` — git
        // prints no `Authentication failed` text for an HTTP-level refusal, so
        // rule 3c's markers are absent and the block stays TransportFailure.
        // Documented negative: an HTTP 403 must never mint the credential arm.
        let stderr = "Cloning into 's1_c5'...\nremote: nope\nfatal: unable to access 'https://127.0.0.1:18444/x.git/': The requested URL returned error: 403\n";
        let d = classify(&failure(128, stderr));
        assert_eq!(d, Diagnosis::TransportFailure);
        assert_ne!(d, Diagnosis::CredentialRejected);
        assert_eq!(d.recovery(), Recovery::NoSafeAction);
    }

    #[test]
    fn all_three_sequencer_verbs_refuse_a_switch() {
        // corpus5 `s2_cpick_switch_main` / `s2_revert_switch_side` (rc 128) —
        // cherry-pick and rebase completions of rule 16b's measured `while
        // rebasing` refusal, each with its own `Consider "git … --quit"` tail.
        let cpick = "fatal: cannot switch branch while cherry-picking\nConsider \"git cherry-pick --quit\" or \"git worktree add\".\n";
        let revert = "fatal: cannot switch branch while reverting\nConsider \"git revert --quit\" or \"git worktree add\".\n";
        for stderr in [cpick, revert] {
            let d = classify(&failure(128, stderr));
            assert_eq!(d, Diagnosis::OperationInProgress, "for {stderr:?}");
            assert_eq!(d.error_code(), "E_OPERATION_IN_PROGRESS");
            assert_eq!(d.recovery(), Recovery::OpenOperationStatus);
        }
    }

    #[test]
    fn conflicted_sequencer_refusals_stay_unmerged() {
        // Precedence test for rule 14 over 16b/16c-bis: with conflicts present,
        // cherry-pick and revert refuse with the *unmerged* wording (corpus5
        // `s2_cpick_pull`/`s2_revert_pull` close with `Exiting because of an
        // unresolved conflict.`; `s2_cpick_cpick_again`/`s2_revert_revert_again`
        // close with `fatal: cherry-pick failed`/`revert failed` instead). None
        // of these mentions the sequencer being in flight, and none may drift
        // out of UnmergedFiles even though every one is emitted mid-sequencer.
        let pull = "error: Pulling is not possible because you have unmerged files.\nhint: Fix them up in the work tree, and then use 'git add/rm <file>'\nhint: as appropriate to mark resolution and make a commit.\nfatal: Exiting because of an unresolved conflict.\n";
        let cpick_again = "error: Cherry-picking is not possible because you have unmerged files.\nhint: Fix them up in the work tree, and then use 'git add/rm <file>'\nhint: as appropriate to mark resolution and make a commit.\nfatal: cherry-pick failed\n";
        let revert_again = "error: Reverting is not possible because you have unmerged files.\nhint: Fix them up in the work tree, and then use 'git add/rm <file>'\nhint: as appropriate to mark resolution and make a commit.\nfatal: revert failed\n";
        for stderr in [pull, cpick_again, revert_again] {
            let d = classify(&failure(128, stderr));
            assert_eq!(d, Diagnosis::UnmergedFiles, "for {stderr:?}");
            assert_eq!(d.recovery(), Recovery::OpenConflictResolution);
        }
        // `s2_cpick_checkout_side`: rc 1, the short index-first wording.
        assert_eq!(
            classify(&failure(
                1,
                "error: you need to resolve your current index first\n"
            )),
            Diagnosis::UnmergedFiles
        );
    }

    #[test]
    fn revert_stop_is_its_own_arm_and_cpick_shares_the_rebase_opener() {
        // corpus5 `s2_revert_stop` vs `s2_cpick_stop` (both rc 1): revert has
        // its own git opener (`could not revert `), cherry-pick reuses the
        // rebase one (`could not apply `), so the corpus — not taste — decides
        // which verbs get their own arm.
        let revert = "error: could not revert 3a35e9a... c2\nhint: After resolving the conflicts, mark them with\nhint: \"git add/rm <pathspec>\", then run\nhint: \"git revert --continue\".\nhint: You can instead skip this commit with \"git revert --skip\".\nhint: To abort and get back to the state before \"git revert\",\nhint: run \"git revert --abort\".\nhint: Disable this message with \"git config set advice.mergeConflict false\"\n";
        let d = classify(&failure(1, revert));
        assert_eq!(d, Diagnosis::RevertStoppedOnConflict);
        assert_eq!(d.message_key(), "revert.stopped_on_conflict");
        assert_eq!(d.error_code(), "E_REVERT_CONFLICT");
        assert_eq!(d.recovery(), Recovery::OpenConflictResolution);
        assert_ne!(d, Diagnosis::RebaseStoppedOnConflict);

        let cpick = "error: could not apply 5f8bbf7... s2c\nhint: After resolving the conflicts, mark them with\nhint: \"git add/rm <pathspec>\", then run\nhint: \"git cherry-pick --continue\".\nhint: You can instead skip this commit with \"git cherry-pick --skip\".\nhint: To abort and get back to the state before \"git cherry-pick\",\nhint: run \"git cherry-pick --abort\".\nhint: Disable this message with \"git config set advice.mergeConflict false\"\n";
        let d = classify(&failure(1, cpick));
        assert_eq!(d, Diagnosis::RebaseStoppedOnConflict);
    }

    #[test]
    fn windows_file_busy_shapes_are_write_blocked() {
        // corpus5 `s4_busy_index_add`/`s4_busy_index_commit`/
        // `s4_busy_index_status` (rc 128): a foreign app holds `.git/index`
        // open and git's open is refused with EACCES — rule 13's
        // `permission denied` marker, no new marker needed. `s4_busy_file_
        // restore` (rc **255**): a held file blocks the unlink with
        // `Invalid argument`, which needs the `unable to unlink` marker.
        let held_index = "fatal: .git/index: index file open failed: Permission denied\n";
        let held_file = "error: unable to unlink old 'a.txt': Invalid argument\n";
        for (rc, stderr) in [(128, held_index), (255, held_file)] {
            let d = classify(&failure(rc, stderr));
            assert_eq!(d, Diagnosis::WriteBlocked, "rc {rc} for {stderr:?}");
            assert_eq!(d.error_code(), "E_WRITE_BLOCKED");
            assert_eq!(d.recovery(), Recovery::NoSafeAction);
        }
        // Documented negative: the Windows corpus never produced
        // `device or resource busy`/`Resource temporarily busy` for any of
        // these states — the two strings below are an unknown, not a
        // WriteBlocked, and must stay so until some platform actually prints
        // them (rule 13's comment and the UNMEASURED row record this).
        assert!(matches!(
            classify(&failure(1, "error: something: Resource temporarily busy\n")),
            Diagnosis::Unknown { .. }
        ));
        // The stale-lock sibling of the same family was already rule 5
        // (`s4_busy_lock_add`, rc 128): still IndexLock, not WriteBlocked.
        let lock = "fatal: Unable to create 'D:/item/ai-git/.tmp/errcap/probe/s5/s4_busy/.git/index.lock': File exists.\n\nAnother git process seems to be running in this repository, or the lock file may be stale\n";
        assert_eq!(classify(&failure(128, lock)), Diagnosis::IndexLock);
    }

    #[test]
    fn branch_checked_out_in_another_worktree() {
        // corpus5 `s5_worktree_checkout` / `s5_worktree_switch` (rc 128): one
        // line naming the branch and the owning worktree. Reuses the state key
        // and code the git2 lane already mints for "branch in use"; NOT the
        // worktree lane's key (that one classifies `git worktree …` output).
        let stderr = "fatal: 'wtbranch' is already used by worktree at 'D:/item/ai-git/.tmp/errcap/probe/s5/s5_wt2'\n";
        let d = classify(&failure(128, stderr));
        assert_eq!(d, Diagnosis::BranchCheckedOut);
        assert_eq!(d.message_key(), "branch.checked_out");
        assert_eq!(d.error_code(), "E_BRANCH_CHECKED_OUT");
        // Nothing to stash, nothing to retry, no safe button from this dialog.
        assert_eq!(d.recovery(), Recovery::NoSafeAction);
        assert_ne!(d, Diagnosis::CheckoutBlocked);
    }

    #[test]
    fn nothing_to_amend_is_not_nothing_to_commit() {
        // corpus5 `s5_amend_unborn` (rc 128): amend with no HEAD. Reuses the
        // git2 lane's meaning (`commit.amend_no_head`/`E_AMEND_NO_HEAD`);
        // `s5_amend_nothing_staged`/`s5_amend_clean` exit 0, so rc 1 keeps this
        // wording exclusive — but the arm is text-driven anyway.
        let stderr = "fatal: You have nothing to amend.\n";
        let d = classify(&failure(128, stderr));
        assert_eq!(d, Diagnosis::NothingToAmend);
        assert_eq!(d.message_key(), "commit.amend_no_head");
        assert_eq!(d.error_code(), "E_AMEND_NO_HEAD");
        assert_eq!(d.recovery(), Recovery::NoSafeAction);
        // The rc-1 stdout arm (rule 28) is a different meaning on a different
        // stream; the two must never collapse.
        assert_ne!(d, Diagnosis::NothingToCommit);
    }

    #[test]
    fn lfs_beats_transport_and_crash_stays_separate() {
        // `lfs_pull_fail` rc **2** — the whole stderr is fetch-flavoured, yet the
        // actionable diagnosis is "install git-lfs".
        let pull = "batch request: missing protocol: \"\"\nFailed to fetch some objects from ''\n";
        let d = classify(&failure(2, pull));
        assert_eq!(d, Diagnosis::LfsUnavailable);
        assert_eq!(d.recovery(), Recovery::InstallLfs);
        assert_eq!(d.error_code(), "E_LFS_UNAVAILABLE");

        // `lfs_missing_binary_add2` rc 128 shares the marker.
        let add = "git-lfs filter-process: line 1: git-lfs: command not found\nerror: could not read greeting from subprocess 'git-lfs filter-process'\nerror: initialization for subprocess 'git-lfs filter-process' failed\nfatal: big.bin: clean filter 'lfs' failed\n";
        assert_eq!(classify(&failure(128, add)), Diagnosis::LfsUnavailable);

        // `lfs_missing`: rc 139, empty stderr — a process that died without
        // words, which is *not* the arm with the documented fix.
        let crashed = classify(&failure(139, ""));
        assert_eq!(crashed, Diagnosis::Crashed);
        assert_ne!(crashed, Diagnosis::LfsUnavailable);
    }

    #[test]
    fn corruption_beats_invalid_object_name() {
        // `corrupt_loose_catfile2` is the only measured block carrying two
        // causes: the unreadable object *produced* the name-resolution failure.
        let stderr = "error: header for 219e5bff7f0f0f6d04af27fc7d3f254d7ad0baad too long, exceeds 32 bytes\nfatal: Not a valid object name 219e5bff7f0f0f6d04af27fc7d3f254d7ad0baad\n";
        let d = classify(&failure(128, stderr));
        assert_eq!(d, Diagnosis::ObjectCorrupt);
        assert_eq!(d.recovery(), Recovery::RunFsck);
        assert_eq!(d.error_code(), "E_OBJECT_CORRUPT");
        assert_ne!(d, Diagnosis::InvalidObject);

        // `corrupt_pack_fsck` rc **19**: checksum/CRC/unpack wording, no code
        // check possible across this family.
        let pack = "error: .git/objects/pack/pack-93b1f227ca47e22a8730247ec0d181318341c582.pack pack checksum mismatch\nerror: index CRC mismatch for object 3b48bc1ccadadd4e6e732ca82ee5944b0b206e4f from .git/objects/pack/pack-93b1f227ca47e22a8730247ec0d181318341c582.pack at offset 979\nerror: cannot unpack 3b48bc1ccadadd4e6e732ca82ee5944b0b206e4f from .git/objects/pack/pack-93b1f227ca47e22a8730247ec0d181318341c582.pack at offset 979\nerror: HEAD: invalid reflog entry 3b48bc1ccadadd4e6e732ca82ee5944b0b206e4f\nfatal: packed object 3b48bc1ccadadd4e6e732ca82ee5944b0b206e4f (stored in .git/objects/pack/pack-93b1f227ca47e22a8730247ec0d181318341c582.pack) is corrupt\n";
        assert_eq!(classify(&failure(19, pack)), Diagnosis::ObjectCorrupt);
    }

    #[test]
    fn ownership_and_write_block_are_separate_asks() {
        // `dubious_ownership` rc 128 — the fix is one config line and the UI owns
        // the button (DESIGN 2.10.4 「仓库属主不安全 → 信任此仓库」), so it must not
        // be folded into the generic permission arm.
        let stderr = "fatal: detected dubious ownership in repository at 'D:/item/ai-git/.tmp/errcap/probe/ownership/repo'\n'D:/item/ai-git/.tmp/errcap/probe/ownership/repo' is owned by:\n\tBUILTIN/Guests (S-1-5-32-546)\nbut the current user is:\n\tCJMD/Administrator (S-1-5-21-4112483716-991925088-112536917-500)\nTo add an exception for this directory, call:\n\n\tgit config --global --add safe.directory D:/item/ai-git/.tmp/errcap/probe/ownership/repo\n";
        let d = classify(&failure(128, stderr));
        assert_eq!(d, Diagnosis::UnsafeOwnership);
        assert_eq!(d.recovery(), Recovery::TrustRepository);
        assert_eq!(d.error_code(), "E_UNSAFE_OWNERSHIP");

        // `writefail_enoent_drive` rc 128 and `perm_ro_dir_create_denied` rc
        // **255** — one arm, two unrelated exit codes, decided by text.
        assert_eq!(
            classify(&failure(
                128,
                "fatal: Invalid path 'Z:/nope': No such file or directory\n"
            )),
            Diagnosis::WriteBlocked
        );
        assert_eq!(
            classify(&failure(
                255,
                "error: unable to create file rodir/inside.txt: Permission denied\n"
            )),
            Diagnosis::WriteBlocked
        );
    }

    #[test]
    fn rebase_stop_and_in_progress_are_not_the_same() {
        // `rebase_start_conflict` (a stopped rebase to finish) versus
        // `rebase_prog_rebase_again`/`rebase_clean_rebase_again` and
        // `rebase_prog_switch` (a sequencer that refuses a new command).
        let stop = "Rebasing (1/2)error: could not apply c400d72... topic1\nhint: Resolve all conflicts manually, mark them as resolved with\nhint: \"git add/rm <conflicted_files>\", then run \"git rebase --continue\".\nhint: You can instead skip this commit: run \"git rebase --skip\".\nhint: To abort and get back to the state before \"git rebase\", run \"git rebase --abort\".\nCould not apply c400d72... # topic1\n";
        let d = classify(&failure(1, stop));
        assert_eq!(d, Diagnosis::RebaseStoppedOnConflict);
        assert_eq!(d.recovery(), Recovery::OpenConflictResolution);

        let again = "fatal: It seems that there is already a rebase-merge directory, and\nI wonder if you are in the middle of another rebase.  If that is the\ncase, please try\n\tgit rebase (--continue | --skip | --abort)\n";
        let d = classify(&failure(128, again));
        assert_eq!(d, Diagnosis::OperationInProgress);
        assert_eq!(d.recovery(), Recovery::OpenOperationStatus);

        let switch = "fatal: cannot switch branch while rebasing\nConsider \"git rebase --quit\" or \"git worktree add\".\n";
        assert_eq!(
            classify(&failure(128, switch)),
            Diagnosis::OperationInProgress
        );
    }

    #[test]
    fn unmerged_index_beats_in_progress() {
        // `s3_merge_again` is a merge refused *because of* conflicts. The
        // conflict is the fact the user must clear, so rule 14 outranks 16b even
        // though both are "you cannot do that yet".
        let stderr = "error: Merging is not possible because you have unmerged files.\nhint: Fix them up in the work tree, and then use 'git add/rm <file>'\nhint: as appropriate to mark resolution and make a commit.\nfatal: Exiting because of an unresolved conflict.\n";
        assert_eq!(classify(&failure(128, stderr)), Diagnosis::UnmergedFiles);
        // `rebase_prog_checkout_file`: the per-path wording, no `unmerged files`
        // plural at all.
        assert_eq!(
            classify(&failure(1, "error: path 'a.txt' is unmerged\n")),
            Diagnosis::UnmergedFiles
        );
    }

    #[test]
    fn push_shallow_rejection_beats_hook_decline_and_pull() {
        // Verbatim from `.tmp/shallowprobe3.sh`: a `--depth 1` clone pushing to
        // a remote that has never seen its base commit.
        //
        // This is the regression this test exists to prevent. Before rule 17a
        // the text fell into the `[remote rejected]` catch-all, so the user was
        // told a server hook declined their push (no hook ran) and offered
        // Pull & Retry — advice that cannot possibly work, because the history
        // the push needs is not on the remote to be pulled.
        let stderr = "To file:///d/item/ai-git/.tmp/shallow-probe3/emptyremote\n ! [remote rejected] HEAD -> main (shallow update not allowed)\nerror: failed to push some refs to 'file:///d/item/ai-git/.tmp/shallow-probe3/emptyremote'\n";
        let d = classify(&failure(1, stderr));
        assert_eq!(d, Diagnosis::PushShallowRejected);
        assert_eq!(d.error_code(), "E_PUSH_SHALLOW_REJECTED");
        assert_eq!(d.message_key(), "push.shallow_rejected");
        assert_eq!(d.recovery(), Recovery::FetchUnshallow);
        assert_ne!(d.recovery(), Recovery::PullThenRetry);
    }

    #[test]
    fn push_to_checked_out_remote_beats_hook_decline() {
        // Verbatim from `.tmp/shallowprobe4.sh`'s fixture setup: "origin" is a
        // plain `git init` folder sitting on the branch being pushed. Only the
        // tail is asserted-worthy — the `remote:` block is that repository's
        // own configurable advice text, while the status reason is protocol
        // output — but the head stays in the fixture so the test proves the
        // marker does not need the block.
        let stderr = "remote: error: refusing to update checked out branch: refs/heads/main        \nremote: error: By default, updating the current branch in a non-bare repository        \nTo file:///d/item/ai-git/.tmp/shallow-probe4/origin.git\n ! [remote rejected] main -> main (branch is currently checked out)\nerror: failed to push some refs to 'file:///d/item/ai-git/.tmp/shallow-probe4/origin.git'\n";
        let d = classify(&failure(1, stderr));
        assert_eq!(d, Diagnosis::PushRemoteCheckedOut);
        assert_eq!(d.error_code(), "E_PUSH_REMOTE_CHECKED_OUT");
        // No button: the two real fixes (push another branch, use a bare
        // remote) are both decisions, not commands this dialog may run.
        assert_eq!(d.recovery(), Recovery::NoSafeAction);
    }

    #[test]
    fn push_refusal_answers_only_for_the_advice_changing_refusals() {
        // `push_refusal` is the sync lane's window into this ladder, so its
        // contract — not the ladder's — is what this test pins: two refusals get
        // an answer, everything else is left to the caller.
        //
        // The non-fast-forward case is the important half. It is a recognised push
        // refusal, and the ladder names it, so a future "just return whatever the
        // ladder says" simplification would pass this test's first two arms and
        // still break the app: `PushDialog` owns that rejection with its
        // rebase/merge/force-with-lease panel, and a dialog with one button would
        // replace a panel with three. `stale info` is the second half of the same
        // argument — a rejection the *adapter's* needle list knows and this ladder
        // does not, so it must fall through rather than degrade to a generic
        // "push failed".
        let shallow = "To file:///d/item/ai-git/.tmp/shallow-probe3/emptyremote\n ! [remote rejected] HEAD -> main (shallow update not allowed)\nerror: failed to push some refs to 'file:///d/item/ai-git/.tmp/shallow-probe3/emptyremote'\n";
        assert_eq!(push_refusal(shallow), Some(Diagnosis::PushShallowRejected));

        let checked_out = "To file:///d/item/ai-git/.tmp/shallow-probe4/origin.git\n ! [remote rejected] main -> main (branch is currently checked out)\nerror: failed to push some refs to 'file:///d/item/ai-git/.tmp/shallow-probe4/origin.git'\n";
        assert_eq!(
            push_refusal(checked_out),
            Some(Diagnosis::PushRemoteCheckedOut)
        );

        let nff = "To https://example.invalid/repo.git\n ! [rejected]        main -> main (non-fast-forward)\nerror: failed to push some refs to 'https://example.invalid/repo.git'\nhint: Updates were rejected because the tip of your current branch is behind\n";
        assert_eq!(push_refusal(nff), None);

        assert_eq!(
            push_refusal("To https://example.invalid/repo.git\n ! [rejected]        main -> main (stale info)\nerror: failed to push some refs to 'https://example.invalid/repo.git'\n"),
            None
        );
        // A credential refusal is the sync lane's own verdict: the login dialog is
        // chosen from `AUTH_MARKERS`, and an answer here would put a recovery button
        // in front of a form.
        assert_eq!(
            push_refusal("git@example.invalid: Permission denied (publickey).\nfatal: Could not read from remote repository.\n"),
            None
        );
        // Empty and unrelated text must not be read as a refusal either — `None`
        // here means "keep your answer", never "nothing was recognised".
        assert_eq!(push_refusal(""), None);
    }

    #[test]
    fn pull_refusal_answers_for_the_three_integrate_states_at_their_measured_codes() {
        // The contract this entry owes the sync lane, pinned with corpus bytes and
        // corpus exit codes — both halves matter, because the reason the entry takes
        // a code instead of pinning one is that this family reaches rule 16 at two
        // different numbers.
        //
        // `s4_pull_local_blocked` (rc 1) and `s3_untracked_merge` (rc 2), captured
        // through `git pull` / `git merge` in `.tmp/errcap/corpus.txt`.
        let local = "error: Your local changes to the following files would be overwritten by merge:\n\ta.txt\nPlease commit your changes or stash them before you merge.\nAborting\n";
        let untracked = "error: The following untracked working tree files would be overwritten by merge:\n\ts3-only.txt\nPlease move or remove them before you merge.\nAborting\nMerge with strategy ort failed.\n";
        let detached = "You are not currently on a branch.\nPlease specify which branch you want to merge with.\nSee git-pull(1) for details.\n\n    git pull <remote> <branch>\n";
        assert_eq!(
            pull_refusal(local, Some(1)),
            Some(Diagnosis::CheckoutBlocked)
        );
        assert_eq!(
            pull_refusal(untracked, Some(2)),
            Some(Diagnosis::UntrackedBlocked)
        );
        // Rule 15 also answers the untracked refusal (it shares 「would be
        // overwritten by merge」 and is told apart by the longer phrase), and a plain
        // `git pull` prints that refusal at rc 1 — the standalone merge engine's rc 2
        // above is the other shape, not the only one.
        assert_eq!(
            pull_refusal(untracked, Some(1)),
            Some(Diagnosis::UntrackedBlocked)
        );
        assert_eq!(
            pull_refusal(detached, Some(1)),
            Some(Diagnosis::DetachedHead)
        );

        // A conflict stays the caller's verdict even though the ladder recognises it:
        // 2.10.5's banner and editor already own the state, and a modal would compete
        // with them (`merge_prog_pull`, measured rc 128).
        assert_eq!(
            pull_refusal("error: Pulling is not possible because you have unmerged files.\nhint: Fix them up in the work tree, and then use 'git add/rm <file>'\nhint: as appropriate to mark resolution and make a commit.\nfatal: Exiting because of an unresolved conflict.\n", Some(128)),
            None
        );
        // An unrelated failure keeps the adapter's catch-all.
        assert_eq!(
            pull_refusal("fatal: Not possible to fast-forward, aborting.\n", Some(1)),
            None
        );
        assert_eq!(pull_refusal("", Some(1)), None);
        // No code means the code-driven half of the ladder cannot be evaluated, so
        // the answer is the adapter's text-only verdict rather than a guess.
        assert_eq!(pull_refusal(local, None), None);
    }

    #[test]
    fn fetch_refusal_answers_only_for_the_redundant_unshallow() {
        // The contract this entry owes the fetch lane: one state gets an answer and
        // everything else keeps the lane's verdict — the same discipline
        // `push_refusal` and `pull_refusal` pin for their lanes.
        //
        // The unshallow bytes are `shallow_fetch_deepen` from
        // `.tmp/errcap/corpus.txt` (rc 128, `git fetch --unshallow` against a
        // complete repository), i.e. the exact text the 「拉全历史」 button's spawn
        // prints in that case.
        let redundant = "fatal: --unshallow on a complete repository does not make sense\n";
        assert_eq!(
            fetch_refusal(redundant, Some(128)),
            Some(Diagnosis::UnshallowRedundant)
        );
        // The recovery is part of the fix, not a footnote: the honest answer is
        // "recognised, no button". Re-running the same fetch would lie about what
        // it changes, so `NoSafeAction` is the shipped behaviour this entry must
        // carry to the dialog.
        assert_eq!(
            fetch_refusal(redundant, Some(128)).unwrap().recovery(),
            Recovery::NoSafeAction
        );

        // An auth refusal stays the sync lane's verdict: the login dialog is chosen
        // from `AUTH_MARKERS`, and an answer here would put a dialog in front of a
        // form (the same division `push_refusal` documents). Measured publickey
        // bytes, same shape as that test's arm.
        assert_eq!(
            fetch_refusal("git@example.invalid: Permission denied (publickey).\nfatal: Could not read from remote repository.\n", Some(128)),
            None
        );
        // Transport text keeps `fetch.failed` plus the adapter's network recovery —
        // the family `transport_tls_and_ssh_timeouts` classifies as
        // `TransportFailure` (measured bytes from the same test).
        assert_eq!(
            fetch_refusal("fatal: unable to access 'https://example.invalid/x.git/': TLS connect error: error:0A000126:SSL routines::unexpected eof while reading\n", Some(128)),
            None
        );
        assert_eq!(
            fetch_refusal("ssh: connect to host 127.0.0.1 port 1: Connection timed out\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.\n", Some(128)),
            None
        );
        // Empty and unrelated text must not be read as a refusal either — `None`
        // here means "keep your answer", never "nothing was recognised".
        assert_eq!(fetch_refusal("", Some(128)), None);
        // No code means the code-driven half of the ladder cannot be evaluated, so
        // the answer is the adapter's text-only verdict rather than a guess
        // (`pull_refusal`'s reason, shared).
        assert_eq!(fetch_refusal(redundant, None), None);
    }

    #[test]
    fn remote_not_a_repository_covers_all_measured_wordings() {
        // Rule 3d's positive side, one assertion per measured wording (all rc 128,
        // `.tmp/r97-cloneprobe/work` and `.tmp/r97-http404`). The point of enumerating
        // all four is that they reach the arm through three *different* needles, so a
        // regression that drops one needle fails exactly the shapes it feeds and the
        // test names which — not a single opaque "clone broke" red.
        let abs_missing = "fatal: '/nonexistent/deep/path.git' does not appear to be a git repository\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.\n";
        let not_a_repo_word = "fatal: '/d/item/ai-git/.tmp/r97-cloneprobe/work/plain' does not appear to be a git repository\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.\n";
        let rel_missing = "fatal: repository './plain' does not exist\n";
        let http_404 =
            "remote: nope\nfatal: repository 'http://127.0.0.1:8901/missing.git/' not found\n";
        for stderr in [abs_missing, not_a_repo_word, rel_missing, http_404] {
            let d = classify(&failure(128, stderr));
            assert_eq!(d, Diagnosis::SourceNotARepository, "for {stderr:?}");
            assert_eq!(d.message_key(), "error.source_not_a_repository");
            assert_eq!(d.error_code(), "E_SOURCE_NOT_A_REPOSITORY");
            assert_eq!(d.recovery(), Recovery::NoSafeAction);
        }
        // The two abs/not-a-repo shapes are byte-identical apart from the quoted
        // path, which is the measurement that forbids splitting "path missing" from
        // "directory is not a repo": the ladder cannot tell them and must not guess.
        assert_eq!(
            classify(&failure(128, abs_missing)),
            classify(&failure(128, not_a_repo_word))
        );
    }

    #[test]
    fn not_found_and_not_exist_needles_are_anchored_to_git_quotes() {
        // Non-vacuity + collision guard for the two anchored needles. Rule 3d sits
        // *above* rule 21 (git-lfs) and rule 4 (this-folder-not-a-repo), so a needle
        // that matched too widely would hijack both — the most damaging being
        // `git-lfs: command not found` losing its 「install git-lfs」 fix. The anchor
        // (a leading ASCII apostrophe, the quote git wraps the offending name in) is
        // what keeps those blocks out.
        //
        // The LFS block is the real `lfs_missing_binary_add2` bytes: `command not
        // found` ends in `not found` but has no `' not found`, so 3d must let it fall
        // through to rule 21.
        let lfs = "git-lfs filter-process: line 1: git-lfs: command not found\nerror: could not read greeting from subprocess 'git-lfs filter-process'\nerror: initialization for subprocess 'git-lfs filter-process' failed\nfatal: big.bin: clean filter 'lfs' failed\n";
        assert_eq!(classify(&failure(128, lfs)), Diagnosis::LfsUnavailable);
        assert_ne!(
            classify(&failure(128, lfs)),
            Diagnosis::SourceNotARepository
        );

        // A filesystem sentence that merely *says* "does not exist" without git's
        // quoted-name form must NOT be read as the repository verdict — this is the
        // false positive the bare needle would have produced. No rule matches it, so
        // the honest answer is Unknown.
        let fs_loose =
            "error: could not open directory 'foo': the path does not exist on this device\n";
        assert!(!matches!(
            classify(&failure(128, fs_loose)),
            Diagnosis::SourceNotARepository
        ));

        // And the anchored forms DO match, proving the anchor is present, not merely
        // harmless — a needle edited down to the wrong string passes the negative
        // arms above by accident.
        assert_eq!(
            classify(&failure(128, "fatal: repository './a' does not exist\n")),
            Diagnosis::SourceNotARepository
        );
        assert_eq!(
            classify(&failure(
                128,
                "fatal: repository 'https://x.invalid/a.git/' not found\n"
            )),
            Diagnosis::SourceNotARepository
        );
    }

    #[test]
    fn occupied_destination_is_its_own_arm_for_every_measured_content() {
        // Rule 3d's destination branch. Four contents, one sentence (measured): a
        // directory with a file, one holding only an empty subdir, a plain file, and a
        // complete earlier clone. The shared sentence is the whole design claim, so
        // the test asserts all four land on the same arm rather than trusting that the
        // copy "sounds generic enough".
        let sentence =
            "fatal: destination path 'dst' already exists and is not an empty directory.\n";
        let d = classify(&failure(128, sentence));
        assert_eq!(d, Diagnosis::DestinationOccupied);
        assert_eq!(d.message_key(), "error.destination_occupied");
        assert_eq!(d.error_code(), "E_DESTINATION_OCCUPIED");
        assert_eq!(
            d.recovery(),
            Recovery::NoSafeAction,
            "a retry button onto the same occupied path is forbidden by 2.10.4's no-auto-retry rule"
        );
        // Distinct from the remote arm despite sharing rule 3d: opposite advice.
        assert_ne!(d, Diagnosis::SourceNotARepository);
    }

    #[test]
    fn http_401_stays_an_auth_refusal_and_never_the_remote_arm() {
        // The 401 measured against the same local server as the 404: it must reach
        // the auth lane (rule 3c), not rule 3d, because the fix is a credential, not
        // a path. This is the overlap the two arms could plausibly share (both quote a
        // URL) and it is checked rather than asserted in a comment.
        let stderr = "Cloning into 'out401'...\nfatal: Authentication failed for 'http://127.0.0.1:8902/x.git/'\n";
        let d = classify(&failure(128, stderr));
        assert_eq!(d, Diagnosis::CredentialRejected);
        assert_ne!(d, Diagnosis::SourceNotARepository);
    }

    #[test]
    fn clone_refusal_answers_only_for_the_two_state_refusals() {
        // The contract `clone_refusal` owes the clone lane, mirroring
        // `fetch_refusal`/`pull_refusal`: the two path-shaped states get an answer and
        // everything else keeps the lane's verdict.
        assert_eq!(
            clone_refusal("fatal: repository './plain' does not exist\n", Some(128)),
            Some(Diagnosis::SourceNotARepository)
        );
        assert_eq!(
            clone_refusal(
                "remote: nope\nfatal: repository 'http://127.0.0.1:8901/missing.git/' not found\n",
                Some(128)
            ),
            Some(Diagnosis::SourceNotARepository)
        );
        assert_eq!(
            clone_refusal(
                "fatal: destination path 'dst' already exists and is not an empty directory.\n",
                Some(128)
            ),
            Some(Diagnosis::DestinationOccupied)
        );
        // Auth keeps the adapter's `clone.auth_failed` path — the Clone dialog expands
        // its credential form on that key, and an answer here would put a dialog in
        // front of the form (the division `fetch_refusal` documents).
        assert_eq!(
            clone_refusal(
                "fatal: Authentication failed for 'http://127.0.0.1:8902/x.git/'\n",
                Some(128)
            ),
            None
        );
        // Transport keeps `clone.network_failed` + RetrySameCommand.
        assert_eq!(
            clone_refusal("fatal: unable to access 'https://x.invalid/r.git/': Could not resolve host: x.invalid\n", Some(128)),
            None
        );
        // Host-key keeps the adapter's ReviewHostKey recovery, not a modal.
        assert_eq!(
            clone_refusal(
                "Host key verification failed.\nfatal: Could not read from remote repository.\n",
                Some(128)
            ),
            None
        );
        // Empty and unrelated text answer `None` — "keep your verdict", never
        // "nothing was recognised".
        assert_eq!(clone_refusal("", Some(128)), None);
        // No code means the code-driven half of the ladder cannot be evaluated.
        assert_eq!(
            clone_refusal("fatal: repository './plain' does not exist\n", None),
            None
        );
    }

    #[test]
    fn hook_decline_still_wins_when_neither_shallow_reason_is_present() {
        // Guards the ordering the two rules above introduce: `[remote
        // rejected]` alone must remain the hook-decline answer, otherwise
        // fixing one row would silently rewrite the measured corpus scenario
        // `remote_hook_declined`.
        let stderr = "remote: remote: protected branch rule: main is read-only        \nTo D:/item/ai-git/.tmp/errcap/hooked.git\n ! [remote rejected] HEAD -> master (pre-receive hook declined)\nerror: failed to push some refs to 'D:/item/ai-git/.tmp/errcap/hooked.git'\n";
        assert_eq!(classify(&failure(1, stderr)), Diagnosis::PushHookDeclined);
    }

    #[test]
    fn committer_identity_variant_has_no_author_text() {
        // `identity_committer_unknown`: a rule keyed only on the "author" header
        // or on `empty ident name` misses this block entirely.
        let stderr = "Committer identity unknown\n\n*** Please tell me who you are.\n\nRun\n\n  git config --global user.email \"you@example.com\"\n  git config --global user.name \"Your Name\"\n\nto set your account's default identity.\nOmit --global to set the identity only in this repository.\n\nfatal: unable to auto-detect email address (got 'Administrator@CJMD.(none)')\n";
        assert_eq!(classify(&failure(128, stderr)), Diagnosis::IdentityMissing);
    }

    #[test]
    fn checkout_overwrite() {
        let stderr = "error: Your local changes to the following files would be overwritten by checkout:\n\ta.txt\nPlease commit your changes or stash them before you switch branches.\nAborting\n";
        let d = classify(&failure(1, stderr));
        assert_eq!(d, Diagnosis::CheckoutBlocked);
        assert_eq!(d.recovery(), Recovery::StashThenRetry);
    }

    #[test]
    fn longpaths_warning_on_zero_exit() {
        // longpaths_status: rc 0 + the warning — a partial answer, not Success.
        let d = classify(&failure(0, &format!("{}\n", long_warning())));
        assert_eq!(d, Diagnosis::LongPathsWarning);
        assert_eq!(
            d.recovery(),
            Recovery::SetConfigAndRetry {
                setting: "core.longpaths",
                value: "true"
            }
        );
    }

    #[test]
    fn longpaths_add_beats_pathspec() {
        let pathspec = format!(
            "fatal: pathspec 'D:/item/ai-git/.tmp/errcap/r/{}{}.txt' did not match any files\n",
            (long_dir() + "/").repeat(10),
            "b".repeat(200)
        );
        let stderr = format!("{}\n{}\n", long_warning(), pathspec);
        let d = classify(&failure(128, &stderr));
        // The same stderr contains "did not match any files"; the long-path
        // cause must win (rule 2 before rule 23).
        assert_eq!(d, Diagnosis::LongPathsBlocked);
        assert_eq!(d.error_code(), "E_LONG_PATHS");
    }

    #[test]
    fn permission_denied_scenario_actually_shows_pathspec_miss() {
        // Measured mismatch: the id promises a permission error; the corpus
        // text is a pathspec miss and is classified as such.
        let d = classify(&failure(
            128,
            "fatal: pathspec 'ro/denied.txt' did not match any files\n",
        ));
        assert_eq!(d, Diagnosis::PathspecNoMatch);
        assert_eq!(d.message_key(), "pathspec.no_match");
    }

    #[test]
    fn unknown_revision() {
        // unknown_revision and bad_revision_log captured identical text.
        let stderr = "fatal: ambiguous argument 'nope-rev': unknown revision or path not in the working tree.\nUse '--' to separate paths from revisions, like this:\n'git <command> [<revision>...] -- [<file>...]'\n";
        assert_eq!(classify(&failure(128, stderr)), Diagnosis::UnknownRevision);
    }

    #[test]
    fn rebase_in_progress_scenario_actually_shows_invalid_upstream() {
        let d = classify(&failure(
            128,
            "fatal: invalid upstream 'nonexistent-branch'\n",
        ));
        assert_eq!(d, Diagnosis::UpstreamInvalid);
        assert_eq!(d.error_code(), "E_INVALID_UPSTREAM");
    }

    #[test]
    fn corrupt_object_scenario_actually_shows_invalid_name() {
        // Note git's trailing space after the empty object name (measured).
        let d = classify(&failure(128, "fatal: Not a valid object name \n"));
        assert_eq!(d, Diagnosis::InvalidObject);
        // Corruption was never measured, so no fsck recovery is offered.
        assert_eq!(d.recovery(), Recovery::NoSafeAction);
    }

    #[test]
    fn unshallow_on_complete_repo() {
        let d = classify(&failure(
            128,
            "fatal: --unshallow on a complete repository does not make sense\n",
        ));
        assert_eq!(d, Diagnosis::UnshallowRedundant);
    }

    #[test]
    fn gpg_missing() {
        let stderr = "error: cannot spawn definitely-not-gpg: No such file or directory\nerror: gpg failed to sign the data:\n(no gpg output)\nfatal: failed to write commit object\n";
        let d = classify(&failure(128, stderr));
        assert_eq!(d, Diagnosis::GpgSignFailed);
        assert_eq!(d.error_code(), "E_GPG_FAILED");
    }

    #[test]
    fn porcelain_unsupported() {
        let d = classify(&failure(128, "fatal: unsupported porcelain version '3'\n"));
        assert_eq!(d, Diagnosis::PorcelainUnsupported);
    }

    #[test]
    fn non_fast_forward() {
        // non_fast_forward and push_rejected_fetch_first differ only in the
        // ref names on the rejected line; both classify the same.
        let stderr = "To D:/item/ai-git/.tmp/errcap/origin\n ! [rejected]        HEAD -> master (non-fast-forward)\nerror: failed to push some refs to 'D:/item/ai-git/.tmp/errcap/origin'\nhint: Updates were rejected because the tip of your current branch is behind\nhint: its remote counterpart. If you want to integrate the remote changes,\nhint: use 'git pull' before pushing again.\nhint: See the 'Note about fast-forwards' in 'git push --help' for details.\n";
        let d = classify(&failure(1, stderr));
        assert_eq!(d, Diagnosis::PushNonFastForward);
        assert_eq!(d.recovery(), Recovery::PullThenRetry);
    }

    #[test]
    fn remote_hook_declined() {
        let stderr = "remote: remote: protected branch rule: main is read-only        \nTo D:/item/ai-git/.tmp/errcap/hooked.git\n ! [remote rejected] HEAD -> master (pre-receive hook declined)\nerror: failed to push some refs to 'D:/item/ai-git/.tmp/errcap/hooked.git'\n";
        let d = classify(&failure(1, stderr));
        assert_eq!(d, Diagnosis::PushHookDeclined);
        assert_eq!(d.message_key(), "push.hook_declined");
    }

    #[test]
    fn no_push_destination() {
        let stderr = "fatal: No configured push destination.\nEither specify the URL from the command-line or configure a remote repository using\n\n    git remote add <name> <url>\n\nand then push using the remote name\n\n    git push <name>\n\nTo push to multiple remotes at once, configure a remote group using\n\n    git config remotes.<groupname> \"<remote1> <remote2>\"\n\nand then push using the group name\n\n    git push <groupname>\n\n";
        let d = classify(&failure(128, stderr));
        assert_eq!(d, Diagnosis::NoPushDestination);
        assert_eq!(d.recovery(), Recovery::OpenRemoteSetup);
    }

    #[test]
    fn transport_tls_and_ssh_timeouts() {
        let tls = "fatal: unable to access 'https://example.invalid/x.git/': TLS connect error: error:0A000126:SSL routines::unexpected eof while reading\n";
        let ssh = "ssh: connect to host 127.0.0.1 port 1: Connection timed out\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.\n";
        assert_eq!(classify(&failure(128, tls)), Diagnosis::TransportFailure);
        assert_eq!(classify(&failure(128, ssh)), Diagnosis::TransportFailure);
        // Auth is not claimed from transport text: no auth marker was measured.
        assert_eq!(
            classify(&failure(128, tls)).recovery(),
            Recovery::NoSafeAction
        );
    }

    #[test]
    fn lfs_crash_is_signal_death() {
        let d = classify(&failure(139, "\n"));
        assert_eq!(d, Diagnosis::Crashed);
        assert_eq!(d.error_code(), "E_GIT_CRASHED");
    }

    #[test]
    fn hook_output_stays_unknown() {
        // precommit_fail: arbitrary user text on rc 1 must not be guessed —
        // it sits below rule 27 because the stderr is not empty.
        let d = classify(&failure(
            1,
            "commit message lint failed: subject too short\n",
        ));
        assert!(matches!(d, Diagnosis::Unknown { exit_code: 1, .. }));
        assert!(!d.is_recognized());
        assert_eq!(d.error_code(), "E_GIT_FAILED");
    }

    #[test]
    fn unrecognized_text_is_unknown() {
        let d = classify(&failure(128, "fatal: something never catalogued xyz\n"));
        assert_eq!(
            d,
            Diagnosis::Unknown {
                exit_code: 128,
                stderr: "fatal: something never catalogued xyz\n".to_string(),
            }
        );
        assert_eq!(d.message_key(), "error.git_failed");
    }

    #[test]
    fn empty_stderr_nonzero_rc_is_unknown() {
        // rc 128 with no text at all: neither the rc-1 conflict arm nor the
        // crash arm may claim it.
        let d = classify(&failure(128, ""));
        assert_eq!(
            d,
            Diagnosis::Unknown {
                exit_code: 128,
                stderr: String::new(),
            }
        );
    }

    #[test]
    fn zero_exit_with_success_text() {
        // push_ok / checkout_untracked: rc 0 with informative stderr.
        assert_eq!(
            classify(&failure(
                0,
                "To D:/item/ai-git/.tmp/errcap/origin\n * [new branch]      HEAD -> master\n"
            )),
            Diagnosis::Success
        );
        assert_eq!(
            classify(&failure(0, "Switched to branch 'other'\n")),
            Diagnosis::Success
        );
        assert_eq!(classify(&failure(0, "\n")), Diagnosis::Success);
    }

    #[test]
    fn unknown_stderr_is_clipped() {
        let huge = "x".repeat(MAX_CAPTURED_STDERR * 3);
        let d = classify(&failure(128, &huge));
        match d {
            Diagnosis::Unknown { stderr, .. } => assert_eq!(stderr.len(), MAX_CAPTURED_STDERR),
            other => panic!("expected Unknown, got {other:?}"),
        }
    }

    #[test]
    fn every_error_code_is_mirrored_in_ports() {
        // The registry-closed form of this gate. `ports/mod.rs` publishes one
        // `pub const E_*` per code so downstream matchers (the router, the UI
        // switch, the git-console filter) never re-mint a literal, and a code
        // grepped out of a log line lands on its const by name.
        //
        // Why the original test missed 91 codes: it only (a) carried a
        // hand-typed list of 42 const pairs while the file already published
        // 60, and (b) compared each const's value to its own name. It never
        // read the rest of the crate, so a bare literal minted anywhere else
        // could not fail it. All three checks below derive from source at run
        // time so they cannot drift again:
        //
        // 1. every `pub const E_*` in ports/mod.rs carries value == name;
        // 2. every code the classifier can emit is one of those consts;
        // 3. every E_-shaped string literal anywhere in core/src — excluding
        //    ports/mod.rs itself (the registry) and items gated by
        //    cfg(test) — names a published const.
        //
        // Why test items are excluded: a test may assert against a stub or
        // hypothetical code (api/mod.rs asserts E_IO against a stub) without
        // that code becoming an external contract; the registry tracks
        // contracts, not fixtures. Production sites carry no such excuse —
        // that is where the teeth are. The integration crates under core/tests
        // are test code on the same argument and sit outside this walk.
        //
        // Whitelist for E_-shaped literals that are NOT error codes: empty.
        // The measured census of core/src found every quoted match sitting in
        // a code position (a `code:` argument or a comparison), so nothing is
        // legitimately exempt. A future literal that genuinely is not a code
        // goes into `not_codes` with a one-line reason next to it.
        use std::collections::BTreeSet;
        use std::fs;
        use std::path::{Path, PathBuf};

        let not_codes: BTreeSet<&str> = BTreeSet::new();

        // A quoted token reads as an error code when it is E_ followed by at
        // least one ASCII upper-case letter, digit or underscore.
        fn looks_like_code(token: &str) -> bool {
            token.len() > 2
                && token.starts_with("E_")
                && token
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        }

        // One-file scan: every code-shaped string literal outside comments and
        // outside the item an cfg(test) attribute gates. The walker consumes
        // line comments, strings and char literals before counting braces, so
        // corpus fixtures cannot shift the brace balance while a test item is
        // being skipped. Block comments are not tracked because nothing in
        // core/src carries a code inside one (measured).
        fn scan_source(src: &str) -> Vec<(usize, String)> {
            let b = src.as_bytes();
            let mut hits: Vec<(usize, String)> = Vec::new();
            let (mut i, mut line) = (0usize, 1usize);
            let mut gating: Option<(usize, bool)> = None; // (brace depth, started)
            while i < b.len() {
                match b[i] {
                    b'\n' => {
                        line += 1;
                        i += 1;
                    }
                    b'/' if i + 1 < b.len() && b[i + 1] == b'/' => {
                        while i < b.len() && b[i] != b'\n' {
                            i += 1;
                        }
                    }
                    b'"' => {
                        let start = i + 1;
                        i += 1;
                        while i < b.len() && b[i] != b'"' {
                            if b[i] == b'\\' {
                                i += 1;
                            }
                            if i < b.len() && b[i] == b'\n' {
                                line += 1;
                            }
                            i += 1;
                        }
                        let token = &src[start..i.min(src.len())];
                        if gating.is_none() && looks_like_code(token) {
                            hits.push((line, token.to_string()));
                        }
                        if i < b.len() {
                            i += 1; // the closing quote
                        }
                    }
                    b'\'' => {
                        if i + 2 < b.len() && b[i + 2] == b'\'' {
                            i += 3;
                        } else if i + 1 < b.len() && b[i + 1] == b'\\' {
                            let mut k = i + 2;
                            while k < b.len() && b[k] != b'\'' && b[k] != b'\n' {
                                k += 1;
                            }
                            i = k + 1;
                        } else {
                            i += 1; // a lifetime, not a char literal
                        }
                    }
                    b'#' if src[i..].starts_with("#[cfg(test)]") => {
                        i += "#[cfg(test)]".len();
                        gating = Some((0, false));
                    }
                    b'{' | b'}' => {
                        if let Some((depth, started)) = gating.as_mut() {
                            if b[i] == b'{' {
                                *depth += 1;
                                *started = true;
                            } else if *started {
                                *depth = depth.saturating_sub(1);
                            }
                            if *started && *depth == 0 {
                                gating = None;
                            }
                        }
                        i += 1;
                    }
                    b';' => {
                        // The attribute on a brace-less item (a const or a use)
                        // ends at the semicolon, not at a brace.
                        if gating.map(|(_, started)| !started) == Some(true) {
                            gating = None;
                        }
                        i += 1;
                    }
                    _ => i += 1,
                }
            }
            hits
        }

        fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).expect("read_dir over core/src") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    collect_rs(&path, out);
                } else if path.extension().map(|e| e == "rs").unwrap_or(false) {
                    out.push(path);
                }
            }
        }

        let src_root = {
            let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
            p.push("src");
            p
        };

        // ---- 1. every published const carries value == its own name ----
        let ports_src =
            fs::read_to_string(src_root.join("ports").join("mod.rs")).expect("read ports/mod.rs");
        let mut published: BTreeSet<String> = BTreeSet::new();
        for l in ports_src.lines() {
            let Some(rest) = l.trim_start().strip_prefix("pub const ") else {
                continue;
            };
            let Some((name, tail)) = rest.split_once(':') else {
                continue;
            };
            let name = name.trim();
            if !looks_like_code(name) {
                continue;
            }
            let Some(q1) = tail.find('"') else { continue };
            let after = &tail[q1 + 1..];
            let Some(q2) = after.find('"') else { continue };
            assert_eq!(
                name,
                &after[..q2],
                "ports constant value must equal its name so a code greps from a log to its const"
            );
            published.insert(name.to_string());
        }
        assert!(
            !published.is_empty(),
            "ports/mod.rs must publish at least one E_* constant"
        );

        // ---- 2. every code the classifier can emit is published ----
        let emitted: std::collections::BTreeSet<&str> = [
            Diagnosis::Success,
            Diagnosis::NotARepository,
            Diagnosis::IdentityMissing,
            Diagnosis::IndexLock,
            Diagnosis::RefLock,
            Diagnosis::UnmergedFiles,
            Diagnosis::MergeStoppedOnConflict,
            Diagnosis::RebaseStoppedOnConflict,
            Diagnosis::RevertStoppedOnConflict,
            Diagnosis::OperationInProgress,
            Diagnosis::DetachedHead,
            Diagnosis::NothingToCommit,
            Diagnosis::NothingToAmend,
            Diagnosis::CheckoutBlocked,
            Diagnosis::UntrackedBlocked,
            Diagnosis::BranchCheckedOut,
            Diagnosis::LongPathsWarning,
            Diagnosis::PathspecNoMatch,
            Diagnosis::UnknownRevision,
            Diagnosis::UpstreamInvalid,
            Diagnosis::InvalidObject,
            Diagnosis::UnshallowRedundant,
            Diagnosis::GpgSignFailed,
            Diagnosis::PorcelainUnsupported,
            Diagnosis::PushNonFastForward,
            Diagnosis::PushHookDeclined,
            Diagnosis::PushShallowRejected,
            Diagnosis::PushRemoteCheckedOut,
            Diagnosis::NoPushDestination,
            Diagnosis::TransportFailure,
            Diagnosis::HostKeyUnverified,
            Diagnosis::SshKeyRejected,
            Diagnosis::CredentialRejected,
            Diagnosis::CredentialHelperFailed,
            Diagnosis::SourceNotARepository,
            Diagnosis::DestinationOccupied,
            Diagnosis::ObjectCorrupt,
            Diagnosis::WriteBlocked,
            Diagnosis::DiskFull,
            Diagnosis::UnsafeOwnership,
            Diagnosis::LfsUnavailable,
            Diagnosis::Crashed,
            Diagnosis::Unknown {
                exit_code: 1,
                stderr: String::new(),
            },
        ]
        .iter()
        .map(|d| d.error_code())
        .collect();
        let published_codes: std::collections::BTreeSet<&str> =
            published.iter().map(|s| s.as_str()).collect();
        let missing: Vec<&str> = emitted.difference(&published_codes).copied().collect();
        assert!(
            missing.is_empty(),
            "codes emitted by the classifier but not published in ports: {missing:?}"
        );

        // ---- 3. no bare code literal anywhere in core/src outside the registry ----
        let mut files = Vec::new();
        collect_rs(&src_root, &mut files);
        files.sort();
        let ports_file = src_root.join("ports").join("mod.rs");
        let mut unmirrored: Vec<String> = Vec::new();
        for path in &files {
            if path == &ports_file {
                continue; // the registry itself — check 1 reads it
            }
            let src = fs::read_to_string(path).expect("read a core/src file");
            for (line, code) in scan_source(&src) {
                if not_codes.contains(code.as_str()) || published.contains(&code) {
                    continue;
                }
                unmirrored.push(format!("{}:{line}: unmirrored code {code}", path.display()));
            }
        }
        assert!(
            unmirrored.is_empty(),
            "error-code literals minted outside the ports registry:\n{}",
            unmirrored.join("\n")
        );
    }

    #[test]
    fn recovery_action_keys_are_distinct_and_cover_every_arm() {
        // The dialog builds its button from `action_key`, so two arms sharing a
        // key would render the same label for different commands.
        use std::collections::BTreeSet;
        let arms = [
            Recovery::NoSafeAction,
            Recovery::RetryWithAuthentication,
            Recovery::SetConfigAndRetry {
                setting: "core.longpaths",
                value: "true",
            },
            Recovery::PullThenRetry,
            Recovery::StashThenRetry,
            Recovery::SetIdentity,
            Recovery::OpenRemoteSetup,
            Recovery::OpenConflictResolution,
            Recovery::TrustRepository,
            Recovery::OpenOperationStatus,
            Recovery::DiscardUntrackedAndRetry,
            Recovery::RunFsck,
            Recovery::CloneFromOrigin,
            Recovery::ReviewHostKey,
            Recovery::InstallLfs,
            Recovery::RetrySameCommand,
            Recovery::FetchUnshallow,
            Recovery::OpenSigningSettings,
        ];
        let keys: BTreeSet<&str> = arms.iter().map(|r| r.action_key()).collect();
        assert_eq!(
            keys.len(),
            arms.len(),
            "one action_key per Recovery arm, including the payload-carrying SetConfigAndRetry"
        );
        // Exactly one arm is destructive, and it is the one that deletes an
        // untracked file — the UI's confirm gate relies on that set staying a
        // singleton, so an accidental second member is a product decision, not a
        // typo this test should let through.
        let destructive: Vec<&str> = arms
            .iter()
            .filter(|r| r.is_destructive())
            .map(|r| r.action_key())
            .collect();
        assert_eq!(destructive, vec!["recovery.discard_untracked_and_retry"]);
    }

    #[test]
    fn message_keys_and_codes_are_unique_per_meaning() {
        // Every arm — including Success, Unknown and the two LongPaths shapes —
        // carries its own message key, because the key *is* the sentence shown.
        // The list is exhaustive on purpose: a new variant has to be added here
        // for the uniqueness guarantee to cover it.
        let all = [
            Diagnosis::Success,
            Diagnosis::NotARepository,
            Diagnosis::IdentityMissing,
            Diagnosis::IndexLock,
            Diagnosis::RefLock,
            Diagnosis::UnmergedFiles,
            Diagnosis::MergeStoppedOnConflict,
            Diagnosis::RebaseStoppedOnConflict,
            Diagnosis::RevertStoppedOnConflict,
            Diagnosis::OperationInProgress,
            Diagnosis::DetachedHead,
            Diagnosis::NothingToCommit,
            Diagnosis::NothingToAmend,
            Diagnosis::CheckoutBlocked,
            Diagnosis::UntrackedBlocked,
            Diagnosis::BranchCheckedOut,
            Diagnosis::LongPathsWarning,
            Diagnosis::LongPathsBlocked,
            Diagnosis::PathspecNoMatch,
            Diagnosis::UnknownRevision,
            Diagnosis::UpstreamInvalid,
            Diagnosis::InvalidObject,
            Diagnosis::UnshallowRedundant,
            Diagnosis::GpgSignFailed,
            Diagnosis::PorcelainUnsupported,
            Diagnosis::PushNonFastForward,
            Diagnosis::PushHookDeclined,
            Diagnosis::PushShallowRejected,
            Diagnosis::PushRemoteCheckedOut,
            Diagnosis::NoPushDestination,
            Diagnosis::TransportFailure,
            Diagnosis::HostKeyUnverified,
            Diagnosis::SshKeyRejected,
            Diagnosis::CredentialRejected,
            Diagnosis::CredentialHelperFailed,
            Diagnosis::SourceNotARepository,
            Diagnosis::DestinationOccupied,
            Diagnosis::ObjectCorrupt,
            Diagnosis::WriteBlocked,
            Diagnosis::DiskFull,
            Diagnosis::UnsafeOwnership,
            Diagnosis::LfsUnavailable,
            Diagnosis::Crashed,
            Diagnosis::Unknown {
                exit_code: 128,
                stderr: String::new(),
            },
        ];
        let mut keys: Vec<&str> = all.iter().map(|d| d.message_key()).collect();
        keys.sort();
        let before = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), before, "message_key must be one per variant");
        assert!(Diagnosis::Success.is_recognized());
        // Two LongPaths arms share the fix code but keep distinct message keys.
        assert_eq!(
            Diagnosis::LongPathsWarning.error_code(),
            Diagnosis::LongPathsBlocked.error_code()
        );
    }
}
