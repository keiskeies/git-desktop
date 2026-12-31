/**
 * Engine-originated message keys (`GitError` / `ApiError` message keys in Rust).
 * Kept separate from the screen copy so the engine contract can be audited
 * independently: every key a command can return must have copy in this file or
 * in `resources.ts`. The merge prefers `resources.ts`, so a key the screen copy
 * already defines must not also be written here: the entry here never renders,
 * and it drifts out of sync with the string users actually see.
 */

export const engineMessages = {
  'en-US': {
    branch: {
      checked_out: 'That branch is already checked out',
      // The `*_failed` family is the second engine's own failure (adapters/git2.rs):
      // libgit2 refuses without explaining, so the engine's text stays in
      // ApiError.context and the sentence states which action was refused.
      create_failed: 'The branch could not be created',
      delete_failed: 'The branch could not be deleted',
      exists: 'A branch with this name already exists',
      lookup_failed: 'The branch could not be read from the repository',
      not_found: 'The branch no longer exists',
      not_merged: 'The branch is not fully merged; use force delete to remove it',
      protected: 'This operation is blocked because the branch is protected. See Protected branches in settings; a repository override replaces the global list, and "show details" names the list and the rule that applied.',
      rename_failed: 'The branch could not be renamed',
    },
    blame: {
      failed: 'Could not load blame for this file',
    },
    // E_BLOB_TOO_LARGE (app/session.rs `take_blob`, src-tauri `blob_preview`).
    // The measured size and the path ride in ApiError.context, so the headline
    // stays free of any number: naming the cap here would be a second source of
    // truth for `BLOB_READ_LIMIT` and would silently lie the day the cap moves.
    // "stored version" is deliberate — the working copy is bounded separately
    // (WORKTREE_READ_LIMIT) and reports under its own key.
    blob: {
      too_large: 'The stored version of this file is too large to open here.',
    },
    checkout: {
      block: {
        local_changes: 'This file has local changes the target branch would overwrite',
        // The index already records this removal, so it is a decision rather than loose
        // work: the fix is to unstage it, not to stash or discard the file.
        staged_removal: 'A removal you staged here would be overwritten by the target branch',
        untracked: 'An untracked file here would be overwritten by the target branch',
      },
      discard_failed: 'Local changes could not be discarded, so the branch was not switched',
      // The libgit2 lane's catch-all (adapters/git2.rs): its `safe()` strategy refuses
      // rather than overwriting, and the reason is in ApiError.context.
      failed: 'The worktree could not be switched. Nothing was changed.',
      no_head: 'The repository has no commit to switch from',
      // E_STASH_RENAME_NO_ROOM raised by the checkout 「改名」 exit (app/session.rs
      // `checkout_rename_and_switch`). Its own key rather than `stash.rename_no_room`:
      // the stash sentence promises the entry stays in the list, and here there is no
      // entry — what did not happen is the switch. Same shape as the stash trio: leads
      // with what did NOT happen, then names the one fix outside the repository. The
      // paths ride `ApiError.context` (a path list, untranslated, printed verbatim by
      // the generic error lane), so no placeholder here.
      rename_no_room: 'None of the files in the way could be renamed: every available name is already taken, so the branch was not switched. Delete or rename one of them in your folder, then try again.',
      stash_failed: 'The local changes could not be stashed, so the branch was not switched',
      // Both stash lanes that keep the entry report this key, and the generic error
      // path renders no interpolation variables, so the sentence names where the
      // entry lives instead of interpolating ApiError.context (the surviving
      // selector is in the details) — a placeholder here would print literally.
      stash_kept: 'Switched, but the stashed changes conflict and are still in the stash list',
      // E_CHECKOUT_UNSTAGE_FAILED (app/session.rs `checkout_branch_unstaging`). Its own
      // sentence rather than reset.failed's commit-undo copy: the user pressed a switch,
      // and the staged removal is still staged, so nothing has to be recovered.
      unstage_failed: 'The staged removal could not be unstaged, so the branch was not switched',
    },
    cherry_pick: {
      // Same family as revert.failed: conflicts are reported as conflicts by
      // succeed_or_conflict, so this arm only covers a refusal that is not a conflict.
      failed: 'The commit could not be cherry-picked',
    },
    clipboard: {
      read_failed: 'The clipboard could not be read',
      text_unavailable: 'The clipboard no longer has any text to paste',
      too_large: 'The clipboard text is too large to paste here. Copy a smaller selection and try again.',
    },
    clone: {
      auth_failed: 'Authentication failed. Check your credentials and remote URL.',
      failed: 'The clone failed',
      network_failed: 'Could not reach the remote repository. Check the network and URL.',
      unavailable: 'Cloning is unavailable in this build',
    },
    commit: {
      amend_no_head: 'There is no commit to amend',
      amend_no_message: 'The amended commit would have an empty message',
      conflicts_blocked: 'Resolve conflicts before committing',
      empty_message: 'Enter a commit message',
      failed: 'The commit could not be created',
      // Diagnosis::GpgSignFailed (domain/errorscan.rs): git's own tail ("failed to
      // write commit object") is in ApiError.context, so the sentence states the
      // refused half and points at the capability the settings audit reports.
      gpg_failed: 'The commit could not be signed with GPG. Check that a signing tool is configured.',
      // DESIGN.md 2.10.4 routes hook output to the output panel, so the toast states the
      // refusal; the hook's own stderr is the detail, already carried in ApiError.context.
      hook_failed: 'A Git hook rejected the commit',
      // E_HOOK_TIMEOUT is the other half of a hook that blocked a commit, and it needs its
      // own sentence because the advice is opposite: a refusal means read the hook's output
      // and fix the work, a timeout means the hook never finished and its output may be
      // empty. The copy states only what the engine knows (it stopped the hook and did not
      // commit), claims no cause — a hook that ran out of time is equally a hook parked on a
      // prompt — and names the one control that gets the user unblocked right now
      // (`commit.optionHooks`, rendered as 「Run Git hooks」). The bound itself is not
      // restated here: it is in ApiError.context, and repeating the number in two places is
      // how a copy and a constant start disagreeing.
      hook_timeout:
        'A Git hook ran too long and was stopped, so this commit did not happen. Fix the hook, or turn off Run Git hooks for this commit.',
      nothing_selected: 'Select at least one file to commit',
      // Diagnosis::NothingToCommit (domain/errorscan.rs): the user pressed commit
      // with nothing staged — a normal outcome, reported by git with a normal
      // message rather than an error, so the line is a status, not a failure. It
      // claims only what the classifier knows: nothing was staged to record.
      nothing_to_commit: 'There is nothing to commit. Stage the changes you want to include first.',
    },
    compare: {
      unknown_revision: 'The revision could not be resolved',
    },
    config: {
      failed: 'Could not read the repository configuration',
      // E_CONFIG_UNSAFE: nothing broke, so the sentence must not blame the user's
      // configuration (that is `config.failed`). The refused pair arrives in the
      // error context, which 「显示详情」 shows, so the headline says only why the
      // request left the allowlist.
      repair_refused: 'This program will not write that Git setting, because it cannot verify the change is safe',
    },
    conflict: {
      malformed: 'The conflict markers in this file are malformed',
      // Diagnosis::UnmergedFiles (domain/errorscan.rs): the index holds unmerged
      // paths, which is the one state every refused write (merge, commit, checkout)
      // shares; the fix is the conflict banner, so the sentence points there.
      unmerged_files: 'Some files are still unmerged; resolve the conflicts first',
      // Resolving by removal (`session.rs removal_allowed` / `git2.rs
      // resolve_by_removal`). Three refusals because three different things went
      // wrong, and each sentence names the fact the user can act on:
      // `removal_blocked` is a state the policy will never allow (the conflict is
      // about content), `removal_not_unmerged` is a row that drifted since the tree
      // was drawn, and `removal_nothing_selected` is the empty selection. None of
      // them says "failed" without also saying whether the file was touched — all
      // three leave it exactly where it was, which is the one thing a user who just
      // clicked Delete needs to know first.
      removal_blocked:
        "This file's conflict is about its contents, so deleting it is not a resolution. Open the file to choose which version to keep.",
      removal_nothing_selected: 'Select at least one conflicted file to remove',
      removal_not_unmerged:
        'This file is no longer in conflict, so nothing was deleted. Refresh to see its current state.',
      // `markResolved` is `git add -A`, which on a delete/modify (DU/UD) row clears
      // the stages and silently commits the version still on disk — a keep-side
      // decision. The panel already disables the entry for those rows
      // (`markResolvedAmbiguousStates`); this is the engine refusing the same thing
      // so a second dispatch source cannot take that decision either. It points at
      // the two entries that DO choose a side. Copy mirrors `removal_blocked`:
      // names the fact, then the actionable next step, and never says the file
      // changed (it did not — this refuses before spawning).
      mark_resolved_side_kept:
        'This file was deleted on one side and changed on the other, so "mark resolved" would quietly keep whichever version is on disk. Choose a side instead, or remove the file.',
      // The resolution editor's write lane is `git add`, which lands on any path in
      // the repository, so a surface left open on a row that stopped being a conflict
      // (resolved in another terminal, or by a stash pop) would stage that file
      // anyway. This refuses before the file is written, so nothing on disk changed.
      // The sentence stays surface-neutral on purpose: two surfaces reach this key —
      // the editor (whose Result text survives, because its failure path sets only the
      // busy flag and the error, and whose close path already confirms discarding an
      // edited Result) and the panel/banner file-level Accept (which has no text of
      // the user's at risk, it re-reads the side from the engine). The engine cannot
      // tell them apart, so the copy claims what is true in both, in the same shape as
      // `removal_not_unmerged` below: the fact, then the one step that is never wrong.
      save_resolution_not_unmerged:
        'This file is no longer in conflict, so nothing was written to it. Refresh to see its current state.',
      unterminated: 'A conflict block is not terminated',
    },
    console: {
      invalid: 'Enter a git command starting with "git" and a subcommand',
    },
    credential: {
      applied: 'The credential is kept in memory for this session only and will be gone when the tab closes',
      config_unreadable: "Could not read Git's credential helper configuration, so it is not known which credential helper chain to save to",
      erase_done: 'No credential helper holds a credential for this host any more',
      erase_incomplete: 'A credential helper still holds a credential for this host, so the next push may still use it',
      erase_unverified: 'Git accepted the removal, but it could not be confirmed that no helper still holds a credential',
      helper_failed: 'The credential helper exited with an error',
      incomplete: 'Enter both a username and a password or token',
      not_stored: 'Git accepted the credential, but no credential helper saved it',
      protocol_unsupported: 'Only http and https remotes can hold a credential entered here',
      stored: 'The credential helper saved the credential for this host',
      unavailable: 'Credential storage is not available for this repository',
    },
    diff: {
      // The libgit2 read lane: building the staged/unstaged comparison is a pure read,
      // so the honest instruction is to try again rather than to fix something.
      failed: 'The changes could not be compared',
      not_changed: 'This file has no changes to show',
    },
    drop: {
      // E_INVALID_ARGS from `RepoSession::drop_commit_paths`: the dispatch carried an empty
      // list. The menu item that opens the picker is disabled with nothing checked, so this
      // is only reachable from a stale selection (files untracked in a commit another window
      // just rewrote) — which is why it reads as "pick something" rather than as an error.
      no_paths_selected: 'Select at least one file to remove from this commit.',
      // The six refusals of the history-rewrite pre-flight (domain/history.rs
      // `rewrite_refusal`) plus the two failure sentences. All of them mean *nothing
      // was rewritten*, so none of them tells the user to fix a repository — they name
      // the one thing to change (commit or stash first, pick another commit) and stop.
      // `not_in_history` is the stale-log case: the row was clicked from a list that
      // another window or a CLI rewrite already invalidated, so the advice is to
      // refresh rather than to repair.
      unborn: 'There are no commits in this repository yet, so there is nothing to remove',
      not_in_history:
        'This commit is no longer in the current history. Refresh the log and try again.',
      only_commit:
        'This is the repository’s only commit, and dropping it would leave an empty repository. Delete the repository instead.',
      merge_in_history:
        'A merge sits between this commit and the tip, and dropping it would flatten that merge. Revert the commit instead.',
      index_dirty: 'Commit or stash the staged changes before rewriting history.',
      worktree_dirty: 'Commit or stash your changes before rewriting history.',
      // Same reason the engine has a separate refusal for this state: the two sentences
      // above ask for a commit, which is impossible while a path is unmerged.
      conflicts:
        'A merge is still in progress with unresolved conflicts. Resolve or abort it before rewriting history.',
      failed: 'The commit could not be dropped',
      // E_DROP_PARTIAL_FAILED: the sequence was aborted by us and the branch is back
      // where it started (measured restorative, probe99 CASE A/B3), so the sentence can
      // promise that out loud — which is exactly what distinguishes it from
      // `drop.failed`, where a stopped sequence is still waiting for Continue or Abort.
      partial_failed:
        'The changes could not be removed from this commit. Your history and files were left untouched.',
    },
    // The inline editor (DESIGN.md 2.3 「✎ 编辑（不支持则回退外部编辑器）」).
    // `refuse.*` are the answers of `api::EditRefuseDto::message_key`; `save.*`
    // are the write lane's own `GitError` keys (adapters/git2.rs
    // `save_worktree_file_body`) that reach the UI as an `ApiError`. The split is
    // real rather than tidiness: a refusal says "this file is not editable here"
    // and the panel answers with the external editor, while `save.*` says "this
    // write did not happen" and the user's text stays as it was. No sentence names
    // a size or a cap: the numbers of `large` ride as fields on the refusal, and a
    // budget restated in prose is a second source of truth for `LARGE_FILE_BYTES`
    // that silently lies the day it moves.
    edit: {
      refuse: {
        binary:
          'This file holds bytes that are not text, so an edit here could not save them unchanged.',
        encoding: 'This file is not UTF-8 text, so an edit here could not save it unchanged.',
        large: 'This file is larger than the inline editor opens.',
        // The only refusal whose next step is the same control the user already
        // has, so the sentence names it instead of leaving a dead end.
        lone_break:
          'The text contains a line break made of a single carriage return, which git does not count as a line. Pick a line-ending style to save.',
        lone_cr:
          'This file ends its lines with a single carriage return, which git does not count as a line break.',
        not_file: 'This path is not a regular file, so there is no content here to edit.',
        nothing_to_write: 'There is nothing to write: an empty file cannot also end with a line break.',
        stale:
          'This file changed on disk after it was opened, so nothing was overwritten. Reload it to keep editing.',
      },
      save: {
        // The session applies the editor's own budget before the lane is reached,
        // so `too_large` here is an engine-side fault note rather than an
        // instruction a user acts on; it still needs copy, or a raw key renders.
        not_file: 'This path stopped being a regular file, so the file was not saved.',
        stale: 'This file changed on disk while it was being saved, so nothing was overwritten.',
        too_large: 'The edited file is larger than this application writes from the editor.',
        // app/session.rs `save_file_body`: the write lane reported content that
        // contradicts what the assembler refuses to produce, which is an engine
        // defect rather than a file property. Copy exists so a development build
        // shows a sentence; the detail line carries the body it could not explain.
        unexpected_body: 'The saved content could not be read back as text, so its details are unknown.',
      },
    },
    // The line-ending engine (domain/eol.rs) predicts git's conversions per file
    // before anything is staged, so the CRLF dialog can name every affected file:
    // `git add` with core.safecrlf=true aborts the whole batch at the first lossy
    // file and its stderr names only that one. `refuse` and `warning` are measured
    // to be one condition in two severities — the files safecrlf=warn reports are
    // exactly the files safecrlf=true refuses — so the sentences differ in
    // severity only, never in the facts they state.
    eol: {
      action: {
        // The two buttons of the DESIGN.md 2.10.4 dialog, in the design's own words.
        // Imperative, no trailing period, and short enough to sit inside a button
        // (the Chinese pair fits in six characters).
        commit_as_is: 'Commit As Is',
        fix_and_commit: 'Fix and Commit',
      },
      autocrlf: {
        // Option labels for core.autocrlf. `unset` and `false` measure
        // byte-identical (probe eol28 under config isolation) yet mean different
        // things — nothing ever set it vs it was set off — so the read-only
        // settings view must keep them apart. `true` and `input` are labelled by
        // what they do to a file; `input` never touches the working copy, which is
        // the whole user-visible difference from `false`.
        false: 'Off',
        input: 'Store LF, leave files as they are',
        true: 'Store LF, check out CRLF',
        unset: 'Not configured',
      },
      // The four keys below are flat (`config_unusable`, not `config.unusable`)
      // because that is the literal the Rust side emits — `ApiError::new` and
      // `EolAssessmentDto::Unusable` carry the whole string, and the audit resolves
      // a key by splitting on `.`. Renaming them here would silently drop the copy.
      //
      // `config_unusable` is a state where the gate has no prediction to show, kept
      // out of `assessed` so the dialog cannot read it as "checked, nothing to warn
      // about" (D32). The key and value it choked on travel on the DTO and render in
      // the dialog's own detail row, because that typo lives in the repository's
      // config and the user has to see it to fix it.
      config_unusable: 'This repository has a line-ending setting Git cannot read, so nothing could be checked before committing.',
      // A refusal of an action rather than a warning: the guard is off, yet the user
      // explicitly clicked 「Fix and Commit」. The sentence says the action did not
      // run instead of inventing a reason (session.rs treats this arm as
      // unreachable-by-construction, so it is a defect signal, not a routine state).
      config_unreachable: 'The line-ending fix could not run.',
      nothing_selected: 'No files were selected to check.',
      // The engine's write refused mid-fix; the paths already rewritten stay fixed,
      // so the sentence must not read as "nothing happened".
      write_failed: 'The line-ending fix could not be written to some files.',
      platform: {
        // Which convention `core.eol=native` and autocrlf resolve to. Named after the
        // git being driven, not this app's OS (DESIGN.md 2.12 tool roles), and shown
        // only as part of the details row — a user on Windows needs to know the
        // endings came from a convention, not from a per-file choice.
        unix: 'LF (Unix convention)',
        windows: 'CRLF (Windows convention)',
      },
      profile: {
        // One word per cell of the "current endings" table column. `empty` also
        // covers content with no terminator at all — labelling that LF would claim
        // an ending the file does not have. `lone_cr` is a CR with no LF after it:
        // editors show it as a line break while git counts the file as binary,
        // which is why this state explains a conversion that looks skipped.
        crlf: 'CRLF',
        empty: 'None',
        lf: 'LF',
        lone_cr: 'Lone CR',
        mixed: 'Mixed',
      },
      refuse: {
        // What core.safecrlf=true refuses, kept in git's own sentence ("CRLF would
        // be replaced by LF in <path>") with the path swapped for "this file": the
        // same fatal line also reaches the Git console (DESIGN.md 4.10), and the
        // user should be able to match the two. No path is interpolated — the
        // generic error path renders no variables, and the dialog already lists
        // the affected files.
        crlf_would_be_replaced_by_lf: 'CRLF would be replaced by LF in this file',
        lf_would_be_replaced_by_crlf: 'LF would be replaced by CRLF in this file',
      },
      safecrlf: {
        // Each mode labelled by what the guard does to a lossy file. No `unset`
        // twin is needed here: an absent core.safecrlf is modelled as `false`,
        // which is git's own measured default.
        false: 'Off',
        true: 'Refuse lossy conversions',
        warn: 'Warn but convert anyway',
      },
      target: {
        // Names the ending the path will end up with in the working tree. The
        // platform value is the convention of the git being driven, not of this
        // app's OS (DESIGN.md 2.12 tool roles), so the label stays generic.
        crlf: 'CRLF',
        lf: 'LF',
        platform: 'Platform default',
      },
      unreadable: {
        // One row per path the gate reached no conclusion about. Each sentence names
        // its own cause because the remedies differ — one is a `.gitattributes`
        // problem, one a file that is not on disk, one the reader's size ceiling, one
        // the filesystem — and a shared "unknown" line would leave nothing to act on.
        // Telling someone a file they can see in their editor has vanished is worse
        // than telling them nothing, which is why `missing` says "not on disk" rather
        // than "deleted". No size is quoted: the ceiling is `WORKTREE_READ_LIMIT` and
        // would rot here the moment it changed.
        attributes: 'Git did not report the line-ending rules for this file, so it was not checked.',
        io: 'This file could not be opened, so it was not checked.',
        missing: 'This file is not on disk, so it was not checked.',
        too_large: 'This file is larger than the pre-commit check reads, so it was not checked.',
      },
      warning: {
        // Same condition as `refuse` at warn severity: the conversion proceeds, so
        // the sentence describes what happens to the file instead of reporting a
        // refusal — warning_key's rule is that it must not read like a failure.
        crlf_to_lf: 'Committing will drop the CR endings in this file, and they will not come back',
        lf_to_crlf: 'Check-out will turn the LF endings in this file into CRLF',
      },
    },
    error: {
      bare_repository: 'Bare repositories cannot be opened in the workbench',
      // Diagnosis::Crashed (domain/errorscan.rs): the git child died on a signal
      // (measured: a missing git-lfs filter, rc 139, no stderr). Nothing was
      // written, and git's own advice is the tool that died, so the sentence says
      // which side failed rather than guessing at the cause.
      crashed: 'Git stopped unexpectedly while running this command; nothing was changed',
      // Diagnosis::CredentialRejected (domain/errorscan.rs): the HTTPS exchange
      // reached the remote and died at the credential step (measured: "Authentication
      // failed for 'https://…'" and "could not read Username for '…'" — including the
      // shape where the prompt helper itself could not run). An SSH key refusal is
      // error.ssh_key_rejected; a connection that died before any exchange is
      // error.transport_failed, which is why the sentence names the sign-in step and
      // stops there.
      credential_rejected:
        'The remote refused your sign-in, or Git could not ask for a credential. Check the credential used for this host.',
      // Diagnosis::CredentialHelperFailed (domain/errorscan.rs): git could not run the
      // configured credential helper (measured: `git: 'credential-…' is not a git
      // command`, `get: line 1: … command not found`, `warning: invalid credential
      // line`, or the MSYS runtime dying on NtCreateDirectoryObject), so nothing
      // reached the remote and no credential was sent. Distinct from
      // error.credential_rejected: the login dialog would save through the same
      // helper. No path is quoted: ApiError.context carries the scrubbed stderr.
      credential_helper_failed: 'Git could not run the credential helper, so no credential was sent. Check the credential.helper setting (git config --get-all credential.helper) and that the helper can run.',
      // Diagnosis::DestinationOccupied (domain/errorscan.rs): the folder chosen to
      // receive a clone already holds something, measured as one sentence for four
      // different contents — a file, an empty subdirectory, a plain file at the
      // destination path, and a complete repository from an earlier clone of the
      // same URL (all rc 128, `.tmp/r97-cloneprobe/work`). The wording therefore
      // says only "not empty", the one thing true of all four; "a repository is
      // already here" would be false for the first three, and git's refusal is not
      // about what the contents are. No path is quoted: ApiError.context carries it.
      destination_occupied:
        'The destination folder is not empty, so Git will not write into it. Choose an empty folder.',
      // Diagnosis::DiskFull (domain/errorscan.rs): the filesystem holding the
      // repository is full (the fixed ENOSPC text). A full disk is fixed outside
      // git and git writes through a lock-and-rename that keeps the previous
      // content intact, so "free space, run the same command again" is the whole
      // claim — no amount of space is quoted because the classifier cannot know it.
      disk_full: 'The disk holding this repository is full. Free up space and try again.',
      git_failed: 'The git command failed',
      git_not_found: 'Git was not found on PATH. Install Git or configure its location.',
      // No version is named: the probe carries it in GitProbeDto.minimum and the
      // settings page renders it (settings.gitPathTooOld), while the generic error path
      // renders no interpolation variables and would print the placeholder itself.
      git_version_unsupported:
        'This Git version is too old, so command line features are disabled. Upgrade Git or point to a newer executable.',
      git_unparsable_version: 'Could not read the Git version from the configured executable.',
      // Diagnosis::HostKeyUnverified (domain/errorscan.rs): SSH refused the
      // connection because it could not verify the server's key — both the
      // never-seen and the changed key land here, because comparing the
      // fingerprint is the only safe move for either, so the sentence must not
      // read as "just connect" and the changed key is never silently re-accepted.
      host_key_unverified: "Git did not connect because SSH could not verify this server's identity.",
      // 2.10.4 splits a held index.lock (retryable, DESIGN.md 2.10.4 「index.lock 被占用」)
      // from other index I/O, so the sentence names the two causes the user can act on.
      index_lock:
        'Another Git operation is still using this repository. Close the other Git client and try again.',
      internal: 'An internal error occurred. Check the log for details.',
      // ApiError.context carries the rejected text (the builder takes the value), and a
      // hash only reaches this path when it was typed or pasted rather than clicked.
      invalid_oid: 'That commit hash is not a valid object ID. Copy it again from the log.',
      // DESIGN.md 4.7: the rejected path travels in ApiError.context, which the details
      // panel already shows, so the sentence states the fix instead of repeating it.
      invalid_path: 'This path cannot be opened. Choose a folder that exists.',
      io: 'A file operation failed',
      // Diagnosis::LfsUnavailable (domain/errorscan.rs): the git-lfs filter is
      // missing or could not serve the content, so git refused the operation
      // (measured: the shell's own `git-lfs: command not found` inside a failed
      // clean/smudge filter). The capability probe already carries the LFS
      // version, so the recovery panel can state "not installed" as a fact; the
      // sentence itself only names what failed.
      lfs_unavailable: 'Git could not complete the operation because Git LFS is not available',
      // Diagnosis::Success (domain/errorscan.rs): rc 0 with nothing to report. The
      // key exists so a caller can render any diagnosis without a special case; it
      // never surfaces as an error, which is what the neutral sentence reflects.
      none: 'The command completed without an error',
      not_a_repository: 'This folder is not a Git repository. Open the folder above it, or clone.',
      // Named in ApiError.context (for example "commit a1b2c3d"), which is exactly the
      // case where a ref the user clicked has been rebased, deleted or garbage collected.
      not_found: 'That Git object no longer exists. Refresh to see the current state.',
      not_implemented: 'The configured Git engine does not support this operation.',
      open_failed: 'The repository could not be opened',
      // Diagnosis::ObjectCorrupt (domain/errorscan.rs): a repository object on
      // disk cannot be read (measured: loose/packed corrupt, pack checksum and
      // CRC mismatches). The fsck button is read-only; re-clone, the other half
      // of the design's pair, stays the user's decision, so the sentence says
      // what is broken without promising either fix.
      object_corrupt: 'Some repository objects on disk are damaged and Git could not read them',
      // Diagnosis::OperationInProgress (domain/errorscan.rs): a sequencer is
      // mid-flight and refused the new command (measured: an existing rebase-merge
      // directory, "cannot switch branch while rebasing"). domain::history mints the
      // same key from its own pre-flight, which is why a merge is named too: a parked
      // `--no-commit` merge blocks a history rewrite as well, and `commit --amend`
      // there fails with a raw git sentence (probe102 CASE C/D). Continue and abort
      // both live in the operation notice, so the sentence names the blocking state,
      // not a command to run from this dialog.
      operation_in_progress: 'A rebase, cherry-pick, revert or merge is still in progress. Finish or abort it first.',
      // Diagnosis::PorcelainUnsupported (domain/errorscan.rs): the installed git is
      // older than the machine output format the adapter asked for, which the
      // version floor check normally refuses up front (adapters/cli.rs). The floor
      // value lives in the probe DTO, so no version number is quoted here.
      porcelain_unsupported: 'This Git version does not support the command format that was requested. Upgrade Git.',
      // The rejected repository id is in ApiError.context; the tab was usually closed
      // (or the LRU released it) while a job for it was still in flight.
      repo_not_found: 'That repository is no longer open here',
      // E_READ_LANE_BUSY (app/executors.rs): the global read inbox is full, so this
      // read was refused instead of queued behind work the machine cannot serve.
      // The sentence says which side is busy — the app's own queue, not the
      // repository, which is healthy and would mislead the user into touching it —
      // and offers the only real next step. No queue depth is quoted: the generic
      // error path renders no interpolation variables and would print a placeholder.
      read_lane_busy: 'This app is still catching up on other repository reads. Try again in a moment.',
      // E_WRITE_LANE_BUSY (app/executors.rs): the mutation pool is full, so an
      // operation the user pressed has not started. The sentence has to say it did
      // not start — a push or checkout that is merely waiting looks identical to one
      // that failed if the wording only mentions a queue — and it must not suggest the
      // repository is at risk, because nothing was touched.
      write_lane_busy: 'Other repository operations are still running. This one did not start; try again.',
      // Diagnosis::SourceNotARepository (domain/errorscan.rs): the remote or path a
      // command named answered, and the answer was "no repository here" — measured
      // as two wordings over four shapes (absolute path that does not exist, an
      // existing directory that is not a repository, a relative miss, an existing
      // empty directory; all rc 128, `.tmp/r97-cloneprobe/work`). It is deliberately
      // not the network sentence: the connection worked, so "check your proxy" would
      // send the user to debug something they do not have. Not split into
      // "missing" versus "not a repository" because git prints byte-identical text
      // for both, and a sentence guessing one would be a guess presented as a fact.
      // It is not clone-specific either: `git ls-remote` and `git fetch` print the
      // same block when the remote disappears (both measured), so the sentence names
      // the address rather than the operation.
      source_not_a_repository:
        'That address is not a Git repository. Check the address or the path you typed.',
      // Diagnosis::SshKeyRejected (domain/errorscan.rs): the remote refused the
      // presented SSH key (measured `Permission denied (publickey)`), so the
      // sentence names the credential side that said no — a filesystem
      // "Permission denied" is error.write_blocked, a different problem.
      ssh_key_rejected: 'The remote refused the SSH key it was given. Check which key you use for this host.',
      too_many_repositories: 'Too many repositories are open. Close one before opening another.',
      // Diagnosis::TransportFailure (domain/errorscan.rs): the connection died before
      // any protocol exchange (measured: a TLS EOF and an ssh timeout). Auth is
      // deliberately not claimed — the adapter's sync lane owns that split, which is
      // why the sentence stops at reachability.
      transport_failed: 'The connection to the remote ended before Git could exchange any data',
      // Diagnosis::UnsafeOwnership (domain/errorscan.rs): git refuses to touch a
      // repository directory owned by another account (measured "detected dubious
      // ownership"). Nothing about the disk is wrong — the fix is the explicit
      // trust decision the recovery button offers — so no copy blames the folder.
      unsafe_ownership: 'Git will not open this repository because its folder belongs to another user account.',
      // 4.7 窗口策略: extra windows are an escape hatch, so the bound is stated as a
      // number the user can act on rather than "too many".
      window_limit: 'Too many windows are open. Close one and try again; the limit is {{context}}.',
      window_open_failed: 'A new window could not be opened ({{context}}).',
      // Diagnosis::WriteBlocked (domain/errorscan.rs): git could not write where
      // it needed to — an ACL or a missing/broken location (measured Permission
      // denied and No such file or directory strerror tails). The fix happens
      // outside this app, so the sentence names what failed and the two things
      // the user can check, nothing more.
      write_blocked: 'Git could not write to the repository. Check that its folder exists and allows writing.',
    },
    fetch: {
      auth_failed: 'Authentication failed while fetching',
      cancelled: 'Fetching stopped here, the remotes below were never contacted',
      complete: 'Every remote was fetched',
      failed: 'The fetch failed',
      // Single-remote wording: the multi-remote sentences claim something about "every
      // remote" / "the remotes below", and after `git fetch origin` on a repository with
      // other remotes both claims are unearned.
      one_cancelled: 'Fetching stopped before the remote finished',
      one_complete: 'The fetch is complete',
      partial: 'Some remotes were fetched, but these failed:',
      // Diagnosis::UnshallowRedundant (domain/errorscan.rs): --unshallow against a
      // repository that already has the full history (measured corpus wording); the
      // history is already complete, so there is nothing to fix.
      unshallow_redundant: 'This repository already has its full history, so there is nothing left to fetch deep',
    },
    frame: {
      // Transport-integrity refusals (core/src/api/frames.rs). Every one of these means "the
      // answer arrived incomplete", never "the repository is wrong" — so the copy names the
      // reply rather than the data, and never tells the user to check the repository. All the
      // framed lanes are idempotent pulls, which is why "try again" is an honest instruction
      // here and would not be on a write lane.
      checksum: 'A reply arrived damaged in transit and was discarded. Try again.',
      count: 'A reply was missing part of itself, so it was not used. Try again.',
      expired: 'This answer was too large to keep open any longer. Try again.',
      not_a_frame: 'A reply came back in a form this version cannot read. Update the app.',
      over_cap: 'A reply was larger than a single message may be. Try again.',
      truncated: 'A reply came back cut short. Try again.',
      version: 'A reply uses a newer message format than this version understands. Update the app.',
    },
    gitop: {
      idle: 'No operation in progress',
      merging: 'Merge in progress',
      rebasing: 'Rebase in progress',
      cherry_picking: 'Cherry-pick in progress',
      reverting: 'Revert in progress',
      conflict_blocked: 'Resolve the remaining conflicts first',
    },
    head: {
      // Diagnosis::DetachedHead (domain/errorscan.rs): the command had nothing to
      // do because HEAD points at a commit instead of a branch — a normal outcome
      // (DESIGN.md 2.10.1), so the line reads as a status naming the real reason,
      // not as a failure. The answer is picking a branch, not fixing an error.
      detached: 'No branch is checked out right now. Pick a branch to keep working on.',
      failed: 'Could not resolve HEAD',
    },
    // Multi-commit ordering pass (domain/history_order.rs, app/session.rs
    // `history_dispatch`, DESIGN.md 2.11.4 D54). Both refusals arrive *before* anything is
    // written, so neither may read as "partially applied", and both have to name the action
    // that helps: the cause is a walk ceiling or a vanished object, which the user cannot
    // see, while the symptom they would otherwise get is a conflict blaming their own work.
    history_order: {
      // E_HISTORY_ORDER_TOO_FAR: the topological walk between the extremes of the selection
      // hit its row ceiling. `context` carries the ceiling itself
      // (`ORDER_WALK_ROW_BUDGET`), so the number on screen is the number the code enforces
      // rather than a second copy that can drift. Applying them one at a time is the honest
      // alternative because that lane proves no order and so walks nothing.
      too_far:
        'These commits are further apart in history than the {{context}}-commit limit for one operation. Apply them a few at a time.',
      // E_HISTORY_ORDER_STALE_SELECTION: selected commits never appeared in the walk, which
      // is what a log list that outlived a fetch, a GC or a rebase in another window looks
      // like. `context` is the count, so the line says how many rather than leaving the
      // user to recount the selection.
      stale_selection:
        '{{context}} of the selected commits are no longer in this history. Refresh the log and choose again.',
    },
    // Host-key review (DESIGN.md 2.10.4 / 2.11, adapters/cli.rs `probe_host_key` /
    // `record_host_key`). The dialog's own labels live in `locales/hostkey.ts`; what is
    // here is only the failure family the engine can return instead of a probe.
    //
    // Two groups, and the copy keeps them apart because the user's next action differs.
    // The tool group says *we could not look* — ssh-keyscan/ssh-keygen missing or
    // unreadable, host unreachable — where the answer is to retry or fix the install. The
    // `line_*` group says *what we looked at was not a key*: those are refused before
    // anything is written to known_hosts (domain/hostkey.rs `validate_known_hosts_line`,
    // then the authoritative `ssh-keygen -l`), so nothing was appended and the copy must
    // not read as a damaged file. Both groups avoid naming a mechanism the user cannot
    // act on; the OS detail and the tool's own text are in `context`.
    hostkey: {
      alias_unresolved: 'The host name in this address comes from your SSH config and could not be resolved; check the alias in ~/.ssh/config',
      line_body: 'The key data in that entry is not readable as a key',
      line_control: 'That entry contains characters that cannot appear in known_hosts',
      line_fields: 'That entry does not have the parts a known_hosts entry needs',
      line_pattern: 'The host part of that entry cannot be used as written',
      line_shape: 'That entry is not a valid known_hosts key line, so nothing was written',
      line_type: 'That entry names a key type this SSH does not recognise',
      no_home: 'Your user folder could not be found, so known_hosts could not be located',
      not_ssh: 'This remote is no longer an SSH address, so there is no host key to confirm',
      // Same refusal reached from the Clone dialog, where there is no saved remote to have
      // "stopped being" SSH — the user typed an address that is not SSH (https, ssh:// with a
      // missing scheme turn, or an `insteadOf` rewrite that lands on http). Adapters/cli.rs
      // `probe_host_key_core` picks this key when the probe had no remote name to label with.
      not_ssh_url: 'This address is not an SSH address, so there is no host key to confirm',
      probe_failed: 'The host could not be reached to read the key it is offering',
      tool_output: 'The SSH key tools returned something that could not be read, so no fingerprint could be shown',
      tool_unavailable: 'The SSH key tools that come with git could not be started, so the host key could not be verified',
      write_failed: 'The host key could not be written to known_hosts',
    },
    identity: {
      email_invalid: 'Enter a valid email address',
      missing: 'Set user.name and user.email before committing',
      name_required: 'Enter an author name',
    },
    ignore: {
      // Gap ④ body editor. No sentence names a number: the cap is
      // WORKTREE_READ_LIMIT in Rust and the measured size rides in
      // ApiError.context, same rule as the blob/image blocks above.
      address: {
        // Parser refusal (domain/ignore.rs `parse_ignore_address` reached from
        // app/session.rs): the address never named one in-repo ignore file —
        // the global excludes file reports here by design.
        unsupported: 'That file is not an ignore file this application can edit.',
      },
      exclude: 'Add to .git/info/exclude',
      gitignore: 'Add to .gitignore',
      not_untracked: 'Only untracked files can be ignored',
      nothing_selected: 'Select at least one file to ignore',
      read: {
        too_large: 'This ignore file is too large to open for editing here.',
      },
      save: {
        stale: 'This ignore file changed on disk since it was opened. Reload it before saving.',
        too_large: 'This ignore file is too large to save from here.',
      },
    },
    // The image viewer's refusals (app/diff.rs `image_gate`, app/session.rs
    // `read_image_side` / `image_blob`). No sentence here names a number: the
    // caps are `MAX_IMAGE_PIXELS_PER_SIDE`, `MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE`
    // and `WORKTREE_READ_LIMIT` in Rust, and restating one of them in prose would
    // make this file a second source of truth that silently lies the day the cap
    // moves. The measured value and the cap ride in ApiError.context, and the
    // viewer prints them under the sentence — unlike the blob refusal, whose
    // details live in the failure dialog's expandable section, this card is the
    // whole surface, so it shows the line itself (ImageDiffView's `errorDetail`).
    // Kept as three groups on purpose: the two caps say "too much", the two
    // header/format verdicts say "not what a preview needs", and the last pair
    // says "nothing there to read" — a user who reads only the first word of the
    // sentence below already knows which of the three happened.
    image: {
      file_too_large: 'The file on disk is too large to read here.',
      file_unreadable: 'The file on disk could not be read.',
      malformed_header:
        'This image header claims dimensions that cannot be real, so nothing was decoded. The file may be incomplete.',
      missing_side: 'This file does not exist on that side of the comparison.',
      too_many_bytes: 'This image file is too large to preview here.',
      too_many_pixels: 'This image has more pixels than this preview can render.',
      unsupported_format: 'This image format has no preview.',
    },
    // The index-error family in adapters/git2.rs (`index_error`): a held lock is
    // error.index_lock, everything else lands here, and libgit2's own text is in
    // GitError.context.
    index: {
      failed: 'The staged list could not be read or saved. Check the details for the reason.',
    },
    init: {
      unavailable: 'Repository initialization is unavailable in this build',
    },
    job: {
      cancelled: 'The operation was cancelled',
      auto_fetch: 'Auto-fetch',
      clone: 'Clone',
      commit: 'Commit',
      fetch: 'Fetch',
      fetch_all: 'Fetch all remotes',
      // Router::fetch_unshallow, shown in the Task Center while a possibly large
      // download runs. Says what will happen rather than repeating the flag: a
      // row titled 「Unshallow」 explains nothing to the user who is watching it
      // stall, and this is the row they use to decide whether to press Stop.
      fetch_unshallow: 'Downloading the missing history',
      // The read-only integrity scan (Router::fsck). Noun phrase like its siblings:
      // the Task Center row is a running activity, and 「Check the repository for
      // damage」 is the recovery button's imperative label, not this.
      fsck: 'Repository check',
      op: 'Git operation',
      pull: 'Update (pull)',
      // Router::update_project — the Update Project dialog's job. Its own title
      // rather than 「Update (pull)」 because the row covers more than the pull:
      // parking the worktree, the fetch+integrate, restoring the worktree and
      // deleting the branches the cleanup selected. A user deciding whether to
      // press Stop needs the row to name the whole operation, since Stop before
      // the restore half is what leaves the stash behind.
      update: 'Update Project',
      push: 'Push',
      pushTag: 'Push tag',
      // Router::submodule_update. A verb phrase rather than 「Submodule update」 because
      // this row is the only sign of life during a clone of unbounded size, and the
      // user reading it is deciding whether to wait. 「Initialising」 is included in the
      // sentence even when every child was already initialised: the engine always sends
      // `--init` (a bare update is a silent no-op), so the row never claims a command it
      // did not run.
      submodule_update: 'Fetching submodule content',
      // Router::probe_host_key: the read-only keyscan that runs before a first
      // connection to an unknown SSH server. The Task Center row is the only
      // feedback while it waits on the network, so it names the question being
      // answered; the fingerprint decision itself belongs to the dialog.
      probe_host_key: 'Checking the server identity',
      // Router::lfs_run, one title per verb — the same reason `git lfs` itself has
      // three subcommands (DESIGN.md 2.10.4). The three sentences must not collapse
      // into one 「LFS transfer」 row, because the three differ in the one thing the
      // user is weighing while the row spins: a fetch moves bytes into `.git/lfs`
      // and touches no file they can see, a pull rewrites their working tree
      // through `filter.lfs.smudge`, and a push puts content on a shared remote
      // where other people will see it. That difference is also what makes Stop
      // safe or unsafe, which is the actual question the row is answering.
      // Each is a verb phrase in the progressive form like `submodule_update`
      // and `fetch_unshallow`: the row is a running activity, not a menu item.
      lfs_fetch: 'Downloading LFS objects',
      lfs_pull: 'Replacing LFS pointers in your files',
      lfs_push: 'Uploading LFS objects',
      // Job titles are what the Task Center shows while a job runs; the engine
      // passes the key verbatim, so every run_job title key needs a pair here.
      deleteRemoteBranch: 'Delete remote branch',
    },
    // The Git LFS lane (domain/lfs_fetch.rs). Three groups, and the grouping
    // matters because the three are shown in three different places:
    // * the availability/gate keys feed the capabilities row on the settings
    //   page and the degrade notice — DESIGN.md 状态表 「LFS 不可用」 row answers
    //   with 「以指针展示」, so every sentence here states the degrade rather
    //   than implying the repository is broken;
    // * `plan.*` explains why a transfer dialog looks the way it does;
    // * `entry.*` are one-line row labels inside that dialog, which is why they
    //   are noun phrases rather than sentences — the path is already on the row.
    // No key interpolates the oid or path it refers to: both travel as typed
    // DTO fields (`LfsFailureDto::remote_missing_object.oid`,
    // `…smudge_failed.path`), and an unfilled `{{token}}` renders literally,
    // which is worse than a value the renderer places where it belongs.
    lfs: {
      // The LFS lane was not attached to this session (`E_LFS_UNAVAILABLE`).
      // Same family as `worktree.unavailable` / `submodule.unavailable` — the
      // three lanes fail independently in the field, so the sentence names LFS
      // rather than saying "unavailable". It claims nothing about a list above,
      // though: unlike submodules and worktrees, whose *read* survives a
      // missing write lane, every LFS reading (probe, tracked set, object
      // cache) lives on this lane, so the panel has no table left to vouch for.
      unavailable: 'Git LFS features are unavailable in this window, because the component that runs Git LFS was not started.',
      // Capabilities probe: the honest "yes", so a green row can say what it means.
      available: 'Git LFS is available',
      // `git: 'lfs' is not a git command.` (rc 1). Naming the degrade is the
      // point: without LFS the files still check out, just as 130-byte pointers.
      binary_missing: 'Git LFS is not installed, so large files stay as pointers.',
      // Present but below the engine floor (domain::MIN_LFS_VERSION). Separate
      // from binary_missing because the fix is an upgrade, not an install.
      version_too_old: 'This version of Git LFS is too old to transfer objects. Update Git LFS and try again.',
      // `LfsAvailability::Unrecognised` / `BlockCause::VersionUnreadable`: the
      // binary answered but not as `git-lfs/x.y.z` (vendor wrapper, distro
      // shim), so the floor in domain::MIN_LFS_VERSION is unverifiable and
      // transfers stay refused. One sentence serves both the capabilities row
      // and the block notice because both are the same user-visible fact. The
      // raw line is deliberately not interpolated: it rides as
      // `LfsAvailabilityStateDto.unrecognised.raw` for the details panel, and an
      // unfilled `{{token}}` renders literally.
      version_unreadable: 'This Git LFS version could not be identified, so large files stay as pointers. Check your Git LFS installation.',
      // Measured: a fresh clone of an LFS repository answers every pull with
      // "Git LFS is not installed" *on stdout at rc 0*, and a fetch there
      // silently moves nothing. The sentence therefore says what is missing
      // (the per-repository setup) rather than reporting a failure.
      not_initialised: 'This repository is not set up for Git LFS, so its objects are not transferred. Run git lfs install to set it up.',
      // `BlockCause::StateUnknown`: `git lfs env` gave us nothing to read, so we
      // cannot say whether this repository is set up. Distinct from
      // not_initialised because the advice is not "run the setup" — the
      // repository may already be fine, and saying otherwise is the false
      // confession DESIGN 2.7 refuses. Still states the degrade, because
      // transfers are off either way.
      state_unknown: 'The Git LFS setup of this repository could not be read, so objects are not transferred. Files stay as pointers.',
      // `session::lfs_coverage` / `session::lfs_gauges` (`E_LFS_UNAVAILABLE` with a
      // `verb:count` context): the setup is fine, but the reader could not answer for
      // a file the user selected. Distinct from state_unknown because the thing that
      // could not be read is a file, not the repository's configuration — and the
      // actionable step is a refresh, not `git lfs install`. It also cannot reuse
      // plan.stale, which tells the user their list is wrong; here the list is right
      // and our read failed, and DESIGN 2.7 refuses a sentence that blames the user
      // for our own unread.
      paths_unreadable: 'The content of some selected files could not be read, so no objects were transferred. Refresh the status, confirm your selection, and start the transfer again.',
      // `Initialised::message_key` — the state itself, usable when nothing is
      // blocked (the capabilities row shows it even on a healthy repository).
      initialised: {
        yes: 'Git LFS is set up in this repository',
        no: 'Git LFS is not set up in this repository',
        unknown: 'Git LFS setup state could not be read',
      },
      // `LocalFilterState::message_key`: which of the four `filter.lfs.*` keys
      // the repository has. `partial` matters because a half-removed filter
      // decides silently what `git add` stores — the D88 footgun.
      filters: {
        absent: 'No Git LFS content filter is configured in this repository.',
        partial: 'The Git LFS content filter is only partly configured, so what this repository stores for a large file is unpredictable.',
        complete: 'The Git LFS content filter is configured.',
      },
      // `HookState::message_key`: what an install would meet in the hooks
      // directory. `foreign` is the case where install refuses and `--force`
      // would replace a file the user wrote.
      hooks: {
        owned: 'The Git LFS hooks are already installed here.',
        none: 'No hooks are installed in this repository.',
        foreign: 'This repository has hooks that Git LFS does not own, so setting it up would replace them.',
      },
      // `error: cannot spawn .git/hooks/post-checkout` — the hook exists but the
      // binary behind it could not start. Distinct advice from a plain missing
      // install, which is why it is not folded into binary_missing.
      hook_spawn_failed: 'The Git LFS checkout hook could not be started.',
      // The batch API named an object the remote does not have. Unrecoverable
      // from this side, so the sentence stops short of promising a retry.
      remote_missing_object: 'The server is missing a Git LFS object, so this file cannot be downloaded.',
      // Push side, and the one arm with a fix the user can actually run here.
      missing_local_object: 'A Git LFS object is missing from this machine, so it cannot be uploaded. Fetch it first.',
      // No object identity in the failure — the batch request itself failed.
      // Deliberately vague and honest: the offline probe could not reproduce a
      // real auth or TLS refusal, so this arm never claims to know which.
      transport: 'Git LFS could not reach the server.',
      // rc 128 and, measured, the file left *absent* — which the status listing
      // then shows as a deletion the user never made. The sentence heads that
      // misreading off.
      smudge_failed: 'Git LFS could not replace the file with its real content, so it may be missing from the working tree.',
      // Anything unclassified. The raw output goes to the details panel, so the
      // headline does not repeat a guess.
      unknown_failure: 'The Git LFS operation failed.',
      plan: {
        ready: 'Objects are ready to transfer',
        nothing_to_do: 'Everything in this selection is already here',
        // An explicit-but-empty path list is refused rather than widened to
        // "everything", so the sentence must not read like an error.
        empty_scope: 'No files are selected, so there is nothing to transfer.',
        no_eligible_paths: 'None of the selected files are stored with Git LFS.',
        // `PlanReason::UnaddressableScope`: measured on git-lfs/3.8.0 — a comma
        // in an `--include` value splits it into two patterns and `[`/`?`/`*` turn
        // it into a glob, and every mistake exits 0, so a mixed selection would
        // transfer the *other* files and report success (`--include=c,ma/plain.bin,b2.bin`
        // moved only b2.bin). The failure also runs the other way: a name holding
        // a glob character over-selects, `--include=lit?x.bin` moved the decoy
        // `lit2x.bin` too and still reported Complete. The engine names the
        // offending file because the rule is engine knowledge. The advice is
        // deliberately only "transfer everything": a wildcard or folder prefix was
        // measured partly to work and partly not (`only*` reached the file,
        // `c,ma*` and `br[k*` reached nothing, `lit?x.bin` reached a second file),
        // so suggesting one would send the user down a path that fails the same
        // quiet way. See `domain::lfs_fetch::include_addressable` for the captures.
        unaddressable_scope: 'Git LFS cannot select the file {{context}} by name, because its name contains one of these characters ( , [ ? * ). Git LFS reads them as a list separator or a wildcard, not as part of a file name. Nothing was transferred. Transferring all files works, but takes everything in the repository.',
        // `PlanReason::UnresolvedPushOids`: the only plan that could move the
        // bytes is `push --all`, which uploads every reachable object to a shared
        // remote — so the answer is a refusal, and it must not read like a crash.
        push_oids_unresolved: 'The Git LFS object behind one of the selected files is not known locally, so only an upload of the whole repository could send it. Nothing was uploaded.',
        // `E_LFS_STALE_PLAN`: the rows the plan was computed from no longer match
        // what the repository reports. Past tense with nothing having happened,
        // like the `spawn` group; naming the refresh as the next step matters
        // because on a push the refusal is what keeps the blast radius from
        // silently widening to files nobody selected (an LFS push counts an
        // unrecognised path as not LFS tracked).
        stale: 'The files this transfer was planned from no longer match what the repository reports, so nothing was transferred. Refresh the repository status, confirm your selection, and start the transfer again.',
      },
      // `SpawnError::message_key`: the request was refused before git ran, so
      // every sentence here is in the past tense with nothing having happened.
      spawn: {
        // Measured: `git lfs pull --dry-run` exits 127 (`unknown flag`). The
        // preview is built from readings instead, so this is a caller bug guard.
        no_dry_run: 'Git LFS has no preview for this operation, so nothing was run.',
        empty_oid_list: 'The upload named no objects to send, so nothing was uploaded.',
        // git-lfs resolves a missing positional as a *path*, which is how an
        // unvalidated remote name silently stops meaning a remote at all.
        missing_remote: 'The upload had no remote to send objects to, so nothing was uploaded.',
      },
      // `E_LFS_NO_REMOTE`. Deliberately not `push.no_destination`, whose sentence
      // is about the *branch*'s remote and is falsifiable from the branch panel:
      // here the branch may have a perfectly good upstream and only the object
      // store has no destination. Distinct from the `spawn.missing_remote` above,
      // which is a caller-side argv guard; this is a repository fact, so the
      // next step is the remote manager.
      push: {
        no_remote: 'This repository has no remote that Git LFS could push objects to, so nothing was uploaded. Add a remote first.',
      },
      // `install_local` in adapters/cli.rs: `git lfs install --local` refused.
      // Deliberately does not name a cause — the measured common one is git-lfs
      // refusing to replace a hook it does not own (the panel then offers
      // force), but an unwritable config fails here too, and guessing would be
      // a second, possibly wrong, explanation next to git-lfs's own words in
      // the details. Nor does it promise "nothing was changed": the command
      // writes the four filter keys before it looks at hooks, so a failure can
      // leave a partial configuration — which is exactly `LocalFilterState::Partial`,
      // and the panel re-reads the state rather than trusting this sentence.
      install: {
        failed: 'Git LFS could not be set up for this repository. See the details for what it reported.',
      },
      entry: {
        needs_transfer: 'Needs to be transferred',
        // The object is cached but the worktree copy may still need smudging —
        // which is why this is not worded as "already done".
        transfer_not_needed: 'Object already on this machine',
        content_present: 'Real content already in the working tree',
        not_lfs_tracked: 'Not stored with Git LFS',
        // Transfers must not touch these bytes (they look like a pointer but do
        // not parse as one), so the label says the file is left alone.
        malformed_pointer: 'Pointer file is malformed and will be left alone',
        missing_local_object: 'Object missing locally — upload would fail',
      },
    },
    log: {
      commit_not_found: 'The commit is no longer reachable',
      invalid_path: 'The path filter is not a valid repository path',
      invalid_regex: 'The filter is not a valid regular expression',
      no_start: 'Select a branch or commit to start the log from',
    },
    // The Windows long-path family (domain/errorscan.rs): git silently skips paths
    // past MAX_PATH unless core.longpaths is on. `warning` is the partial answer at
    // rc 0 — the listing is incomplete, which is why it is not Success — and
    // `blocked` is the refusal that stopped the command. Both carry the same fix
    // (the recovery offers core.longpaths), so the sentences stay separate from the
    // action they share.
    longpaths: {
      blocked: 'A path is longer than Windows allows, so Git could not process it. Enable long path support and try again.',
      warning: 'Git could not read every path because some are longer than Windows allows, so this listing may be incomplete. Enable long path support.',
    },
    merge: {
      failed: 'The merge failed',
      // Diagnosis::MergeStoppedOnConflict (domain/errorscan.rs): rc 1 with empty
      // stderr — git's way of saying the merge stopped on conflicts without printing
      // a line. The conflicts are a state to resolve, not a failed command, so the
      // sentence states the state and points at the banner.
      stopped_on_conflict: 'The merge stopped on conflicts that need resolving',
    },
    // domain/merge_pick.rs: cherry-pick and revert of a merge commit need `-m`,
    // and `-m` has no safe default (measured: `-m 1` and `-m 2` both exit 0 and
    // keep different halves of the merge), so the engine refuses instead of
    // picking for the user. No `{{context}}` here on purpose: these four fire
    // before any command runs, so the parent count belongs to the choice dialog
    // and the details panel rather than to a token the headline depends on —
    // an unfilled token renders literally, which is worse than a number the
    // user can read where the options actually are.
    merge_pick: {
      needs_choice: 'This commit is a merge, so it has more than one parent. Choose which parent to keep the changes against before applying it.',
      not_a_merge: 'This commit has a single parent, so there is no mainline to choose. Run it again without one.',
      mainline_out_of_range: 'The chosen mainline is not one of this commit\'s parents. The branch may have been merged again; choose again.',
      mainline_not_positive: 'The mainline is counted from 1, so it cannot be zero or negative. Choose a parent from the list.',
    },
    // Diagnosis::InvalidObject (domain/errorscan.rs): git could not resolve the
    // name to any object (measured "Not a valid object name"). Distinct from
    // error.not_found (an object that existed and is gone): here the name itself
    // never named a valid object, so the sentence asks for a fresh pick.
    object: {
      invalid: 'That name does not refer to a valid Git object. Pick the branch, tag or commit again.',
    },
    oplog: {
      io: 'Could not write the operation history',
      parse: 'The operation history is corrupted',
    },
    pull: {
      auth_failed: 'Authentication failed while updating',
      // DESIGN.md 2.10.4's two update rows, minted by `adapters/cli.rs::pull_refusal_copy`
      // from the same ladder states the checkout lane reports. The sentences are
      // deliberately *not* `checkout.block.*`: that pair says 「目标分支」/"the target
      // branch", and an update switches no branch, so the borrowed wording would
      // describe an operation the user never started at the moment they decide whether
      // to let the app touch their files. No interpolation of the blocked paths for the
      // same reason as `pathspec.no_match` below — the generic error line renders no
      // parameters, and the paths are in `ApiError.context` under 「显示详情」.
      blocked: {
        local_changes: 'Your uncommitted changes would be overwritten by the update',
        untracked: 'An untracked file here would be overwritten by the update',
      },
      conflicting_flags: 'These update options cannot be combined',
      failed: 'The update failed',
      flags_not_applicable: 'These options apply only to merge updates',
      invalid_options: 'The update options are invalid',
      no_current_branch: 'Detached HEAD has no branch to update',
    },
    // Diagnosis::PathspecNoMatch (domain/errorscan.rs): git found no path matching
    // the given pathspec (measured "did not match any files"). The rejected path is
    // in ApiError.context and the generic error path renders no interpolation, so
    // the sentence states the condition without quoting it.
    pathspec: {
      no_match: 'No file in the repository matches that path',
    },
    push: {
      auth_failed: 'Authentication failed while pushing',
      detached: 'Detached HEAD cannot be pushed',
      failed: 'The push failed',
      // Diagnosis::PushHookDeclined (domain/errorscan.rs): the server's own hook or
      // branch rule refused the push (measured "pre-receive hook declined"); the
      // server line rides in ApiError.context. No local retry changes this verdict,
      // which is why the sentence says where the rule lives.
      hook_declined: 'The remote refused the push because of a server-side rule on this branch',
      // Diagnosis::NoPushDestination (domain/errorscan.rs): the branch has no remote
      // to push to (measured "No configured push destination."). The recovery opens
      // the remote setup, so the sentence names the missing half rather than the
      // `git remote add` command git itself prints.
      no_destination: 'This branch has no remote repository to push to. Add a remote first.',
      no_head: 'There is no commit to push',
      // Diagnosis::PushRemoteCheckedOut (domain/errorscan.rs, measured
      // `(branch is currently checked out)`): "origin" is a plain folder that is
      // itself sitting on the branch being pushed, and its own
      // `receive.denyCurrentBranch` default refused. Never called a hook refusal
      // — the user would go ask an administrator about a rule that does not
      // exist. Names the cause in terms the user can check, and offers no
      // command: both real fixes (push another branch, point at a bare
      // repository) are decisions, not something a dialog may run for them.
      remote_checked_out: 'The repository you are pushing to has this branch checked out in its own working copy, so it will not accept the update. Push a different branch, or use a bare repository as the remote.',
      rejected: 'The push was rejected because the remote has newer commits',
      // Diagnosis::PushShallowRejected (domain/errorscan.rs, measured
      // `(shallow update not allowed)`). Phrased around what the clone is
      // missing rather than the protocol phrase, because a shallow clone is not
      // a word most users have ever typed: they cloned with a depth limit or
      // accepted one. The paired action says what will be downloaded.
      shallow_rejected: 'This is a shallow clone: part of its history was never downloaded, and the remote will not accept commits built on the missing part.',
      unsupported_combo: 'These push options cannot be combined',
    },
    // Diagnosis::RefLock (domain/errorscan.rs): git could not write a ref because a
    // *.lock file is in the way (measured "cannot lock ref 'HEAD'"). Distinct from
    // error.index_lock (the index) and worktree.locked (an intentional worktree
    // lock): a stale ref lock and a running sibling process look identical here —
    // git's own warning says so — so the sentence offers the one action that is
    // safe for either cause (no delete-the-lock button, see the Recovery docs).
    ref: {
      locked: 'Git could not update a ref because a lock file is in the way. Close the other Git process and try again.',
    },
    refname: {
      at_brace: 'A ref name cannot contain "@{"',
      component_lock: 'A ref name component cannot start with ".lock"',
      component_start_dot: 'A ref name component cannot start with "."',
      consecutive_slashes: 'A ref name cannot contain consecutive slashes',
      control_or_space: 'A ref name cannot contain spaces or control characters',
      double_dot: 'A ref name cannot contain ".."',
      empty: 'A ref name cannot be empty',
      forbidden_char: 'The name contains a character that is not allowed in refs',
      invalid: 'Enter a valid Git ref name',
      leading_dash: 'A ref name cannot start with "-"',
      leading_dot: 'A ref name cannot start with "."',
      lone_at: 'A ref name cannot be just "@"',
      trailing_dot: 'A ref name cannot end with "."',
      trailing_slash: 'A ref name cannot end with "/"',
    },
    remote: {
      empty_url: 'Enter a remote URL',
      invalid_name: 'Enter a valid remote name',
      invalid_url: 'Enter a valid remote URL or path',
      name: 'Enter a remote name',
      not_found: 'No remote with that name exists in this repository',
    },
    // One key per operation covers its whole family (rebase start / --continue /
    // --abort all route through succeed_or_conflict, and the conflicts are reported as
    // conflicts rather than as a failure), so the sentence stays true for every arm and
    // points at the recovery the user actually has.
    rebase: {
      failed: 'The rebase stopped before it finished. Resolve or abort it and try again.',
      // `RebasePause::label_key` (domain/rebase.rs): one sentence per pause arm, owned by
      // the engine for the same reason `UndoKind::label_key` is — deciding which arm a
      // pause is took marker measurements (`.tmp/r77ground.py`, `.tmp/r77arms`), and a UI
      // that re-derived the wording would need those measurements too and would drift into
      // describing the wrong state. State labels, not instructions, matching the `gitop.*`
      // rows: the banner's buttons are the instruction, and `rebase.conflictNote` is the
      // dialog's. The edit row names the state only; the hazard belongs to the confirmation
      // that asks before Skip runs, where the user can still say no.
      pause: {
        // `.git/rebase-apply` exists. That backend names no commit at all, which is exactly
        // what the user notices when every other pause surface names one — so the sentence
        // says what is happening rather than leaving the gap unexplained.
        applying: 'The rebase is applying its patches one at a time.',
        // `stopped-sha` with nothing unmerged and no `amend`: the sequencer stopped and is
        // simply waiting — measured, the common way to reach it is having staged the last
        // resolution without continuing yet.
        awaiting: 'The rebase is paused at this commit, waiting to continue.',
        conflicts: 'The rebase is paused on conflicts.',
        // The one arm the destructive-action guard keys on: `amend` is written by an `edit`
        // stop and by nothing else (0 hits in 85,910 in-flight samples), so this sentence is
        // the only pause wording that may claim the user is editing.
        editing: 'The rebase is paused so you can amend this commit.',
      },
      // Diagnosis::RebaseStoppedOnConflict (domain/errorscan.rs): kept apart from
      // merge.stopped_on_conflict because a rebase stop needs the continue-the-
      // rebase instruction, not commit-the-merge prose; the measured marker is
      // "could not apply <sha>" with the CONFLICT lines on stdout.
      stopped_on_conflict: 'The rebase stopped because a commit hit conflicts. Resolve them to continue.',
      // The skip/abort refusal (`app/session.rs::rebase_step_allows_unrelated_work`).
      // A backstop, not the normal path: the banner and the Merge-Conflicts menu name the
      // at-risk files and ask first, then send the acknowledgement, so this sentence is
      // what a keyboard shortcut, a palette entry or the JSON command surface gets instead
      // of the measured success-at-rc-0 (`.tmp/r85-skipfacts.log` S3/S5/S6,
      // `.tmp/r84-guardfacts.log` B1/B2). `{{context}}` is the count of rows the guard
      // counted — the one quantity it can honestly state, because it refuses before the
      // write and never names paths itself (paths belong to the confirmation, which reads
      // the same rows from the snapshot). Each sentence ends on the way out, not on the
      // loss: the user needs to know what to do with those changes, and the two lanes
      // that do ask are named so the refusal is not a dead end (`branch.not_merged` is
      // the round-85 lesson about copy that only refuses).
      skip_drops_unrelated_work:
        'Skipping this commit throws away {{context}} of your uncommitted changes that are not conflict resolutions, and git prints success while it does it. Nothing restores them. Finish or stash those changes first, or use Skip in the banner, which names them and asks first.',
      abort_drops_unrelated_work:
        'Aborting this rebase throws away {{context}} of your uncommitted changes that are not conflict resolutions, and git prints success while it does it. Nothing restores them. Finish or stash those changes first, or use Abort in the banner, which names them and asks first.',
    },
    // Recovery::action_key (domain/errorscan.rs): one label per button the failure
    // dialog can offer, plus `recovery.none` — the honest line the dialog shows in
    // place of a button when no safe automatic action exists (the lock arms refuse
    // to delete a lock git warns another process may hold, so the action-free line
    // is the contract, not a missing label). Imperative and short: these render as
    // dialog buttons.
    recovery: {
      // The line the engine reports once a config repair has been written and read
      // back (`ConfigRepair::message_key`, domain/repair.rs). Past tense and no
      // command in it: the repair is done, and the retry that follows is the next
      // step the dialog takes, not something this sentence should promise.
      applied: {
        // `core.longpaths`, written to this repository's own config — which is why
        // the sentence names 「this repository」 rather than 「Git」.
        longpaths: 'Long path support is now enabled for this repository',
        // The `safe.directory` entry: the user's answer to git's ownership refusal,
        // phrased as Git's new state rather than as a file edit under their home.
        trusted: 'Git now trusts this repository',
      },
      // Recovery::CloneFromOrigin — the second half of the design's
      // 「运行 fsck · 重新克隆」 pair (2.10.4). The label says *fresh copy* and never
      // 「repair」: cloning writes a new directory and leaves the damaged one in place,
      // so promising to fix the repository the user is looking at would be false. The
      // damaged path and the manual-steps reminder live in the dialog body
      // (`failure.scanDamagedCanReclone`), which is also where the missing `origin`
      // fallback is explained — a button label cannot carry either.
      clone_from_origin: 'Clone a fresh copy from the remote',
      // The verdict of one integrity scan (`FsckVerdict::message_key`,
      // domain/repair.rs). The scan is read-only, so no sentence here offers a fix:
      // the dialog pairs each with the manual steps, and only `corrupt` is a call
      // to act.
      //
      // Explicitly not damage: unreachable objects are what a commit, a reset or a
      // garbage-collection cycle leaves behind, so calling them damage would send
      // users to repair a healthy repository. `unclassified` is the honest fourth
      // answer (same posture as `recovery.none`): the check ran and its output
      // matched no measured marker, so the raw report is the content and claiming
      // healthy would be a guess.
      fsck: {
        clean: 'The repository check found no damage',
        corrupt: 'Git cannot read some of this repository’s objects, so its history may be incomplete',
        unclassified: 'The repository check finished with an answer this program cannot interpret',
        unreachable: 'Some objects are no longer reachable from any branch, which is normal and needs no repair',
      },
      // The dialog separately confirms this one and names every path first
      // (Recovery::is_destructive), so the label states the deletion outright
      // rather than softening it into a plain retry.
      discard_untracked_and_retry: 'Delete untracked files and retry',
      // Recovery::FetchUnshallow. Verb-first, because this is the one recovery
      // that downloads an unbounded amount of history: nothing is destroyed, so
      // there is no confirmation dialog to explain the cost, and the label has
      // to carry it instead. The task-center row it opens is cancellable.
      fetch_unshallow: 'Download the missing history',
      install_lfs: 'Install Git LFS',
      none: 'There is no safe automatic fix for this failure',
      open_conflict_resolution: 'Resolve conflicts',
      // The notice this opens owns both verbs — continue and abort — so the label
      // describes navigating there, not either fix.
      open_operation_status: 'Open operation status',
      open_remote_setup: 'Manage remotes',
      // Recovery::OpenSigningSettings. Names the page rather than a fix, because the
      // page is what the button opens: the signing program, key and format are all
      // values only the user can pick, so promising "Fix signing" would be a promise
      // this program cannot keep (and 「本次不签名」 lives on the commit panel, which is
      // the only surface that still holds the unsent commit).
      open_signing_settings: 'Open signing settings',
      pull_then_retry: 'Pull, then push again',
      // Recovery::RetrySameCommand — the one transient cause in the taxonomy
      // (a full disk, fixed outside git), so re-running the exact command is the
      // honest label.
      retry_same_command: 'Try again',
      retry_with_auth: 'Retry with new credentials',
      // Opens the fingerprint dialog; comparing the fingerprint is the action,
      // and the changed-key case must never auto-accept.
      review_host_key: 'Review the host key',
      // Recovery::RunFsck is read-only by definition — the safe half of the
      // design's 「运行 fsck · 重新克隆」 pair, so the label says check, not repair.
      run_fsck: 'Check the repository for damage',
      set_config_and_retry: 'Apply the suggested setting and retry',
      set_identity: 'Set up identity',
      stash_then_retry: 'Stash changes and retry',
      trust_repository: 'Trust this repository',
    },
    // E_REPAIR_UNAVAILABLE (ports/mod.rs): the repository's operations lane cannot
    // perform a config repair or an integrity scan. Kept separate from
    // `config.failed` and `config.repair_refused` because neither is true here — no
    // read failed and nothing was refused — and the user needs to know the button
    // they pressed cannot work here rather than that it did not.
    repair: {
      unavailable: 'This program cannot check or repair this repository, because its Git operations are provided by a component without those capabilities',
    },
    repo: {
      unborn: 'The repository has no commits yet',
      // E_REPO_AUDIT_UNAVAILABLE (app/session.rs `ensure_trusted`). Kept apart from
      // `repo.restricted` because the two refusals send the user in opposite
      // directions: 「仓库受限」 + 「信任此仓库」 says the repository was found
      // dangerous and one click fixes it, while an audit that could not be read has
      // nothing wrong with the repository — claiming otherwise sends the user to fix a
      // config key that does not exist. Shaped like `repair.unavailable`: inability
      // plus cause, no accusation, and no promise that trusting anything helps.
      audit_unavailable: 'This program could not check this repository for executable Git configuration, so it did not run this operation',
    },
    reset: {
      // No atomicity is claimed: a hard reset checks out the tree and then rewrites the
      // index, so a mid-way failure can leave the worktree moved. Refresh is the honest
      // instruction, and the snapshot refresh that follows a fault repaints the rows.
      failed: 'The reset did not complete. Refresh to see the current state.',
      // The hard-reset refusal (`app/session.rs::hard_reset_allows_dirty_work`). Same
      // backstop-not-normal-path posture as `rebase.skip_drops_unrelated_work`: the
      // commit-list and reflog dialogs name the at-risk files and ask first, then send
      // the acknowledgement, so this sentence is what a keyboard shortcut, a palette
      // entry or the JSON command surface gets instead of the measured success-at-rc-0
      // (`.tmp/r93-resetguard/probe.log` A2/A3/A9: an unstaged edit reverted, a staged
      // new file gone with no ref naming its blob, a merge abandoned — git prints only
      // `HEAD is now at …`). `{{context}}` is the guard's row count; paths belong to
      // the confirmation. Ends on the way out, per the round-85 lesson.
      // 更正（第 90 轮）：「a keyboard shortcut, a palette entry」是设想而非现状 —
      // 命令面板与快捷键注册表对盘都没有 reset 车道（`commandRegistry.ts` 只有
      // `reset-layout`，`shortcuts.ts` 只有 `zoom-reset`），且两个对话框在 onOk 里
      // 恒带 `ack: true`，守卫只拒未确认的请求，所以 UI 车道拿不到这句。真正可达
      // 的出口是 JSON 命令面（外部调用方以 `ack: false` 派发）与对话框在确认与派发
      // 之间状态漂移的窗口。这句仍然值得存在：它同时是 JSON 车道唯一的句子；渲染
      // 它的通用错误 toast 自同轮起传入 `{{context}}`（`lib/repoOps.ts::messageParamsOf`）。
      hard_drops_work:
        'A hard reset here throws away {{context}} of your uncommitted tracked changes, and git reports success while it does it. Nothing restores them. Stash or commit those changes first, or run the reset from the commit list or the reflog, which names them and asks first.',
    },
    // 「取得此版本」 refusals (domain/restore.rs). Every one of these is the engine refusing
    // a write *before* it starts, which is why each sentence says what would have happened
    // rather than only that the click failed: the user is looking at a file list they just
    // selected, and the useful information is which assumption about that list was wrong.
    restore: {
      // E_RESTORE_EMPTY_SCOPE (adapters/git2.rs) and RestoreDecision::EmptySelection.
      // The dialog already disables the action with nothing selected, so this is the
      // fallback for a state the UI did not produce (a stale selection after a refresh).
      // It says what to do rather than reporting a failure, because nothing went wrong.
      nothing_selected: 'Select at least one file to take from this commit',
      // TreeEntry::Absent. The selection came from the file history, so "not in this
      // commit" is surprising and has to be stated as the reason, not as an error.
      missing_in_commit: 'This commit does not contain that file',
      // TreeEntry::Folder | Submodule, deliberately one sentence for both (see
      // TreeEntry::message_key). Naming the folder case explicitly matters: a directory
      // restore is what a subtree rewrite would have looked like, and that is the one
      // outcome the engine refuses on the user's behalf.
      not_a_file: 'That name is a folder or a submodule in this commit, not a file with a single version to take',
      // RestoreRefusal::Unmerged. The file is mid-conflict; restoring it discards the
      // resolution while the conflict banner still says it is being merged.
      blocked_unmerged: 'This file still has an unresolved conflict. Restoring it would discard your resolution.',
      // RestoreRefusal::UntrackedCollision. `restore` overwrites an untracked file silently
      // (a branch checkout would refuse), and nothing in git keeps a copy of it.
      blocked_untracked: 'A file here is not tracked by Git, so restoring would overwrite it with nothing to undo it.',
      // RestoreRefusal::OccupiedDirectory. Measured (probe37 Q1/Q2): git exits 0 and
      // removes the untracked file that sits at a parent directory name. The sentence
      // names "a file where a folder should be" because that is what the user sees in the
      // file manager, and it promises nothing recoverable — the file was never in the
      // object store, so there is no copy to point them at.
      blocked_occupied_directory: 'A file is standing where a folder of this name should be. Restoring would delete that file.',
      // E_RESTORE_INCOMPLETE (adapters/git2.rs). Two sentences this message is forbidden
      // to say: "nothing was written" (probe35 P1 measured neighbours already rewritten)
      // and anything that reads like an undo (this lane moves no refs, so 2.9.4's undo
      // has nothing to restore). It states the partial state and points at a refresh.
      incomplete: 'The restore did not complete, and some of the files may already have been replaced. This cannot be undone — refresh to see the current state.',
    },
    reword: {
      failed: 'The commit message could not be changed',
    },
    rollback: {
      conflicts_blocked: 'Resolve conflicts before rolling back',
      nothing_selected: 'Select at least one file to roll back',
    },
    // Diagnosis::UnknownRevision (domain/errorscan.rs): git could not read the name
    // as a revision (measured "unknown revision or path not in the working tree").
    // Separate from compare.unknown_revision: that one fails a comparison up front,
    // this is git's own refusal after the command ran.
    revision: {
      unknown: 'Git could not find that revision or path in this repository',
    },
    revert: {
      // Subset revert (2.11.4 `:536`): the code stays E_PATHSPEC_NO_MATCH because the
      // condition is the same one — a pathspec that matched nothing in the target — but
      // the sentence must not be `pathspec.no_match`, which says "no file in the
      // repository matches that path". Here the files exist; the *commit* never touched
      // them, and telling the user their path is wrong would send them to fix a path
      // that is not broken.
      no_file_changes: 'That commit does not change any of the selected files',
      // E_INVALID_ARGS from the application layer (app/session.rs `revert`): the log menu
      // never produces this, so it is a caller that asked for two incompatible things.
      // Kept as copy rather than a raw key because a script or a future surface can send
      // it, and the sentence says which option to drop instead of naming the internal
      // parameter pair.
      no_commit_with_paths:
        'A file-by-file revert always leaves its changes staged. Unset the file selection to revert without committing.',
      // E_MERGE_PICK_REFUSED from the application layer (app/session.rs `revert`). The
      // file-by-file lane diffs against the first parent and nothing else (domain/revert.rs
      // pins --first-parent), so a chosen mainline there would be answered in the dialog and
      // then ignored. The sentence names what the mechanism actually is — not "invalid
      // arguments" — because the user's parent choice was a reasonable thing to make.
      mainline_with_paths:
        'A file-by-file revert always compares against the commit\'s first parent. Clear the file selection to choose a different parent.',

      // succeed_or_conflict reports a conflicted revert as a conflict, so this arm is a
      // refusal that is not one (an unborn HEAD, a corrupt sequencer state).
      failed: 'The commit could not be reverted',
      // Diagnosis::RevertStoppedOnConflict (domain/errorscan.rs): its own arm
      // because git's revert opener is its own sentence (measured "could not
      // revert <sha>" with the CONFLICT lines on stdout), and the sequencer a
      // revert stop needs is revert --continue/--skip/--abort — printing the
      // rebase instruction over it would be wrong, same reasoning as
      // rebase.stopped_on_conflict versus merge.stopped_on_conflict.
      stopped_on_conflict: 'The revert stopped because a commit hit conflicts. Resolve them to continue.',

      // --- 按变更块还原（domain/hunk_revert.rs）--------------------------------
      // The four sentences below deliberately do NOT reuse `unstage.rename`,
      // `unstage.gitlink`, `unstage.new_file` and `unstage.binary`. Their diagnoses
      // are identical, but each ends in "…the whole file instead", which on a row
      // labelled 「Revert Hunk」 sends the user to a different command — and
      // `unstage.rename` would tell someone who clicked Revert to go Unstage a file
      // they never said was staged, and `stage.whitespace_display_mismatch` closes
      // with "nothing was changed in the staging area", which is simply false for a
      // worktree write. The rule is the one written on `stage.binary`: when the
      // sentence differs, the key must differ. Each new sentence therefore names only
      // an exit that certainly exists at this grain (the external editor, a whole-file
      // rollback) or names none, per D32.
      // RevertRefusal::Rename. A rename pairs two paths, and the `-` lines the panel
      // shows came from the old one, so rebuilding HEAD's lines under this name
      // cannot keep the pairing coherent. Only the editor is offered: a rollback of a
      // renamed row replaces content under one of the two names, which is exactly the
      // half-pairing this refusal exists to avoid, so promising it would repeat the
      // mistake in a bigger font (D32).
      rename:
        'This file was renamed, so the lines this Diff removes belong to its old name and cannot be put back one change block at a time. Edit these lines yourself.',
      // RevertRefusal::Gitlink. Diagnosis only: a submodule records an OID, so there
      // are no lines at this path at any grain, and the panel draws no hunks here.
      // Naming a file-level exit would promise an operation this pane cannot start.
      gitlink:
        'This path is a submodule, which records a commit rather than file lines, so there are no change blocks here to revert.',
      // RevertRefusal::NewFile. No HEAD side, so no hunk has a `-` half at all.
      new_file:
        'This file has no committed version yet, so none of its lines came from somewhere to revert back to. Edit away the lines you want gone.',
      // RevertRefusal::NonText — same sniff as the staging lanes (NUL in the first
      // 8000 bytes / oversized), stated without their "…the whole file instead"
      // ending because the whole-file exits at this row are Rollback, not Unstage.
      binary: 'This file is binary or too large to compare line by line, so there are no change blocks here to revert.',
      // RevertRefusal::WorktreeMissing. Not `unstage.*` or a "file not found":
      // the file is *supposed* to be missing, and what the click cannot do is
      // rebuild lines onto a base that is not there. The sentence names the command
      // that can bring it back — Rollback, not a vague "revert the whole file",
      // because in this app "Revert" is the commit-level command (context.revert)
      // and would point at the wrong thing.
      worktree_missing:
        'This file is deleted on disk, so there are no lines here to revert. Roll back the file to bring it back.',
      // RevertRefusal::LossyEncoding. The module refuses rather than approximates
      // (a `\r` would restripe every line; lossy UTF-8 would rewrite bytes with
      // U+FFFD), so the copy must not promise a retry. It says which two repairs
      // exist — both keep the other bytes intact, which is the whole point. The
      // whole-file one is named Rollback rather than "revert the whole file": rolling
      // back replaces bytes without a line model, which is exactly why it can do what
      // this lane cannot, and "revert" is this app's commit-level word.
      lossy_bytes:
        'This file has line endings or bytes that a line-by-line write cannot restore exactly, so the change block was left alone. Roll the whole file back — that discards its other changes too — or edit these lines yourself.',
      // RevertRefusal::WhitespaceDisplayMismatch. `stage.whitespace_display_mismatch`
      // says the same thing about the partition but closes with "nothing was changed
      // in the staging area" — this lane writes the worktree, so that claim about the
      // aftermath is false here even though the diagnosis is identical. The repair is
      // worded as a verb, not a menu name, for the reason stage.ts gives: the option's
      // label already has two authoritative sources.
      whitespace_display_mismatch:
        'Ignoring whitespace hides part of the changes in this file, so the change blocks on screen are not the blocks this write would use, and the file was left untouched. Turn off whitespace ignoring and select again.',
      // HunkRevertDecision::EmptySelection. The row is disabled in this state, so
      // reaching the sentence means the selection was lost under the request
      // (a shortcut path). The wording is an instruction, never a scold, and it
      // must not read as "nothing to revert": the file does have changes.
      empty_selection: 'No change block is selected. Select the lines to revert first.',
      // HunkRevertDecision::Stale — the clicked hunk index is outside the recomputed
      // diff. Not `stage.stale_selection`: that sentence blames the staging area,
      // while this lane recomputes HEAD-vs-worktree and never reads the index, so the
      // side that moved may be HEAD (a commit or a pull while the panel was open).
      stale_hunk:
        'The change blocks in this file no longer match the ones on screen, so nothing was reverted. Refresh the Diff, then revert again.',
      // HunkRevertDecision::StaleView — the worktree moved since the panel diffed
      // it. Distinct from `stage.stale_selection`, which counts *selected commits*
      // that left the history: here the same hunk index addresses different text,
      // so the repair is a refresh, not a re-selection.
      stale_view: 'The file changed on disk after this Diff was computed. Refresh the Diff, then revert again.',
      // HunkRevertDecision::ChangedNothing. Defensive, and deliberately not
      // reported as a success: a green toast for a write that changed no bytes
      // would teach the user that the row works on hunks it does not.
      changed_nothing: 'Reverting this change block would leave the file exactly as it is now.',
    },
    session: {
      path_not_changed: 'The file did not change on disk',
    },
    settings: {
      future_schema: 'The settings file was written by a newer version and cannot be read',
      io: 'The settings file could not be read or written',
      parse: 'The settings file is not valid JSON',
      // Settings::issues() reports a value outside the range its control enforces
      // (settings.rs). No range is quoted: the bounds are Rust constants
      // (ZOOM_*, CONTEXT_LINES_*) and the generic error path renders no interpolation
      // variables, so the sentence points at the control that shows them.
      context_range: 'That context size is outside the range the diff settings allow.',
      zoom_range: 'That zoom level is outside the range the appearance settings allow.',
      // Labels for the privacy panel (DESIGN.md 2.13.1 隐私): the directory
      // names come from the backend so the panel and the writers cannot
      // disagree about which folder is which.
      config_dir: 'Settings and operation log',
      logs_dir: 'Application logs',
      cache_dir: 'Cache',
      // `settings_open_dir` / `settings_open_log` touch *folders*, so they must
      // not answer with `settings.io` ("The settings file could not be read or
      // written"): the user asked to look at a directory, and a sentence about a
      // file they never mentioned sends them looking for a broken settings file.
      dir_unwritable: 'This folder could not be created, so it cannot be opened.',
      // The file manager itself refused to start. Separate from
      // `tools.launch_failed` for the reason above: no user-configured command
      // is involved, and naming one would send the user to the tools settings
      // page to fix something that is not configured there.
      launch_failed: 'The file manager could not be opened',
      // `read_settings_document` refuses a document above
      // SETTINGS_DOCUMENT_MAX_BYTES before allocating it, and the refusal has to read
      // as a fact about the file's size rather than as corruption: the file is
      // intact, this build just will not read a document that large. `{{context}}` is
      // the engine's `<actual> > <limit>` pair, both formatted by
      // `format_document_size`, so neither number is written here.
      //
      // The sentence stops at the fact and the guarantee and names no action, because
      // both of its readers already show the actions as controls: the banner
      // (`components/shell/SettingsDocumentBanner`) and the settings dialog's error
      // line, whose footer carries 导入 / 恢复默认. Spelling them out in prose would
      // put two different lists of what to do on one screen.
      over_cap: 'The settings file is larger than this version reads ({{context}}). Your file has not been changed.',
    },
    // The staging lane (stage, unstage and the index write that follows both) shares
    // this key; a refused index write leaves the index untouched, which is what the
    // sentence promises.
    stage: {
      failed: 'The staged set could not be changed. Nothing was staged.',
    },
    // 3-way staging (2.9.2, `session.rs three_way_read` / `three_way_stage`). The
    // five `unavailable` arms are one vocabulary for two deliveries on purpose: the
    // read lane paints them as a banner over the panes and the write lane raises them
    // as an error, and "this file is binary" must not need two sentences that can
    // drift apart (see `three_way_unavailable_key`). Like the `unstage` family above,
    // every sentence names the shape the file has *and* the action that does work,
    // because this view never degrades into the whole-file stage on its own.
    // No sentence quotes a size: the caps are Rust constants (LARGE_FILE_BYTES,
    // MAX_MYERS_LINES, MAX_MYERS_EDIT_DISTANCE), the generic error path interpolates
    // nothing, and a number here would be a second source of truth that lies the day
    // the guard is retuned.
    staging: {
      threeway: {
        // A submodule is a commit pointer, so all three sides read no bytes and no
        // line exists to hand from one version to the next.
        gitlink:
          'This path is a submodule, which records a commit rather than file content. Stage the whole submodule instead.',
        // Refused before the aligner runs, so it is the pane banner most often seen.
        binary: 'This file is binary, so it has no lines to hand from one version to the next. Stage the whole file instead.',
        // Over the size a text surface renders (2.9.2 refuses rather than degrade:
        // this view has no coarse side-by-side fallback to fall back to).
        oversized:
          'This file is too large to show version by version. Inspect it in the diff viewer, or stage the whole file.',
        // No HEAD means the left pane has nothing to show, not merely that nothing is
        // staged — "there is nothing staged" would be wrong and would invite a retry.
        no_head:
          'This repository has no commits yet, so there is no repository version to compare against. Stage the whole file instead.',
        // The conflict editor owns this file: its three stages are a different triple
        // (ours/base/theirs) and the same left-to-right reading would be a lie
        // (DESIGN.md 2.10 vs 2.9.2 are mirror images of each other).
        unmerged: 'This file still has conflicts to resolve, so its versions are not settled yet. Resolve the conflicts first.',
        // The aligner's own guard: the file is text and under the size cap, but the
        // two edits are too far apart to line up honestly (2.9.2 refuses instead of
        // shipping an alignment it cannot vouch for).
        too_large:
          'These versions differ by too many lines to line up reliably, so nothing was staged. Stage the whole file instead.',
        // The index or the working tree moved between reading the panes and writing
        // them; the choices on screen no longer describe a partition of this file.
        stale:
          'This file changed since the versions were read, so the choices on screen no longer match it. Nothing was staged — refresh the comparison and choose again.',
      },
    },
    stash: {
      empty_scope: 'None of the selected files has local changes, so nothing would be stashed',
      failed: 'The stash operation failed',
      // The state machine's detail (a `gitop.*` label) lives in ApiError.context and the
      // generic error path renders no interpolation, so the sentence names every paused
      // operation instead of the current one.
      in_progress: 'Finish or abort the merge, rebase, cherry-pick or revert in progress before stashing',
      invalid_selector: 'Enter a stash entry such as stash@{0}',
      // Both flags are user-chosen, so the sentence says which two collide rather than
      // blaming one of them.
      keep_index_conflict: 'Keep the staged changes cannot be combined with stashing selected files',
      not_found: 'The stash entry no longer exists',
      // Separate from the stash pane's `stash.empty` ("No stash entries"): that label
      // describes an empty list, this one says the push found nothing to capture.
      nothing_to_stash: 'There are no local changes to stash',
      // The 「改名」 exit's three refusals (app/session.rs `stash_rename_and_apply`,
      // adapters/git2.rs `rename_worktree_paths`). All mean nothing moved and the
      // entry is still in the list, so all three lead with what did *not*
      // happen; which file resisted is in ApiError.context and the generic error
      // path renders no interpolation, so none of them names a path or a count.
      // `rename_conflict` is the stale plan — a blocker moved, a destination got
      // taken, or a source turned out to be tracked — whose fix is the refreshed
      // list the shell shows; `rename_failed` is the OS refusing, whose fix is
      // outside the repository, which is why it names the two causes the user can
      // actually act on.
      rename_conflict: 'The files in the way changed before they could be renamed, so nothing was renamed and the stash entry is still in the list',
      rename_failed: 'The files could not be renamed, so the stash entry was not applied. A program may be holding one of them open, or it is read-only.',
      // The third 「改名」 refusal: not a stale plan and not the OS refusing, but the
      // folder running out of names (every `x.ai-git-conflict` sibling and its
      // numbered fallbacks already exists). It leads with "nothing was renamed" like
      // its two siblings because that is the fact the user needs first, and it names
      // the one fix that is outside the repository. The blocked paths themselves ride
      // `ApiError.context` — a path list, so untranslated and rendered by the generic
      // error lane, which prints no interpolation.
      rename_no_room: 'None of the files in the way could be renamed: every available name is already taken. Delete or rename one of them in your folder, then try again.',
      // A restore that applied its tracked half and then refused its untracked half
      // (adapters/git2.rs `stash_apply`, classified by domain/stash.rs
      // `classify_restore_refusal`). Three keys for the three obstacle shapes, for the
      // reason `domain/stash.rs::restore_partial_message_key` gives: the actionable half
      // of the sentence names what to move, and only the file shape can name the
      // entry's own files.
      //
      // Every one of them states a two-step remedy, and that is measured, not caution:
      // `.tmp/r82b-mixed.log` H2 shows that clearing the obstacle and simply retrying
      // fails again ("Your local changes to the following files would be overwritten by
      // merge"), and `.tmp/r82c-remedy.log` L/M/N/O shows commit-only, re-stash-only,
      // discard-only and `apply` instead of `pop` all still refused — while
      // `.tmp/r82d-sequence.log` S and R measure commit-then-move and discard-then-move
      // exiting 0 with both halves restored and the entry dropped. Commit is offered
      // before undo because it is the non-destructive of the two, and the sentence says
      // plainly why the retry alone is not enough, because the user has just watched a
      // retry fail.
      //
      // No interpolation: the obstacle paths ride `ApiError.context` and the generic
      // error lane prints that verbatim (the `rename_no_room` posture above).
      restore_partial_file: 'The entry is still in your stash list. Its changes to tracked files were applied, but its untracked file could not be restored because that name is already taken in your folder. To finish, either commit or undo the changes that were just applied and move the file in the way aside, then apply the entry again — trying again on its own fails, because the changes that just landed are now in the way too.',
      restore_partial_dir: 'The entry is still in your stash list. Its changes to tracked files were applied, but its untracked files could not be restored because a file is standing where a folder has to be created. To finish, either commit or undo the changes that were just applied and move that file aside, then apply the entry again — trying again on its own fails, because the changes that just landed are now in the way too.',
      restore_partial_unnamed: 'The entry is still in your stash list, and part of it was applied, but the rest could not be restored and git did not say what is in the way. Look through the changes that were just applied, make room for whatever the entry still wants to write, then apply the entry again.',
    },
    // `worktree_has_changes` is a pure read used as a guard before destructive work
    // (checkout, clean); the guard failing must not read as "nothing to do".
    status: {
      failed: 'The working tree could not be checked for changes',
    },
    // `.gitmodules` is named in every sentence: it is the file the user can open and
    // fix, and the parser's line number is in ApiError.context rather than in the
    // sentence, because the generic error path renders no interpolation variables.
    submodule: {
      parse_key_without_section: 'The .gitmodules file has a setting above its first [submodule] section',
      parse_unterminated_section: 'The .gitmodules file has a section header with no closing "]"',
      parse_unterminated_quote: 'The .gitmodules file has a quoted value with no closing quote',
      parse_invalid_key: 'The .gitmodules file has a value with no setting name before the "="',
      parse_invalid_escape: 'The .gitmodules file uses a backslash escape that Git config does not allow',
      parse_missing_name: 'A [submodule] section in the .gitmodules file has no name',
      parse_missing_field: 'A submodule in the .gitmodules file has no path set',
      parse_invalid_path: 'A submodule path in the .gitmodules file is not a path inside the repository',
      parse_duplicate_path: 'Two submodules in the .gitmodules file point at the same path',
      parse_record: 'Git reported a submodule status that this version cannot read',
      // classify_submodule_error (domain/submodule.rs) maps git's own stderr markers,
      // measured on git 2.56. git's message with the offending path lands in
      // ApiError.context, so each sentence states the fix the user can apply.
      unconfigured:
        'This submodule has no entry in the .gitmodules file, so there is no URL to clone from. Add the mapping or remove the recorded folder.',
      missing_url:
        'The .gitmodules file has an entry for this submodule with no url setting. Add the URL and try again.',
      commit_missing:
        'The commit this submodule records no longer exists in its remote, so it cannot be fetched. Update the recorded commit in the parent repository.',
      transport_blocked:
        'Git refuses to clone a submodule from a local folder path. Serve the child repository over http:// or ssh://, or clone it yourself.',
      path_not_found:
        'No submodule is recorded at that path any more. Refresh the list to see the current state.',
      not_initialized:
        'This submodule is not initialized, so its content has not been cloned. Initialize it and try again.',
      already_registered:
        'That path already holds a submodule, so it cannot be added twice. Choose another path.',
      // The child-side refusals of `submodule update --init --checkout`
      // (classify_submodule_error). Each one is a case where git refused and left the
      // child exactly as it was (`.tmp/probe36.log` V_pending_dirty_worktree keeps both
      // HEAD and the edit), so the sentence can promise nothing was lost — and each
      // names `Force` as the only lever, because it is the only one, and what it costs
      // is in the confirmation dialog rather than here.
      child_dirty:
        'Git refused to move this submodule because it has uncommitted changes, and they are still there. Update it again with "Force" only if discarding them is what you want.',
      child_untracked:
        'Git refused to check out this submodule because an untracked file here would be overwritten, and that file is still on disk. It exists in no commit, so "Force" would delete it for good — open the submodule and deal with it first.',
      child_blocked:
        'That folder already has files in it, so Git would not clone the submodule into it. Git left those files alone; empty the folder or move it, then try again.',
      clone_failed:
        'The submodule could not be cloned, so its content was not fetched. The reasons are below: a renamed repository, missing access, or no network. Nothing else in this repository was changed.',
      // validate_submodule_path refusals: the shape the argv layer can make safe.
      path_empty: 'Enter the path of the submodule folder inside the repository.',
      path_option_like:
        'A submodule path cannot start with a dash. Choose a folder name that does not.',
      path_absolute:
        'A submodule path is relative to the repository root. Remove the leading slash or drive letter.',
      // Router/RepoSession state, not a git failure. Kept separate from
      // `worktree.unavailable` on purpose: the two lanes fail independently, and a
      // message about worktrees next to a submodule button the user just pressed teaches
      // them nothing (see RepoSession::submodule_lane).
      unavailable:
        'Submodule actions need the Git command line, which this build has not been given. The list above still reflects the repository.',
      selection_empty:
        'Select at least one submodule first. This app will not run an update across every submodule in the repository on an empty selection.',
      // fold_submodule_config: git was asked for its registrations without the `-z`
      // record separator, which cannot happen from a built-in panel and would mean a
      // broken call rather than an empty repository. An empty listing here would read
      // as "no submodules are registered", i.e. "nothing is out of date".
      config_framing:
        'Git reported its submodule settings in a form this version cannot read, so the out-of-date markers are unavailable. No submodule was changed.',
    },
    // Update Project (domain/update.rs, DESIGN.md 2.9.7): one key per leg of the
    // park → update → restore → cleanup flow, because each failure leaves a
    // different shape of repository behind — after a refused pull the question is
    // "why did it not update", after a failed restore it is "where are my
    // changes". As everywhere in this file the raw detail (the stash selector,
    // git's stderr, the per-branch skip reasons) rides in ApiError.context, so
    // nothing here interpolates.
    sync: {
      update: {
        // The park failed, so the flow never started — the one failure that can
        // honestly promise that nothing moved at all.
        park_failed: 'The local changes could not be set aside, so the update did not start. Nothing was fetched, merged, rebased or deleted.',
        // Unlike the normal branch.protected refusal this can fire *after* the
        // park, so the sentence must not claim nothing happened: the update did
        // not run, and any work already parked stays exactly where the park left it.
        protected_refused: 'The reset-to-remote update was refused because the inbound target branch is protected. The update did not run, and any changes already set aside are still in the stash entry.',
        // Both legs failed at once: the update never landed *and* the parked work
        // could not be put back. It must not read as "changes lost" — the entry
        // is alive and the stash panel is where it shows up.
        pull_failed: 'The update was refused, and the parked changes could not be put back either. They are still in the stash entry; the repository is unchanged.',
        // Carried by both the preview and the executed cleanup report, so the
        // sentence cannot claim the update ran or did not run; it only marks the
        // deleted-branch half as possibly incomplete. A refused prune is never
        // the command's failure, which is why this is a key and not an error.
        prune_unavailable: 'Git could not be asked which remote-tracking refs are stale, so the deleted-branch part of this report may be incomplete.',
        skip_current: 'The branch was kept because it is the branch currently checked out',
        // Headline only: "not fully merged" and "used by another worktree" reach
        // the surface under their own engine keys in the detail, and the two have
        // different fixes, so naming one cause here would be a coin flip.
        skip_delete_failed: 'Git refused to delete the branch, so it was kept; the refusal reports its own reason in the details',
        skip_protected: 'The branch was kept because it is on the protected-branch list',
        // The update leg's twin of checkout.stash_kept, deliberately not a reuse
        // of it: that copy opens with "Switched", and telling a user who stayed
        // on their branch (while it moved) that it switched is a wrong-but-
        // plausible sentence. The refs moved, so "Updated" is the true opener.
        stash_kept: 'Updated, but the stashed changes could not be restored and are still in the stash list',
      },
    },
    tag: {
      create_failed: 'The tag could not be created',
      delete_failed: 'The tag could not be deleted',
      exists: 'A tag with this name already exists',
      not_found: 'The tag no longer exists',
    },
    tools: {
      diff_tool: 'External diff tool setting',
      external_editor: 'External editor setting',
      not_configured: 'No external tool is configured for this action',
      // Distinct from template_invalid on purpose: the template is fine, the scenario
      // cannot supply one of the files it asks for (domain/tools.rs::MissingRole).
      role_missing: 'The external tool asks for a file this action does not have',
      // The two refusals of the staging read (`external_tools.rs::read_source`,
      // worktree side). They are separate keys rather than one "cannot open" line
      // because the next step differs: a link or directory is the wrong path (open
      // it in another program), an oversized file is the right path at an unusable
      // size. Both keep the path in `context`; the oversized one carries the size
      // pair in the `path: measured / allowed bytes` shape the other read gates
      // established, so a support log reads the same whichever gate refused.
      staged_not_file: 'This path is not a regular file, so the external tool has no file content to open.',
      staged_oversized: 'This file is larger than this application reads ({{context}}), so the external tool was not opened.',
      template_invalid: 'The tool command template is not usable',
      name_unsupported: 'The tool program name cannot be launched safely',
      merge_tool: 'External merge tool setting',
      launch: 'The external tool could not be prepared',
      launch_failed: 'The external tool command could not be started',
      terminal: 'External terminal setting',
    },
    // `undo.checkout` … `undo.reword` are the UndoKind labels the router's undo list
    // carries (label_key); the error arms (`undo.no_change`, `undo.nothing`,
    // `undo.stale`, `undo.unavailable`) have their copy in the undo namespace
    // alongside the matching UI eligibility strings.
    undo: {
      no_commit: 'This operation has no commit to return to',
      root_commit: 'The initial commit cannot be undone this way',
    },
    // Line-level unstage (2.9.1 write tier, `session.rs unstage_lines`). Every
    // sentence here has the same job: refuse without ever degrading into the
    // whole-file unstage, so each one names the shape the row has and the action
    // that *does* work. `context` carries the path at every mint site; the
    // sentences leave it out because the generic error path renders no
    // interpolation variables and the diff tab already names the file.
    unstage: {
      // `FileDiff` sniffs both sides, and binary/oversized content has no
      // trustworthy line boundaries — a projection over unreadable bytes could
      // not be honest about what it removed.
      binary: 'This file is binary or too large to compare line by line. Unstage the whole file instead.',
      // Same posture as `commit.conflicts_blocked` / `rollback.conflicts_blocked`:
      // the conflict editor owns this file until it is resolved.
      conflicts_blocked: 'Resolve conflicts before unstaging lines',
      // A submodule records a commit, not file content, so both sides of the
      // HEAD-vs-index pair read no bytes at all and no line exists to select.
      gitlink: 'This path is a submodule, which has no file lines to unstage. Unstage the whole submodule instead.',
      // Added file: there is no HEAD side, so "remove these lines' contribution"
      // has nothing to remove them back to.
      new_file: 'This file is new, so all of its lines were added together. Unstage the whole file instead.',
      nothing_selected: 'Select at least one changed line to unstage',
      // The row stopped being a staged row between opening this diff and clicking.
      nothing_staged: 'This file has nothing staged any more. Refresh the change list to see the current state.',
      // A rename's two sides are two paths, which a one-path line definition
      // cannot address (2.9.1 §1.3).
      rename: 'This file was renamed, so its lines cannot be unstaged one at a time. Unstage the whole file instead.',
    },
    // Self-update (DESIGN.md 4.11 「更新与集成」), emitted by `src-tauri/src/update.rs`.
    //
    // Three groups because the user's question differs per group: 「为什么不问」
    // (`hold.*`), 「问了，结果如何」 (`check.*`), 「能不能装到我这台机器上」
    // (`delivery.*`, `install.*`, `suppressed.*`). Every sentence names the cause and
    // the next step, and none of them blames the user — the two failures they can
    // actually cause (a disabled policy, a skipped version) are described as their
    // own choice rather than as a fault, because a settings switch they set
    // themselves reads as an accusation when worded as a problem.
    update: {
      // Two transfers cannot share one staged slot (see `Lane::claim_download`): the
      // second would verify its own bytes and then silently replace the first.
      busy: 'An update is already being downloaded. Wait for it to finish or restart the app to try again.',
      // `update.check` / `update.install` / `update.suppressed` are the ApiError
      // *codes* for those groups, never passed to i18next, so they are objects here
      // rather than sentences.
      check: {
        // The endpoint answered, but what it signed does not match what it announced.
        // Stated as a refusal we made: the release may be perfectly fine and misbuilt,
        // but the app will not run it either way, and 「下载失败」 would invite a retry
        // that is guaranteed to fail again.
        signature: 'The update’s signature does not match the version it announced, so it was not installed',
        // This build was shipped without a usable update channel. A publishing
        // mistake, never the user's, so the sentence says which side is missing.
        misconfigured: 'This version of the app was published without a valid update address',
        endpoint_error: 'The update address this version was published with cannot be used',
        // The generic transport answer. Deliberately not a reqwest debug string: the
        // raw error goes to 「显示详情」 (`ApiError.context`).
        network: 'Could not reach the update server. Check your connection and try again.',
        // The server was reachable and simply has no build for this platform — the
        // distinction matters because retrying cannot help, and because "no update
        // available" would hide a packaging gap behind a normal answer.
        target_missing: 'The update server has no release for this platform yet',
      },
      delivery: {
        // Someone else owns these files; the honest next step is the tool that owns
        // them, not a button here.
        system_package: 'This copy of the app is managed by your system package manager, so updates come from there',
        platform_unsupported: 'This platform has no in-app updater, so install new versions by hand',
        // Distinct from a mistake in the settings: this build was compiled without a
        // signing key, and no switch can add one (see `provision::Read`).
        not_provisioned: 'This build of the app has no update channel of its own',
      },
      hold: {
        // The user's own choice, worded as that. No apology and no fault.
        policy_disabled: 'Automatic update checks are turned off in settings',
        // The middle policy (settings.rs `SoftwareUpdateCheck::ManualOnly`): no
        // background call, but the panel's button still works, and saying so is the
        // difference between 「不会自动检查」 and an apparently broken panel.
        manual_only: 'Automatic update checks are off, so the app only asks when you tell it to',
        delivery_unavailable: 'This copy of the app cannot install an update by itself',
        throttled: 'The app already asked about updates recently',
      },
      install: {
        network: 'The update could not be downloaded. Try again.',
        // Same posture as `check.signature`: not retryable, and nothing the user did.
        signature: 'The downloaded update failed its signature check, so it was not installed',
        // Nothing is staged yet — a stale or double press, not a failure.
        pending: 'There is no downloaded update ready to install yet',
        // What is in memory is a different build than the one the button names
        // (`Take::Mismatch`), which is exactly the mismatch the version-stamped
        // progress events exist to prevent.
        stale: 'That version is no longer the one that was downloaded. Check for updates again.',
      },
      no_update: 'The update server has nothing published for this platform',
      suppressed: {
        // The announced version string is not parseable, so "newer" cannot be
        // computed. Honest about the missing step rather than claiming up-to-date.
        unparsable: 'The published version number could not be understood',
        not_newer: 'You are already on this version or a newer one',
        // The honesty field of the lane: the release exists, and the reason it is not
        // offered is the channel the user chose — never a claim that it does not exist.
        prerelease_on_stable: 'A pre-release is available, and the stable channel does not receive pre-releases',
        skipped: 'You chose to skip this version',
      },
      // Neither misconfigured nor unreachable: this process has no updater at all,
      // because the plugin is only registered for a build that was given a key.
      unavailable: 'This build of the app cannot check for updates',
    },
    upstream: {
      invalid: 'Use <remote>/<branch> from a configured remote',
    },
    // Watch modes (app/watcher.rs): the status strip shows one of these only when
    // the watcher is degraded, so each sentence states what the user loses and
    // what to do, never the OS mechanism behind it.
    //
    // `parked` is the one mode the strip deliberately does not paint (the tab badge
    // owns it, see WatchBadge.tsx), but the engine still sends the key, so the copy
    // has to exist — check-i18n fails an engine key without a sentence.
    watcher: {
      disabled: 'Automatic change detection is unavailable, so files are checked only when you refresh',
      overflow: 'Some file notifications were skipped, so the change list may lag behind for a moment',
      parked: 'This repository is parked while you work in another one, so its change list is not being updated',
      polling: 'Automatic change detection is limited, so files are checked on a timer',
    },
    worktree: {
      already_locked: 'This worktree is already locked',
      already_registered: 'This branch is checked out in another worktree',
      branch_exists: 'A branch with that name already exists',
      branch_in_use: 'That branch is checked out in another worktree',
      branch_name_required: 'Enter a name for the new branch',
      detach_conflict: 'A detached worktree cannot also create a new branch',
      dirty: 'This worktree has uncommitted or untracked files; nothing was removed',
      failed: 'Git could not complete the worktree operation',
      is_main: 'This is the main working copy and cannot be removed from here',
      locked: 'This worktree is locked; unlock it before removing it',
      not_a_worktree: 'This path is not a registered worktree',
      not_locked: 'This worktree is not locked',
      origin_required: 'Choose the commit or branch to check out',
      path_empty: 'Enter a location for the worktree',
      path_exists: 'A file or folder already exists at that location',
      path_in_git_dir: 'A worktree cannot be created inside the .git folder',
      path_invalid: 'The location contains characters that cannot be used in a path',
      path_leading_dash: 'The location cannot start with "-"',
      path_rejected: 'Git rejected that location',
      request_invalid: 'Choose an existing branch or a new branch name, not both',
      unavailable: 'Worktree management needs the command-line git lane',
    },
  },
  'zh-CN': {
    branch: {
      checked_out: '该分支已被检出',
      create_failed: '无法创建该分支',
      delete_failed: '无法删除该分支',
      exists: '同名分支已存在',
      lookup_failed: '无法从仓库读取该分支',
      not_found: '该分支已不存在',
      not_merged: '该分支尚未完全合并；如需删除请使用强制删除',
      protected: '该分支受保护，此操作已被阻止。请查看设置中的「受保护分支」；仓库覆盖会替代全局列表，「查看详情」会说明生效的是哪个列表及命中的规则。',
      rename_failed: '无法重命名该分支',
    },
    blame: {
      failed: '无法加载该文件的溯源信息',
    },
    // 与 en 侧同义：实测大小与路径在 ApiError.context 里，标题不重复写上限数字，
    // 免得这里变成 BLOB_READ_LIMIT 的第二个真相来源。
    blob: {
      too_large: '该文件的仓库版本过大，无法在此打开。',
    },
    checkout: {
      block: {
        local_changes: '该文件的本地修改会被目标分支覆盖',
        // 同 en-US：索引已经记下这次删除，它是一项决定而非散落的工作，
        // 所以出路是取消暂存，而不是贮藏或放弃这个文件。
        staged_removal: '你在此处暂存的删除会被目标分支覆盖',
        untracked: '此处的未跟踪文件会被目标分支覆盖',
      },
      discard_failed: '无法丢弃本地改动，未切换分支',
      failed: '工作区未能切换，未做任何改动。',
      no_head: '仓库尚无可用于切换的提交',
      // 同 en-US：切换分支「改名」出口（app/session.rs `checkout_rename_and_switch`）
      // 抛出的 E_STASH_RENAME_NO_ROOM 用独立 key，而不是复用 stash 那句：贮藏那句承诺
      // 「条目仍在列表里」，而这里根本没有条目，没发生的是切换。句式仍与贮藏三兄弟一致：
      // 先说没发生什么，再指仓库之外唯一可行的出路；被卡住的路径在 ApiError.context 里，
      // 通用错误路径原样打印且不做插值，所以句子不写路径也不写数量。
      rename_no_room: '挡路的文件一个都改不了名：可用的名字都被占用了，因此未切换分支。请在你的文件夹里删除或重命名其中某个文件，然后重试。',
      stash_failed: '无法贮藏本地改动，未切换分支',
      // 同 en-US：两条保留贮藏条目的通道都上报这个 key，而通用错误路径不做插值，
      // 占位符只会被原样打印；存活条目的 selector 在详情里，句子说的是它留在哪里。
      stash_kept: '已切换分支，但贮藏的改动存在冲突，仍保留在贮藏列表中',
      // 同 en-US：E_CHECKOUT_UNSTAGE_FAILED（app/session.rs `checkout_branch_unstaging`）。
      // 单独成句而不是复用 reset.failed 的「撤销提交」措辞：用户按的是切换，
      // 且该删除仍处于已暂存状态，没有需要恢复的东西。
      unstage_failed: '无法取消暂存的删除，未切换分支',
    },
    cherry_pick: {
      failed: '无法拣选该提交',
    },
    clipboard: {
      read_failed: '无法读取剪贴板',
      text_unavailable: '剪贴板中已没有可粘贴的文本',
      too_large: '剪贴板内容过大，无法在此粘贴，请改为复制较小的内容后重试。',
    },
    clone: {
      auth_failed: '身份验证失败，请检查凭据与远程地址。',
      failed: '克隆失败',
      network_failed: '无法连接远程仓库，请检查网络与地址。',
      unavailable: '当前构建不支持克隆',
    },
    commit: {
      amend_no_head: '没有可修补的提交',
      amend_no_message: '修补提交的提交信息不能为空',
      conflicts_blocked: '请先解决冲突再提交',
      empty_message: '请输入提交信息',
      failed: '无法创建提交',
      // 同 en-US：git 的失败尾巴（failed to write commit object）在 ApiError.context 里，
      // 句子只说被拒绝的那一半，并指向能力检测里能看到的那项配置。
      gpg_failed: '无法使用 GPG 为提交签名，请检查是否已配置签名工具',
      // 与英文一致：钩子自身的输出在输出面板，此处只说明被拒绝。
      hook_failed: 'Git 钩子拒绝了这次提交',
      // 同 en-US：这是钩子挡住提交的另一种结局，建议恰好相反——被拒绝要先看钩子写了什么，
      // 超时则钩子根本没跑完、输出可能是空的。文案只说引擎确实知道的事实（已停止钩子、本次
      // 未提交），不猜原因（跑不完和卡在交互提示上是同一句话），并点名唯一能立刻解开的开关
      // （commit.optionHooks，界面显示为「运行 Git hooks」）。时长不在这里重复：上限在
      // ApiError.context 里，同一个数字写两处就是文案与常量开始吵架的方式。
      hook_timeout: 'Git 钩子运行时间过长已被停止，本次提交没有发生。请修复该钩子，或为本次提交关闭「运行 Git hooks」。',
      nothing_selected: '请至少选择一个要提交的文件',
      // 同 en-US：没有暂存任何改动就点了提交，这是常态而非故障，git 也用普通消息报告，
      // 所以这句是中性的状态说明；只说分类器知道的事实——没有可记录的改动。
      nothing_to_commit: '没有需要提交的改动，请先暂存要提交的内容。',
    },
    compare: {
      unknown_revision: '无法解析该版本（分支/标签/提交）',
    },
    config: {
      failed: '无法读取仓库配置',
      // 同 en-US：E_CONFIG_UNSAFE 不是故障，所以这句不能去怪用户的配置（那是 config.failed）。
      // 被拒的那一对键值在错误 context 里，「显示详情」会展示，标题只说这次请求超出了白名单。
      repair_refused: '本程序不会写入该 Git 设置，因为我们无法确认这一改动是安全的',
    },
    conflict: {
      malformed: '该文件的冲突标记格式有误',
      // 同 en-US：索引里存在未合并文件，是合并、提交、检出被拒共同的那个状态，修复入口是冲突横幅。
      unmerged_files: '仍有文件处于未合并状态，请先解决冲突',
      // 同 en-US：三条拒绝对应三种不同的原因，每句都说明用户能据以行动的事实，
      // 并且都明确文件没有被改动——这是刚点了「删除」的用户最先需要知道的事。
      removal_blocked: '该文件的冲突在于内容，删除并不能解决它。请打开文件选择保留哪一版。',
      removal_nothing_selected: '请至少选择一个要移除的冲突文件',
      removal_not_unmerged: '该文件已不再处于冲突状态，因此没有删除任何内容。请刷新查看当前状态。',
      // 同 en-US：「标记为已解决」在删除/修改（DU/UD）行上等于 git add -A——清掉暂存槽，
      // 悄悄保留留在磁盘上的那一版，这是一次「保留哪一侧」的决定。面板已对这些行禁用该入口
      // （markResolvedAmbiguousStates），这条是引擎对同一件事的拒绝，让第二个派发来源也无法替用户做这个决定；
      // 句子指向两个真正会选边的入口。措辞照 removal_blocked：先说事实，再给可执行的下一步，
      // 且绝不说文件被改（它没有——这条在派发前就拒绝）。
      mark_resolved_side_kept: '该文件在一侧被删除、在另一侧被修改，因此「标记为已解决」会悄悄保留留在磁盘上的那一版。请改为选择一侧，或移除该文件。',
      // 同 en-US：解决编辑器写的这条车道是 git add，对仓库里任何路径都会落地，所以停在一条
      // 已不再是冲突的行（在别的终端解决了，或被 stash pop 解决了）上的界面仍会把该文件暂存。
      // 这条在写文件之前就拒绝，磁盘上没有变化。句子刻意保持「界面中立」：两条界面会用到这个键——
      // 编辑器（Result 文本不会丢：失败路径只改 busy 与 error，而关闭一条改过的 Result 本来就要确认），
      // 以及面板/横幅的文件级「采用」（它手上没有用户的文本，文本是它现从引擎读的）。
      // 引擎分不清这两者，因此文案只说两者都成立的话，并与下面的 removal_not_unmerged 同一形状：
      // 先说事实，再给那个永不出错的下一步。
      save_resolution_not_unmerged: '该文件已不再处于冲突状态，因此没有向它写入任何内容。请刷新查看当前状态。',
      unterminated: '存在未闭合的冲突块',
    },
    console: {
      invalid: '请输入以 "git" 和子命令开头的 git 命令',
    },
    credential: {
      applied: '凭据仅保存在本次会话的内存中，关闭该标签后即失效',
      config_unreadable: '无法读取 Git 的凭据助手配置，无法确定应向哪条凭据助手链保存',
      erase_done: '凭据助手已不再保存该主机的凭据',
      erase_incomplete: '仍有凭据助手保存着该主机的凭据，下次推送可能仍会使用它',
      erase_unverified: 'Git 已接受删除请求，但无法确认是否仍有凭据助手保留该凭据',
      helper_failed: '凭据助手退出时返回错误',
      incomplete: '请同时填写用户名与密码或令牌',
      not_stored: 'Git 已接受该凭据，但没有凭据助手将其保存',
      protocol_unsupported: '只有 http 与 https 远程可以保存在此输入的凭据',
      stored: '凭据助手已保存该主机的凭据',
      unavailable: '当前仓库无法使用凭据存储',
    },
    diff: {
      failed: '无法比对变更内容',
      not_changed: '该文件没有可显示的变更',
    },
    drop: {
      // 同 en-US：E_INVALID_ARGS，来自 RepoSession::drop_commit_paths——派发过来的路径列表是
      // 空的。打开文件选择框的菜单项在没有勾选任何文件时是禁用的，所以这句话只可能来自过期
      // 的勾选（另一个窗口刚改写了历史），因此读起来像「请选一个」而不是报错。
      no_paths_selected: '请至少选择一个要从该提交中移除的文件。',
      // 同 en-US：历史改写前置检查（domain/history.rs 的 rewrite_refusal）的七条拒绝
      // 与两条失败句。它们都表示「什么都没改」，所以句子不去让用户修仓库，只点名
      // 当下该改的那一件事（先提交或先贮藏、换一个提交）就收尾。
      // not_in_history 是日志过期的情形：列表已被另一个窗口或命令行的改写作废，
      // 因此建议是刷新而不是修复。
      unborn: '仓库还没有任何提交，没有可删除的内容',
      not_in_history: '该提交已不在当前历史中，请刷新提交日志后重试。',
      only_commit: '这是仓库唯一的提交，删除它会得到空仓库；如需清空请删除仓库目录。',
      merge_in_history: '该提交与分支顶端之间存在合并提交，删除它会把合并压平；请改用「还原该提交」。',
      index_dirty: '请先提交或贮藏已暂存的改动，再改写历史。',
      worktree_dirty: '请先提交或贮藏你的改动，再改写历史。',
      // 引擎为这个状态单独拒绝的原因：上面两句都要求先提交，而路径处于未合并阶段时
      // 根本提交不了。
      conflicts: '仍有未解决冲突的合并正在进行，请先解决冲突或中止该操作，再改写历史。',
      failed: '无法删除该提交',
      // E_DROP_PARTIAL_FAILED：序列由我们主动中止，分支已回到原处（实测可完全恢复，
      // probe99 CASE A/B3），所以句子可以明说这一点——这也正是它与 drop.failed 的区别，
      // 后者是被停住的序列还在等「继续」或「中止」。
      partial_failed: '无法从该提交中移除这些改动，你的历史与文件均未被改动。',
    },
    // 同 en-US：内联编辑器（DESIGN.md 2.3「✎ 编辑（不支持则回退外部编辑器）」）。
    // refuse.* 来自 api::EditRefuseDto::message_key；save.* 是写通道自己的 GitError
    // 键（adapters/git2.rs `save_worktree_file_body`），以 ApiError 形式到达界面。
    // 两组分开是职责不同而非分类洁癖：refuse 说「这个文件不能在这里编辑」，面板据此
    // 提供外部编辑器；save.* 说「这次写入没发生」，用户的文本原样保留。任何句子都不写
    // 数值：large 的两个数字随拒绝体一起下发，把预算再抄一遍到文案里，就等于给
    // LARGE_FILE_BYTES 造一个改动当天就会撒谎的第二来源。
    edit: {
      refuse: {
        binary: '该文件包含非文本字节，在这里编辑无法原样保存。',
        encoding: '该文件不是 UTF-8 文本，在这里编辑无法原样保存。',
        large: '该文件超出内联编辑器可打开的大小。',
        // 同 en-US：这条是唯一「下一步就在用户眼前那个控件上」的拒绝，所以句子点名它。
        lone_break: '文本中存在仅由一个回车构成的换行，git 不把它算作换行。请选择一种行尾风格后再保存。',
        lone_cr: '该文件的行尾是单个回车，git 不把它算作换行。',
        not_file: '该路径不是普通文件，没有可编辑的内容。',
        nothing_to_write: '没有可写入的内容：空文件不可能同时以换行结尾。',
        stale: '该文件在打开后被磁盘上的改动更新，因此未覆盖任何内容。请重新载入后继续编辑。',
      },
      save: {
        // 同 en-US：会话在进入写通道前就套用编辑器自身的预算，故 too_large 属于引擎侧
        // 异常说明而非用户可执行的操作提示；仍须有文案，否则界面会渲染出原始键名。
        not_file: '该路径已不再是普通文件，文件未保存。',
        stale: '该文件在保存过程中被磁盘上的改动更新，因此未覆盖任何内容。',
        too_large: '编辑后的文件超出本应用可从编辑器写入的大小。',
        // 同 en-US：app/session.rs `save_file_body` 中写通道返回了与组装器不可能产出的
        // 内容相矛盾的结果，属引擎缺陷而非文件属性。保留文案是为了开发版能显示句子，
        // 无法解释的内容本体随详情行一起呈现。
        unexpected_body: '无法把已保存的内容按文本读回，因此其具体信息未知。',
      },
    },
    // 同 en-US：行尾引擎（domain/eol.rs）在暂存前逐文件预测 git 的转换，好让 CRLF
    // 对话框一次列出全部受影响文件——core.safecrlf=true 下 `git add` 遇到第一个
    // 有损文件就整批中止，stderr 也只点名那一个。refuse 与 warning 实测是同一条件
    // 的两种强度（warn 上报的文件恰是 true 会拒绝的文件），所以两句只在语气上分强弱，
    // 陈述的事实保持一致。
    eol: {
      action: {
        // 同 en-US：DESIGN.md 2.10.4 对话框的两个按钮，对应设计稿的 Commit As Is 与
        // Fix and Commit；祈使动词开头、不带句号，五个字放得进按钮。
        commit_as_is: '按原样提交',
        fix_and_commit: '修复并提交',
      },
      autocrlf: {
        // core.autocrlf 的选项标签。unset 与 false 实测字节级等效（eol28：配置隔离后），
        // 但含义不同——从没配过 vs 明确关掉——只读设置页必须把两者分开。
        // true/input 按各自对文件做的事来写；input 不动工作区，这是它与 false
        // 唯一用户可见的区别。
        false: '已关闭',
        input: '存为 LF，本地文件保持原样',
        true: '存为 LF，检出为 CRLF',
        unset: '未配置',
      },
      // 同 en-US：下面四项是扁平键（config_unusable 而非 config.unusable），因为 Rust
      // 侧发出的就是这个字面量——`ApiError::new` 与 `EolAssessmentDto::Unusable` 携带
      // 整串，审计按 `.` 切分解析，改在这里改名等于悄悄丢掉文案。
      //
      // config_unusable 是「预判不出来」而不是「查了没问题」，故不并入 assessed（D32）。
      // 卡住的键名与取值随 DTO 一起返回，由对话框自己的详情行显示：那是仓库配置里的
      // 一处笔误，用户得看见它才修得了。
      config_unusable: '该仓库有一项行尾设置 Git 读不懂，提交前无法完成检查。',
      // 是对动作的拒绝，不是警告：开关是关的，但用户明确点了「修复并提交」。
      // 句子只说这件事没做成，不替它编原因（session.rs 把这一分支写成按构造不可达，
      // 真出现即缺陷信号，并非常规状态）。
      config_unreachable: '行尾修复未能执行。',
      nothing_selected: '没有选中要检查的文件。',
      // 引擎写到一半被拒；已改完的文件保持改完，所以句子不能读成「什么都没做」。
      write_failed: '部分文件的行尾修复未能写入。',
      platform: {
        // core.eol=native 与 autocrlf 最终落到哪种约定。取的是所驱动 git 的约定而非
        // 本进程的操作系统（DESIGN.md 2.12 工具角色），且只出现在详情行里——Windows
        // 用户需要知道这些行尾来自一条约定，而不是自己给这个文件选过。
        unix: 'LF（Unix 约定）',
        windows: 'CRLF（Windows 约定）',
      },
      profile: {
        // 「当前行尾」表格列，一格一个词。empty 也涵盖整个文件没有行结束符的情形——
        // 标成 LF 等于断言文件有一个它并不存在的行尾。lone_cr 是后面不跟 LF 的 CR：
        // 编辑器把它显示成换行，git 却按二进制算，这个状态解释的正是「看着该转的没转」。
        crlf: 'CRLF',
        empty: '无',
        lf: 'LF',
        lone_cr: '孤立 CR',
        mixed: '混合',
      },
      refuse: {
        // core.safecrlf=true 的拒绝，沿用 git 原句的句式（CRLF would be replaced by
        // LF in <path>），路径换成「该文件」：同一条 fatal 也会出现在 Git 控制台
        // （DESIGN.md 4.10），两句要能互相对上。句子不插值路径——通用错误路径不做
        // 插值，且对话框本来就逐条列出了受影响文件。
        crlf_would_be_replaced_by_lf: '该文件中的 CRLF 将被替换为 LF',
        lf_would_be_replaced_by_crlf: '该文件中的 LF 将被替换为 CRLF',
      },
      safecrlf: {
        // 每种模式按保护动作来标。这里不需要 unset 一项：core.safecrlf 缺省被建模为
        // false，这正是 git 实测的默认值。
        false: '已关闭',
        true: '拒绝有损转换',
        warn: '照常转换，但会提醒',
      },
      target: {
        // 该路径最终在工作区里呈现的行尾。平台项取的是所驱动 git 的约定而不是本进程的
        // 操作系统（DESIGN.md 2.12 工具角色），标签保持中性说法。
        crlf: 'CRLF',
        lf: 'LF',
        platform: '跟随本系统',
      },
      unreadable: {
        // 同 en-US：每一项给一句自己的原因，因为补救办法各不相同——一条是
        // `.gitattributes` 的问题，一条是文件不在盘上，一条是读取上限，一条是文件系统。
        // 都写成「未知」等于什么也没让用户做。明明在编辑器里看得见的文件被说成「已删除」
        // 比什么都不说更糟，所以 missing 说的是「不在磁盘上」。句子不写具体上限数值：
        // 那个数由 `WORKTREE_READ_LIMIT` 决定，写死在这里一改就过期。
        attributes: 'Git 未给出该文件的行尾规则，因此未做检查。',
        io: '该文件无法打开，因此未做检查。',
        missing: '该文件不在磁盘上，因此未做检查。',
        too_large: '该文件超出了提交前检查的读取范围，因此未做检查。',
      },
      warning: {
        // 同 refuse 的条件、warn 的强度：转换照常发生，所以句子说的是文件会怎样，
        // 而不是报一次拒绝——warning_key 的契约就是不能读起来像失败。
        crlf_to_lf: '提交会去掉该文件行尾的 CR，且不会再恢复',
        lf_to_crlf: '检出时会把该文件的 LF 行尾变成 CRLF',
      },
    },
    error: {
      bare_repository: '裸仓库无法在工作台中打开',
      // 同 en-US：git 子进程死于信号（实测为缺失的 git-lfs 筛选器，rc 139、无 stderr）。
      // 什么都没写入，句子只说清是哪一侧失败了，不猜原因。
      crashed: 'Git 在运行该命令时意外中止，未做任何改动',
      // 同 en-US：HTTPS 连接已经到达远程，却死在凭据这一步（实测 "Authentication failed
      // for 'https://…'" 与 "could not read Username for '…'"，含询问脚本自身跑不起来
      // 的形态）。SSH 密钥被拒归 error.ssh_key_rejected；连接在任何交换前断掉归
      // error.transport_failed，所以这句只说到登录这一步为止。
      credential_rejected: '远程服务器拒绝了登录，或 Git 无法向你索要凭据，请检查该主机使用的凭据。',
      // 同 en-US：Diagnosis::CredentialHelperFailed（domain/errorscan.rs）——git 跑不起
      // 配置的凭据助手（实测 `git: 'credential-…' is not a git command`、`get: line 1: …
      // command not found`、`warning: invalid credential line`，或 MSYS 运行时在
      // NtCreateDirectoryObject 处致命退出），请求根本没到远端，也没有发送任何凭据。
      // 与 error.credential_rejected 分开：登录对话框保存时走的是同一个助手。
      credential_helper_failed: 'Git 无法运行凭据助手，因此没有发送凭据。请检查 credential.helper 配置（git config --get-all credential.helper），并确认该助手可以正常运行。',
      // 同 en-US：被选作克隆目标的目录里已经有东西。实测四种内容都是同一句话——目录里有
      // 文件、目录里只有空子目录、该路径上是个普通文件，以及同一 URL 早前克隆出的完整仓库
      // （均 rc 128，`.tmp/r97-cloneprobe/work`）。所以措辞只说「非空」，这是四种情形唯一
      // 共同的结论：说「这里已经有仓库」对前三种是假的，而 git 的拒绝与里面装的是什么无关。
      // 句子不复述路径，路径在 ApiError.context 里。
      destination_occupied: '目标文件夹不是空的，Git 不会往里写入。请改选一个空文件夹。',
      // 同 en-US：仓库所在磁盘已满（固定的 ENOSPC 文本）。磁盘问题在 git 之外解决，
      // 且 git 经锁-改名写入、失败时保留原内容，所以「清理空间后重跑同一命令」是
      // 这句能说的全部——分类器不知道缺多少空间，句子就不写具体数值。
      disk_full: '仓库所在的磁盘已满，请清理出空间后重试。',
      git_failed: 'git 命令执行失败',
      git_not_found: '未在 PATH 中找到 Git，请安装 Git 或配置其位置。',
      // 与英文一致：版本号由探测结果的 minimum 提供，设置在 settings.gitPathTooOld 中渲染；
      // 通用错误路径不做插值，写占位符只会把占位符本身显示出来。
      git_version_unsupported: 'Git 版本过低，依赖命令行的功能已停用，请升级 Git 或指向更新的可执行文件。',
      git_unparsable_version: '无法从配置的 Git 可执行文件读取版本号。',
      // 同 en-US：SSH 没能验证服务器的身份就拒绝了连接——没见过的密钥和变过的密钥
      // 都归到这里，因为两种情形的安全做法都是核对指纹；句子不能读成「直接连」，
      // 换过的密钥也绝不能被悄悄重新接受。
      host_key_unverified: 'SSH 无法验证该服务器的身份，Git 没有建立连接。',
      index_lock: '另一个 Git 操作正在使用该仓库，请关闭其他 Git 客户端后重试。',
      internal: '发生内部错误，请查看日志了解详情。',
      invalid_oid: '该提交哈希不是合法的对象 ID，请从日志中重新复制。',
      // 与英文一致：被拒绝的路径放在 ApiError.context 里，详情面板已经展示，句子只说怎么办。
      invalid_path: '无法打开该路径，请选择一个确实存在的文件夹。',
      io: '文件操作失败',
      // 同 en-US：git-lfs 筛选器缺失或无法交付内容，git 因此拒绝操作（实测是
      // 失败的 clean/smudge 筛选里 shell 自己的 git-lfs: command not found）。
      // 能力探测已带 LFS 版本，恢复面板可以把「未安装」当事实陈述；句子只说失败在哪。
      lfs_unavailable: 'Git LFS 不可用，Git 未能完成该操作',
      // 同 en-US：rc 0 且无异常。这个 key 存在是为了让调用方对任何诊断都能渲染而不用特判；
      // 它不会作为错误出现，所以句子是中性的。
      none: '命令已成功完成，没有报错',
      not_a_repository: '该文件夹不是 Git 仓库，请打开它的上级目录，或改为克隆。',
      not_found: '该 Git 对象已不存在，请刷新后查看最新状态。',
      not_implemented: '当前配置的 Git 引擎不支持此操作。',
      open_failed: '无法打开该仓库',
      // 同 en-US：盘上的仓库对象读不出来（实测 loose/packed 对象损坏、pack 校验和
      // 与 CRC 不匹配）。fsck 按钮是只读的；设计里配对的另一半「重新克隆」留给用户
      // 自己决定，所以句子只说什么坏了，不承诺任何一种修复。
      object_corrupt: '盘上有仓库对象已损坏，Git 无法读取',
      // 同 en-US：变基/拣选/还原/合并还停在半路，拒绝了新命令（实测已有 rebase-merge
      // 目录、cannot switch branch while rebasing）。domain::history 的前置检查也发同一个
      // key，所以这里同样点名合并：一个 --no-commit 停住的合并照样会挡住改写历史，而在那里
      // commit --amend 只会甩出一句原生的 git 报错（probe102 CASE C/D）。「继续」和「中止」
      // 都在操作状态通知里，句子说的是挡住的状态，不是这个对话框里要跑的命令。
      operation_in_progress: '变基、拣选、还原或合并尚未完成，请先完成或中止它。',
      // 同 en-US：所装的 Git 低于适配器请求的机器可读输出格式，本应被版本下限检查提前拦下
      // （adapters/cli.rs）。下限值在探测 DTO 里，所以句子不引用具体版本号。
      porcelain_unsupported: '当前 Git 版本不支持所请求的命令输出格式，请升级 Git。',
      repo_not_found: '该仓库已不在此处打开',
      // 同 en-US：E_READ_LANE_BUSY（app/executors.rs）——全局读队列已满，这次读被挡下而不是
      // 排到机器处理不过来的活后面。句子说清忙的是本应用自己的队列，仓库本身没问题，
      // 免得用户去动一个没问题的仓库；不引用队列长度，通用错误路径不渲染插值变量。
      read_lane_busy: '本应用还在处理其他仓库的读取，请稍后重试。',
      // 同 en-US：E_WRITE_LANE_BUSY（app/executors.rs）——写车道队列已满，用户按下的操作
      // 还没开始。句子必须说清「没有开始」：只是排队的 push 或切换分支若只说「队列满」，
      // 看起来和失败没区别；同时不能暗示仓库有风险，因为什么都没动过。
      write_lane_busy: '其他仓库操作仍在进行，本次操作尚未开始，请稍后重试。',
      // 同 en-US：命令点名的远程或路径应答了，应答是「这里没有仓库」——实测两种措辞覆盖
      // 四种形态（不存在的绝对路径、存在但不是仓库的目录、相对路径没命中、存在的空目录，
      // 均 rc 128，`.tmp/r97-cloneprobe/work`）。刻意不用网络那句：连接是通的，「检查代理」
      // 会让用户去排查一个不存在的问题。也不拆成「路径不存在」与「不是仓库」两种：git 对
      // 两者打印逐字节相同的文本，硬猜一种就是把猜测当成事实告诉用户。它同样不是克隆专属：
      // 远程消失时 `git ls-remote` 与 `git fetch` 打印同一段（均实测），所以句子说的是地址
      // 而不是操作。
      source_not_a_repository: '该地址不是一个 Git 仓库，请检查你输入的地址或路径。',
      // 同 en-US：远程拒绝了出示的 SSH 密钥（实测 Permission denied (publickey)），
      // 所以句子点名说不的是凭据这一侧——文件系统报的 Permission denied 归
      // error.write_blocked，是另一回事。
      ssh_key_rejected: '远程拒绝了所提供的 SSH 密钥，请检查连接该主机用的是哪把密钥。',
      too_many_repositories: '打开的仓库过多，请先关闭一个再打开新的仓库。',
      // 同 en-US：连接在任何协议交换前就断了（实测 TLS 意外结束与 ssh 超时）。句子刻意不提
      // 身份验证——那个划分归适配器的同步通道所有，所以只说到能不能连上为止。
      transport_failed: '与远程的连接在 Git 交换数据前就中断了',
      // 同 en-US：仓库目录属主是别的账户，git 因此拒绝触碰（实测 detected dubious
      // ownership）。磁盘没有任何问题——修复是恢复按钮给出的那个明确的信任决定——
      // 所以文案不指责这个文件夹。
      unsafe_ownership: '该仓库的目录属于另一个用户账户，Git 拒绝打开它。',
      window_limit: '打开的窗口过多，请关闭一个后重试；上限为 {{context}} 个。',
      window_open_failed: '无法打开新窗口（{{context}}）。',
      // 同 en-US：git 要写的地方写不进去——ACL 或路径缺失/损坏（实测 Permission
      // denied 与 No such file or directory 这两条 strerror 尾巴）。修复在这个应用
      // 之外，句子只说失败在哪，加上用户能自查的两件事，仅此而已。
      write_blocked: 'Git 无法写入仓库，请确认其目录存在且允许写入。',
    },
    fetch: {
      auth_failed: '获取时身份验证失败',
      cancelled: '获取已停止，尚未访问其余远程',
      complete: '已获取全部远程',
      failed: '获取失败',
      one_cancelled: '获取已在远程返回前停止',
      one_complete: '获取已完成',
      partial: '已获取部分远程，以下远程失败：',
      // 同 en-US：对一个本就有完整历史的仓库执行 --unshallow（实测语料措辞）；
      // 历史已完整，没有需要修复的东西。
      unshallow_redundant: '该仓库已包含完整历史，无需再做深度获取',
    },
    frame: {
      // 对应 en-US：传输完整性拒绝（core/src/api/frames.rs）。每一条都表示"回复本身不完整"，
      // 与仓库无关，所以措辞指向"回复"而不是数据，也不引导用户去检查仓库；分块通道全是可重复
      // 的读取，因此"重试"在这里是诚实的建议。
      checksum: '有一条回复在传输中损坏，已丢弃。请重试。',
      count: '有一条回复缺少部分数据，未予采用。请重试。',
      expired: '这条回复体积过大，已不再保留。请重试。',
      not_a_frame: '有一条回复的格式本版本无法识别。请升级应用。',
      over_cap: '有一条回复超过单条消息的体积上限。请重试。',
      truncated: '有一条回复被截断。请重试。',
      version: '有一条回复使用了比当前版本更新的消息格式。请升级应用。',
    },
    gitop: {
      idle: '没有进行中的操作',
      merging: '正在合并',
      rebasing: '正在变基',
      cherry_picking: '正在拣选提交',
      reverting: '正在还原提交',
      conflict_blocked: '请先解决剩余的冲突',
    },
    head: {
      // 同 en-US：命令无事可做，因为 HEAD 指向提交而非分支——这是常态（DESIGN.md 2.10.1），
      // 所以这句是说出真实原因的中性状态说明，不是故障；答案是选一个分支，而不是修一个错误。
      detached: '当前处于分离 HEAD 状态，没有检出任何分支；请选择要继续工作的分支。',
      failed: '无法解析 HEAD',
    },
    // 与 en-US 同构：多提交顺序判定（domain/history_order.rs、app/session.rs 的
    // history_dispatch，DESIGN.md 2.11.4 D54）。两种拒绝都发生在任何写入之前，所以措辞都不能
    // 像「已改了一半」；且都要说出能救的动作——原因是一道遍历上限或一个已消失的对象，
    // 用户看不见，而他们否则会拿到的症状是一个把锅甩到自己工作上的冲突。
    history_order: {
      // E_HISTORY_ORDER_TOO_FAR：选中提交两端之间的拓扑遍历触到行数上限。context 带的就是上限本身
      // （ORDER_WALK_ROW_BUDGET），屏幕上的数字即代码真正执行的数字，而不是会漂移的第二份拷贝。
      // 逐次少量应用是诚实的替代方案，因为单次提交那条路不必证明顺序，也就不做遍历。
      too_far: '这些提交在历史中的跨度超过单次操作的 {{context}} 个提交上限。请分成几次处理。',
      // E_HISTORY_ORDER_STALE_SELECTION：选中的提交在遍历结果里一个都没出现——这正是日志列表
      // 在别处完成拉取、GC 或变基之后过期的样子。context 是个数，所以这句话直接说明有几个，
      // 不必让用户自己重数选择。
      stale_selection: '选中的提交里有 {{context}} 个已不在当前历史中。请刷新日志后重新选择。',
    },
    // 与 en-US 同构：这里只有「拿不到探针」时的失败族，对话框自身的标签在 locales/hostkey.ts。
    // 两组语义不能混：tool/probe 组表示「我们没能查」，答案多半是重试或修好安装；line_* 组表示
    // 「查到的东西不是密钥」，这些都在写入 known_hosts 之前就被拒（domain/hostkey.rs
    // validate_known_hosts_line，随后仍以 ssh-keygen -l 为准），因此措辞不能像文件被写坏了。
    hostkey: {
      alias_unresolved: '此地址中的主机名来自你的 SSH 配置且无法解析；请检查 ~/.ssh/config 中的别名',
      line_body: '该条目中的密钥数据无法作为密钥读取',
      line_control: '该条目包含不能出现在 known_hosts 中的字符',
      line_fields: '该条目缺少 known_hosts 条目所需的组成部分',
      line_pattern: '该条目的主机部分无法按原样使用',
      line_shape: '该条目不是合法的 known_hosts 密钥行，因此未写入任何内容',
      line_type: '该条目声明的密钥类型不被当前 SSH 识别',
      no_home: '找不到你的用户目录，因此无法定位 known_hosts',
      not_ssh: '该远程已不是 SSH 地址，没有需要确认的主机密钥',
      // 与 en-US 对应：克隆对话框走的是「用户刚输入的地址」，没有已保存的远程可「变成」非 SSH，
      // 因此措辞针对输入本身。cli.rs probe_host_key_core 在没有远程名可标注时选这个键。
      not_ssh_url: '该地址不是 SSH 地址，没有需要确认的主机密钥',
      probe_failed: '无法连接到该主机以读取它提供的密钥',
      tool_output: 'SSH 密钥工具返回的内容无法解析，因此无法显示指纹',
      tool_unavailable: '无法启动 git 自带的 SSH 密钥工具，因此无法验证主机密钥',
      write_failed: '主机密钥未能写入 known_hosts',
    },
    identity: {
      email_invalid: '请输入合法的邮箱地址',
      missing: '提交前请先设置 user.name 与 user.email',
      name_required: '请输入作者名称',
    },
    ignore: {
      // 与 en 侧同组（缺口④正文编辑器）：上限是 Rust 里的 WORKTREE_READ_LIMIT，
      // 实测值由 ApiError.context 带过来，句子不复述数字。
      address: {
        // 解析器拒绝（app/session.rs 走到 domain/ignore.rs 的 parse_ignore_address）：
        // 这个地址压根不是一个库内忽略文件——全局 excludes 文件就是按设计报在这里。
        unsupported: '该文件不是本应用可编辑的忽略文件。',
      },
      exclude: '加入 .git/info/exclude',
      gitignore: '加入 .gitignore',
      not_untracked: '只有未跟踪的文件才能被忽略',
      nothing_selected: '请至少选择一个要忽略的文件',
      read: {
        too_large: '该忽略文件过大，无法在此打开编辑。',
      },
      save: {
        stale: '该忽略文件自打开后已在磁盘上被修改，请重新加载后再保存。',
        too_large: '该忽略文件过大，无法在此保存。',
      },
    },
    // 与 en 侧同组：三个上限（MAX_IMAGE_PIXELS_PER_SIDE、
    // MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE、WORKTREE_READ_LIMIT）都在 Rust 里，
    // 句子不复述数字，免得这里变成第二个真相来源；实测值与上限由
    // ApiError.context 带过来，图片卡片直接印在句子下面。
    image: {
      file_too_large: '磁盘上的文件过大，无法在此读取。',
      file_unreadable: '无法读取磁盘上的该文件。',
      malformed_header: '该图片的文件头声明了不可能成立的尺寸，因此未做任何解码。文件可能不完整。',
      missing_side: '该文件不参与对比的这一侧不存在。',
      too_many_bytes: '该图片文件过大，无法在此预览。',
      too_many_pixels: '该图片的像素数超出此预览可渲染的上限。',
      unsupported_format: '该图片格式没有预览。',
    },
    index: {
      failed: '无法读取或保存暂存清单，原因请查看详情。',
    },
    init: {
      unavailable: '当前构建不支持初始化仓库',
    },
    job: {
      cancelled: '操作已取消',
      auto_fetch: '自动获取',
      clone: '克隆',
      commit: '提交',
      fetch: '获取',
      fetch_all: '获取全部远程',
      // 同 en-US：Router::fetch_unshallow 在任务中心里那一行的标题，下载可能很大且
      // 正在跑。说清「在干什么」而不是照抄命令行参数：盯着这一行犹豫要不要按停止的
      // 用户，看不懂「取消浅克隆」是什么意思。
      fetch_unshallow: '正在下载缺失的历史',
      op: 'Git 操作',
      pull: '更新（拉取）',
      // 同 en-US：Router::update_project 的任务中心标题。不沿用「更新（拉取）」是因为
      // 这一行覆盖的不只是拉取：暂存工作区、获取并整合、恢复工作区、删掉清理选中的分支。
      // 按停止前工作区是否已恢复，结果完全不同，所以标题要说清整件事。
      update: '更新项目',
      push: '推送',
      pushTag: '推送标签',
      // 同 en-US：这一行是子模块内容克隆期间唯一的动静，看它的人在决定要不要等下去。
      // 句子带上「初始化」是因为引擎永远发 `--init`（裸 update 是静默空操作），
      // 不会声称跑了一条它没跑的命令。
      submodule_update: '正在获取子模块内容',
      // 同 en-US：Router::probe_host_key 的只读密钥扫描，首次连接未知 SSH 服务器前跑。
      // 任务中心那一行是等待网络期间唯一的反馈，所以它说清在回答什么问题；
      // 指纹本身要不要接受由对话框决定。
      probe_host_key: '正在核对服务器身份',
      // 同 en-US：Router::lfs_run 按动词各一条，理由与 `git lfs` 自己分三个子命令相同。
      // 三句不能并成一句「LFS 传输」，因为三者在用户盯着转圈时权衡的那件事上不同：
      // 获取只把字节放进 `.git/lfs`，不碰他看得见的任何文件；拉取会经 `filter.lfs.smudge`
      // 重写工作区文件；推送把内容送上共享远程、别人会看到。这个差别也正是
      // 「现在按停止安不安全」的差别——那一行真正在回答的就是这个问题。
      lfs_fetch: '正在下载 LFS 对象',
      lfs_pull: '正在将文件中的 LFS 指针替换为实际内容',
      lfs_push: '正在上传 LFS 对象',
      fsck: '仓库检查',
      deleteRemoteBranch: '删除远程分支',
    },
    // 同 en-US：Git LFS 车道（domain/lfs_fetch.rs）。三组键分别出现在三个地方，
    // 所以分组本身有意义：可用性/门禁那几条喂设置页的能力行与降级通知；
    // `plan.*` 解释传输对话框为什么长成这样；`entry.*` 是对话框里的行内短标签
    // （路径已经在同一行上，所以用名词短语不成句）。
    // 所有句子都按 DESIGN.md 状态表「LFS 不可用 → 以指针展示」来写：说明降级，
    // 不暗示仓库坏了。与 en-US 一样刻意不做 {{context}} 插值：oid 与路径都由
    // DTO 的具名字段带过来，未填充的 token 会照字面渲染出来。
    lfs: {
      // 同 en-US：LFS 车道未挂载到本会话（E_LFS_UNAVAILABLE）。与 worktree /
      // submodule 的 unavailable 同族——三条车道在现场各自失败，所以句子点名 LFS
      // 而不是笼统说「不可用」。但它不担保上方任何列表：与 submodule、worktree
      // 不同（那两者缺写入车道时*读取*仍然成立），LFS 的每一项读取（探测、跟踪
      // 清单、对象缓存）都在这条车道上，面板没有剩下的表格可以为它背书。
      unavailable: '本窗口无法使用 Git LFS 功能，因为负责运行 Git LFS 的组件未启动。',
      available: 'Git LFS 可用',
      // 同 en-US：没装 LFS 时文件照样检出，只是 130 字节的指针，所以句子说清后果。
      binary_missing: '未安装 Git LFS，大文件将保持为指针。',
      version_too_old: '当前 Git LFS 版本过旧，无法传输对象。请升级 Git LFS 后重试。',
      // 同 en-US：命令有回应但版本号读不出来（发行版 shim、厂商封装），版本下限
      // 无从校验，因此仍拒绝传输。可用性行与阻断提示共用一句，因为用户侧是同一件事。
      // 原始那行不做插值：它作为 DTO 字段进详情面板，未填充的 token 会照字面渲染。
      version_unreadable: '无法识别当前 Git LFS 版本，大文件将保持为指针。请检查 Git LFS 的安装。',
      // 同 en-US：实测全新克隆的 LFS 仓库，pull 会在 rc 0 下往 stdout 打
      // 「Git LFS is not installed」，fetch 更是静默什么都不传。所以句子说的是
      // 缺了仓库级配置，而不是报一次失败。
      not_initialised: '此仓库尚未配置 Git LFS，不会传输其对象。运行 git lfs install 完成配置。',
      // 同 en-US：读不到仓库级配置状态，因此无法判断是否已配置。建议不是「去配置」——
      // 仓库可能本来就是好的，说反话就是 DESIGN 2.7 拒绝的假承认。
      state_unknown: '无法读取此仓库的 Git LFS 配置状态，因此不会传输对象，文件将保持为指针。',
      // 与 en 同义：读不到的是用户选中的文件，不是仓库配置，所以可做动作是刷新而不是
      // `git lfs install`；也不能复用 plan.stale（那是在说用户的列表错了）。
      paths_unreadable: '部分选中文件的内容无法读取，因此没有传输任何对象。请刷新状态、重新确认选择后再开始传输。',
      // 同 en-US：描述状态本身，未阻断时能力行也会用它。
      initialised: {
        yes: '此仓库已配置 Git LFS',
        no: '此仓库尚未配置 Git LFS',
        unknown: '无法读取 Git LFS 的配置状态',
      },
      // 同 en-US：四个 filter.lfs.* 键的配置情况。partial 必须单独一句：筛选器只剩一半
      // 时，git add 究竟存什么完全取决于留下的是哪一个，这正是 D88 记录的坑。
      filters: {
        absent: '此仓库未配置 Git LFS 内容筛选器。',
        partial: '此仓库的 Git LFS 内容筛选器只配置了一部分，大文件会被存成什么无法预期。',
        complete: '此仓库已配置 Git LFS 内容筛选器。',
      },
      // 同 en-US：安装会在钩子目录遇到什么。foreign 是普通安装会被拒、只有 --force
      // 才会覆盖用户自己写的文件的场景。
      hooks: {
        owned: '此仓库的 Git LFS 钩子已就绪。',
        none: '此仓库没有任何钩子。',
        foreign: '此仓库存在不属于 Git LFS 的钩子，完成配置会覆盖它们。',
      },
      hook_spawn_failed: '无法启动 Git LFS 的检出钩子。',
      remote_missing_object: '服务器缺少某个 Git LFS 对象，该文件无法下载。',
      missing_local_object: '本机缺少某个 Git LFS 对象，无法上传。请先获取该对象。',
      // 同 en-US：失败里没有对象身份，只有批处理请求本身失败。措辞故意含糊：
      // 离线探针造不出真实的鉴权/TLS 拒绝，这个分支就不假装知道是哪一种。
      transport: 'Git LFS 无法连接到服务器。',
      // 同 en-US：实测 rc 128 且文件留在「不存在」状态，工作区列表会把它显示成
      // 一次用户没做过的删除。句子先把这个误读堵住。
      smudge_failed: 'Git LFS 无法把文件替换成真实内容，该文件可能在工作区中缺失。',
      unknown_failure: 'Git LFS 操作失败。',
      plan: {
        ready: '对象已准备好传输',
        nothing_to_do: '本次选择的内容都已在本机',
        empty_scope: '未选择任何文件，因此没有可传输的内容。',
        no_eligible_paths: '所选文件都不是用 Git LFS 存储的。',
        // 同 en-US：实测 git-lfs/3.8.0 下，--include 值里的逗号会被当成两个模式的
        // 分隔符，`[` `?` `*` 会把它变成通配，而且每种错法都返回 0，于是一次混合选择
        // 只会搬走「别的」文件却报成功（--include=c,ma/plain.bin,b2.bin 只搬了 b2.bin）。
        // 反方向也一样：名字里带通配字符会多选，--include=lit?x.bin 连诱饵文件
        // lit2x.bin 一起搬走，仍然报 Complete。引擎直接点名那个文件，因为这条规则
        // 属于引擎知识。建议刻意只留「传输全部」：通配与目录前缀实测时对时错
        // （only* 命中，c,ma*、br[k* 落空，lit?x.bin 多命中一个），提出来只会把用户
        // 引向同样悄悄失败的路。抓取过程见 domain::lfs_fetch::include_addressable。
        unaddressable_scope: 'Git LFS 无法按名称选中文件 {{context}}，因为其文件名含有这几个字符之一（ , [ ? * ）。Git LFS 会把它们读成列表分隔符或通配符，而不是文件名的一部分。未传输任何内容。可改为传输全部文件，但那会包含仓库中的所有内容。',
        // 同 en-US：唯一能搬走这些字节的方案是 push --all，而那会把仓库能达到的
        // 全部对象上传到共享远端，所以答案是拒绝，且措辞不能像出了故障。
        push_oids_unresolved: '本机不掌握某个所选文件对应的 Git LFS 对象，只有上传整个仓库才能发送它。未上传任何内容。',
        // 同 en-US：E_LFS_STALE_PLAN——计划所依据的文件行已与仓库当前报告的不一致。
        // 与 spawn 组一样都是「什么都没发生」的过去式；把「刷新」写成下一步很关键，
        // 因为在推送一侧，正是这次拒绝阻止了波及范围悄悄扩大到没人选过的文件
        // （LFS 推送会把无法识别的路径当作非 LFS 跟踪）。
        stale: '本次传输所依据的文件与仓库当前的实际状态已不一致，因此未传输任何内容。请先刷新仓库状态，重新确认选择，再发起传输。',
      },
      // 同 en-US：SpawnError 的三句都在 git 启动之前被拒，所以都说的是「什么都没发生」。
      spawn: {
        // 实测 git lfs pull --dry-run 返回 127（unknown flag）。预览改由读取结果
        // 拼装，因此这一句只在调用方出错时出现。
        no_dry_run: 'Git LFS 不支持预览该操作，因此未运行任何命令。',
        empty_oid_list: '本次上传没有指定要发送的对象，因此未上传任何内容。',
        // git-lfs 会把缺失的位置参数按「路径」解析，这正是未经校验的远端名会悄悄
        // 不再是远端的原因。
        missing_remote: '本次上传没有可发送对象的远端，因此未上传任何内容。',
      },
      // 同 en-US：E_LFS_NO_REMOTE。刻意不复用 push.no_destination——那句说的是
      // *分支*的远程，在分支面板里一眼就能证伪：这里的分支完全可能有正常的
      // 上游，缺的只是对象库的去处。也与上面的 spawn.missing_remote 区分：
      // 那条是调用方在组装 argv 前的自查，这条是仓库的事实，所以下一步是远程管理。
      push: {
        no_remote: '此仓库没有可供 Git LFS 推送对象的远端，因此未上传任何内容。请先添加远端。',
      },
      // 同 en-US：`git lfs install --local` 被拒绝。刻意不说原因——实测最常见的是
      // git-lfs 拒绝替换它不拥有的 hook（面板随后会提供强制选项），但配置不可写
      // 也走这里，猜一个原因就成了 git-lfs 原话旁边第二段可能错的说法。也刻意不
      // 承诺「什么都没改」：该命令是先写四个 filter 键再看 hook，所以失败可能留下
      // 半套配置，那正是 LocalFilterState::Partial，面板会重读状态而不是相信这句。
      install: {
        failed: '无法为此仓库配置 Git LFS，具体报告见详情。',
      },
      entry: {
        needs_transfer: '需要传输',
        // 同 en-US：对象已在缓存里，但工作区副本可能仍需 smudge，所以不写成「已完成」。
        transfer_not_needed: '对象已在本机',
        content_present: '工作区已是真实内容',
        not_lfs_tracked: '未用 Git LFS 存储',
        malformed_pointer: '指针文件格式不正确，将保持原样',
        missing_local_object: '本机缺少对象，上传会失败',
      },
    },
    log: {
      commit_not_found: '该提交已不可达',
      invalid_path: '路径筛选条件不是合法的仓库路径',
      invalid_regex: '筛选条件不是合法的正则表达式',
      no_start: '请选择日志的起始分支或提交',
    },
    // 同 en-US：Windows 长路径家族。warning 是 rc 0 下的不完整回答——列表缺了条目，
    // 所以它不算成功；blocked 是令命令停止的拒绝。两条共用同一个修复
    // （恢复操作会提议 core.longpaths），句子与动作分开写。
    longpaths: {
      blocked: '有路径超出了 Windows 允许的长度，Git 无法处理，请启用长路径支持后重试。',
      warning: '部分路径超出了 Windows 允许的长度，Git 未能全部读取，此列表可能不完整，请启用长路径支持。',
    },
    merge: {
      failed: '合并失败',
      // 同 en-US：rc 1 且 stderr 为空——git 不写一行字、只用退出码说合并停在冲突上。
      // 冲突是待解决的状态而不是失败的命令，句子说状态并指向冲突横幅。
      stopped_on_conflict: '合并因存在待解决的冲突而停止',
    },
    // 同 en-US：合并提交有多个父，而 `-m` 没有安全默认值（实测 `-m 1` 与 `-m 2` 都 rc 0、
    // 留下的却是不同的那一半），所以引擎宁可拒绝也不替用户选。四句都不带 {{context}}：
    // 它们都在任何命令启动之前触发，父提交数属于选择对话框与详情面板，不属于依赖它才能
    // 读通的标题占位符——占位符没填上会原样显示，比让用户在选项所在处读一个数字更糟。
    merge_pick: {
      needs_choice: '这是一次合并提交，它有多个父提交。请先选择在哪个父提交的基础上应用这些改动。',
      not_a_merge: '该提交只有一个父提交，没有主干可选。请不带主干选项重新执行。',
      mainline_out_of_range: '所选的主干不在该提交的父提交之中。分支可能已被再次合并，请重新选择。',
      mainline_not_positive: '主干序号从 1 开始，不能为零或负数。请从列表中选择父提交。',
    },
    // 同 en-US：git 无法把这个名字解析成任何对象（实测 Not a valid object name）。
    // 与 error.not_found 区分：那句是对象曾存在而现已消失，这句是名字本身就没指向合法对象，
    // 所以句子请用户重新选取。
    object: {
      invalid: '该名称没有指向合法的 Git 对象，请重新选择分支、标签或提交',
    },
    oplog: {
      io: '无法写入操作历史',
      parse: '操作历史已损坏',
    },
    pull: {
      auth_failed: '更新时身份验证失败',
      // 同 en-US：与检出流程共用判定状态，但句子不复用 `checkout.block.*`——那两句写的是
      // 「目标分支」，而更新不切换分支，在用户决定是否允许应用改动文件的那一刻描述一个从未
      // 开始的操作是错的。被挡住的路径在 ApiError.context 里，通用错误行不做插值。
      blocked: {
        local_changes: '你的未提交改动会被本次更新覆盖',
        untracked: '此处的未跟踪文件会被本次更新覆盖',
      },
      conflicting_flags: '这些更新选项不能同时使用',
      failed: '更新失败',
      flags_not_applicable: '这些选项仅适用于合并方式的更新',
      invalid_options: '更新选项无效',
      no_current_branch: '分离 HEAD 状态下没有可更新的分支',
    },
    // 同 en-US：git 在仓库里找不到与该路径表达式匹配的文件（实测 did not match any files）。
    // 被拒绝的路径在 ApiError.context 里，通用错误路径不做插值，句子只说状况不复述路径。
    pathspec: {
      no_match: '仓库中没有文件与该路径匹配',
    },
    push: {
      auth_failed: '推送时身份验证失败',
      detached: '分离 HEAD 状态无法推送',
      failed: '推送失败',
      // 同 en-US：服务端的钩子或分支规则拒绝了推送（实测 pre-receive hook declined），
      // 服务端返回的那行在 ApiError.context 里。本地重试改变不了这个结论，
      // 所以句子说的是规则在哪一侧。
      hook_declined: '该分支受服务端规则限制，远程拒绝了这次推送',
      // 同 en-US：分支没有可推送的远程（实测 No configured push destination.）。
      // 恢复操作会打开远程管理，所以句子只说缺的是哪一半，不复述 git 自己打印的命令。
      no_destination: '该分支还没有可推送的远程仓库，请先添加远程',
      no_head: '没有可推送的提交',
      // 同 en-US：所谓 origin 其实是个普通文件夹，而且它自己就检出着被推的那个分支，
      // 拒绝来自它自身的 receive.denyCurrentBranch 默认值（实测 (branch is
      // currently checked out)）。绝不写成「钩子拒绝」——那会让用户去问一个根本不
      // 存在这条规则的管理员。句子只说他查得到的原因，也不给命令：两个真正的解法
      // （推别的分支、把远程换成裸仓库）都是决定，不是对话框能替他执行的。
      remote_checked_out: '你要推送到的那个仓库正在自己的工作区里检出这个分支，因此不接受更新。请推送其他分支，或把远程改为裸仓库。',
      rejected: '远程存在更新的提交，推送被拒绝',
      // 同 en-US：浅克隆缺历史，远程拒绝了建立在缺失历史之上的提交（实测
      // (shallow update not allowed)）。说的是「缺了什么」而不是协议里的原话——
      // 大多数用户从没主动打过 --depth，只是克隆时接受了那个限制。
      shallow_rejected: '这是一个浅克隆：它的一部分历史从未下载过，而远程不接受建立在这部分缺失历史之上的提交。',
      unsupported_combo: '这些推送选项不能同时使用',
    },
    // 同 en-US：git 因 *.lock 文件挡路而写不了引用（实测 cannot lock ref 'HEAD'）。
    // 与 error.index_lock（索引锁）和 worktree.locked（有意锁定的工作区）区分：
    // 残留的引用锁与并发运行的 git 进程在这里长得一样——git 自己的警告就是这么说的——
    // 所以句子给出两种情形下都安全的那一个操作（不提供删锁按钮，见 Recovery 的说明）。
    ref: {
      locked: '存在挡路的锁文件，Git 无法更新引用，请关闭其他 Git 进程后重试。',
    },
    refname: {
      at_brace: '引用名不能包含 "@{"',
      component_lock: '引用名各段不能以 ".lock" 开头',
      component_start_dot: '引用名各段不能以 "." 开头',
      consecutive_slashes: '引用名不能包含连续的斜杠',
      control_or_space: '引用名不能包含空格或控制字符',
      double_dot: '引用名不能包含 ".."',
      empty: '引用名不能为空',
      forbidden_char: '名称包含引用中不允许的字符',
      invalid: '请输入合法的 Git 引用名',
      leading_dash: '引用名不能以 "-" 开头',
      leading_dot: '引用名不能以 "." 开头',
      lone_at: '引用名不能只是 "@"',
      trailing_dot: '引用名不能以 "." 结尾',
      trailing_slash: '引用名不能以 "/" 结尾',
    },
    remote: {
      empty_url: '请输入远程地址',
      invalid_name: '请输入合法的远程名称',
      invalid_url: '请输入合法的远程地址或路径',
      name: '请输入远程名称',
      not_found: '该远程在此仓库中不存在',
    },
    repo: {
      unborn: '该仓库尚无提交',
      // 同 en-US：与 repo.restricted 分开，因为两句把用户指向相反的方向——「仓库受限」加
      // 「信任此仓库」是在说仓库被查出了问题、点一下就能解决；而审计读不出来时仓库并没有
      // 任何问题，硬说成受限只会让用户去改一个根本不存在的配置项。句式对齐
      // repair.unavailable：只说自己做不到和原因，不指控仓库，也不承诺「信任」能解决。
      audit_unavailable: '本程序未能检查该仓库是否包含可执行的 Git 配置，因此没有执行该操作',
    },
    rebase: {
      failed: '变基未能完成，请先解决冲突或中止变基后重试。',
      // 同 en-US：domain/rebase.rs 的 `RebasePause::label_key`，理由与 `UndoKind::label_key`
      // 一致——判断处于哪种停点靠的是实测标记（`.tmp/r77ground.py`、`.tmp/r77arms`），
      // UI 自己重写一套措辞就得重做一遍实测，漂移的表现为横幅说错状态。写状态不写指引，
      // 与 `gitop.*` 各行一致：指引由横幅按钮承担，对话框另有 `rebase.conflictNote`。
      // editing 一行只说状态，危害交给 Skip 前的确认框，那里用户还来得及说不。
      pause: {
        // `.git/rebase-apply` 存在。这个后端根本不报提交号，而这正是用户会发现的不一致——
        // 其他停点都会点名一个提交，所以这句说清在做什么，而不是留下空白让人猜。
        applying: '变基正在逐个应用补丁。',
        // 有 `stopped-sha`，既没有未合并项也没有 `amend`：序列器停下等人继续——实测最常见
        // 的到达方式是刚暂存完最后一个冲突而还没继续。
        awaiting: '变基已在该提交处暂停，等待继续。',
        conflicts: '变基因冲突停在该提交处。',
        // 破坏性操作守卫唯一依赖的一档：`amend` 只由 `edit` 停点写入（85910 个进行中样本里
        // 0 次命中），所以只有这句可以声称用户正在改提交。
        editing: '变基已暂停，你可以修补该提交。',
      },
      // 同 en-US：与 merge.stopped_on_conflict 分开，因为变基停下要的是「继续变基」的
      // 指引而不是「提交合并」的说法；实测标记是 could not apply <sha> 加 stdout 上的
      // CONFLICT 行。
      stopped_on_conflict: '变基在应用某个提交时遇到冲突而停止，解决冲突后即可继续。',
      // 同 en-US：跳过/中止的拒绝句（`app/session.rs::rebase_step_allows_unrelated_work`），
      // 是兜底而不是常规路径：横幅与「合并冲突」节点菜单会先点名有风险的文件再问，确认后带上
      // ack 发送，所以这句是键盘快捷键、命令面板或 JSON 命令面拿到的东西，而不是那个实测的
      // 「rc 0 也算成功」（`.tmp/r85-skipfacts.log` S3/S5/S6、`.tmp/r84-guardfacts.log`
      // B1/B2）。`{{context}}` 是守卫数出来的行数——这是它唯一能如实说出的量，因为它在写入前
      // 拒绝，且自己不点名路径（点名属于确认框，那边读的是同一份快照）。每句都以出路收尾而不是
      // 只说损失：用户需要知道这些改动怎么处理，而会询问的两条路径都点了名，拒绝就不会走成死路
      // （`branch.not_merged` 是第 85 轮关于「只会拒绝的文案」的教训）。
      skip_drops_unrelated_work:
        '跳过这个提交会丢弃 {{context}} 处与冲突解决无关的未提交改动，而 Git 会一边丢弃一边报成功。这些内容无法恢复。请先完成或暂存这些改动，或改用横幅里的「跳过」，它会点名这些文件并先问你一次。',
      abort_drops_unrelated_work:
        '中止本次变基会丢弃 {{context}} 处与冲突解决无关的未提交改动，而 Git 会一边丢弃一边报成功。这些内容无法恢复。请先完成或暂存这些改动，或改用横幅里的「中止」，它会点名这些文件并先问你一次。',
    },
    // 同 en-US：Recovery::action_key 的每个按钮一个标签，外加 recovery.none——
    // 没有安全的自动修复时，对话框用这句代替按钮（锁类 arm 拒绝删 git 警告可能被占用的锁，
    // 所以「无动作」是契约而不是漏掉的标签）。祈使句、够短：这些文案渲染成对话框按钮。
    recovery: {
      // 同 en-US：配置修复写入并读回后引擎报的那句（`ConfigRepair::message_key`，
      // domain/repair.rs）。用过去式、不给命令：修复已经做完，紧接着的重试是对话框
      // 自己走的下一步，不该由这句话来承诺。
      applied: {
        // `core.longpaths` 写的是这个仓库自己的 config，所以说「本仓库」而不是「Git」。
        longpaths: '已为本仓库启用长路径支持',
        // `safe.directory` 条目：用户对 git 归属拒绝的回答，说成 git 现在的状态，
        // 而不是说在用户家目录下改了某个文件。
        trusted: 'Git 现在信任此仓库',
      },
      // 同 en-US：Recovery::CloneFromOrigin，设计里「运行 fsck · 重新克隆」那一对的后面
      // 一半（2.10.4）。标签只说「新副本」，绝不说「修复」：克隆是往新目录里写，损坏的
      // 那个目录原样留着，承诺修好用户眼前这个仓库就是假话。损坏目录的路径和「手工挪
      // 改动」的提醒都在对话框正文里（`failure.scanDamagedCanReclone`），找不到 origin
      // 的降级也在正文里说清——按钮标签装不下这些。
      clone_from_origin: '从远程重新克隆一份新副本',
      // 同 en-US：一次完整性扫描的结论（`FsckVerdict::message_key`，domain/repair.rs）。
      // 扫描按定义只读，所以这四句都不提供修复动作：对话框把它们各自配上手动步骤，
      // 其中只有 corrupt 是需要行动的。不可达对象明确不算损坏——那是提交、reset
      // 或 gc 周期本来就会留下的东西，说成损坏会骗人去修一个健康的仓库。
      // unclassified 是诚实的第四种答复（与 recovery.none 同一立场）：扫描跑了但
      // 输出对不上任何实测标记，原始报告才是内容，说「健康」就是猜。
      fsck: {
        clean: '仓库完整性检查未发现损坏',
        corrupt: 'Git 无法读取该仓库的部分对象，历史可能不完整',
        unclassified: '仓库完整性检查返回了本程序无法理解的答复',
        unreachable: '有些对象已不被任何分支引用，这属正常，无需修复',
      },
      // 同 en-US：对话框会先单独确认并逐一点名受影响路径（Recovery::is_destructive），
      // 所以标签直说删除，不弱化成普通的重试。
      discard_untracked_and_retry: '删除未跟踪文件并重试',
      // 同 en-US：这是唯一会下载不定量历史的修复。它不销毁任何东西，所以没有确认框来
      // 解释代价，代价只能由标签自己说清楚；它打开的任务中心那一行是可以取消的。
      fetch_unshallow: '下载缺失的历史',
      install_lfs: '安装 Git LFS',
      none: '该故障没有安全的自动修复方式',
      open_conflict_resolution: '解决冲突',
      // 同 en-US：打开的通知同时提供「继续」和「中止」两个动作，标签说的是导航过去。
      open_operation_status: '查看操作状态',
      open_remote_setup: '管理远程仓库',
      // 同 en-US：标签说的是它打开的页面，不是修复结果。用哪个程序签名、用哪把密钥、
      // 用哪种格式，都只能由用户自己决定；「本次不签名」在提交面板上，那里才是还握着
      // 这条未发出提交的地方。
      open_signing_settings: '打开签名设置',
      pull_then_retry: '先拉取再推送',
      // 同 en-US：分类目录里唯一的瞬时原因（磁盘满，在 git 之外解决），标签就是重跑同一条命令。
      retry_same_command: '重试',
      retry_with_auth: '使用新凭据重试',
      // 同 en-US：打开指纹对话框，动作就是核对指纹，换过的密钥绝不自动重新接受。
      review_host_key: '核对主机密钥',
      // 同 en-US：fsck 按定义只读，是设计里「运行 fsck · 重新克隆」配对中安全的一半，
      // 标签说的是检查而不是修复。
      run_fsck: '检查仓库是否损坏',
      set_config_and_retry: '应用建议的设置并重试',
      set_identity: '设置提交身份',
      stash_then_retry: '贮藏改动并重试',
      trust_repository: '信任此仓库',
    },
    // 同 en-US：E_REPAIR_UNAVAILABLE（ports/mod.rs）——这个仓库的操作通道做不了配置修复和
    // 完整性扫描。与 config.failed、config.repair_refused 分开，因为两者都不成立：读没失败，
    // 也没被拒；用户需要知道的是这个按钮在这里点不动，而不是它点了没生效。
    repair: {
      unavailable: '本程序无法检查或修复此仓库，因为为它提供 Git 操作的组件不具备这些能力',
    },
    reset: {
      failed: '重置未能完成，请刷新查看当前状态。',
      // 与英文侧同一条拒绝（`app/session.rs::hard_reset_allows_dirty_work`），同一
      // 「兜底而非正常路径」立场：提交列表与 reflog 对话框会点名风险文件并先确认，
      // 再带确认位发命令；这句是快捷键、命令面板与 JSON 命令面在实测的「rc 0 报成功」
      // 之外唯一能拿到的提示（`.tmp/r93-resetguard/probe.log` A2/A3/A9：未暂存修改被
      // 还原、暂存的新文件消失且无任何引用指向其对象、进行中的合并被丢弃——git 只打
      // `HEAD is now at …`）。`{{context}}` 是守卫数出的行数；点名归确认框。结尾落在
      // 出路而不是损失上（第 85 轮教训）。
      // 更正（第 90 轮）：与英文侧同改——快捷键与命令面板对盘都没有 reset 车道，
      // 且两个对话框在按下 OK 后恒带 `ack: true`，守卫只拒未确认的请求，因此 UI
      // 车道拿不到这句；真正可达的是 JSON 命令面（`ack: false`）与确认到派发之间
      // 状态漂移的窗口。渲染它的通用错误 toast 自同轮起传入 `{{context}}`
      // （`lib/repoOps.ts::messageParamsOf`），库存清单钉在
      // `lib/__tests__/errorContextInterpolation.test.ts`。
      hard_drops_work:
        '在此硬重置会丢弃 {{context}} 项尚未提交的已跟踪修改，而 git 会在丢弃的同时报告成功，没有任何东西能找回它们。请先暂存或提交这些修改，或从提交列表／reflog 执行重置——那两处会点名这些文件并先征求确认。',
    },
    // 与英文侧同义：每条都要说明「本来会发生什么」，而不是只说操作失败。
    restore: {
      // 同英文侧：这是「不是出错，只是没选中」的兜底文案（对话框本来就禁用了按钮），
      // 所以说的是下一步做什么，而不是报错。
      nothing_selected: '请至少选择一个要从该提交取回的文件',
      missing_in_commit: '该提交不包含这个文件',
      not_a_file: '该名称在该提交中是目录或子模组，不是可单独取回的文本文件',
      blocked_unmerged: '该文件仍有未解决的冲突，取回会丢弃你的冲突解决结果。',
      blocked_untracked: '该位置的文件未被 Git 跟踪，取回会直接覆盖且无法撤销。',
      // 同英文侧：说的是用户在文件管理器里看到的景象（本该是目录的位置放了个文件），
      // 且不承诺任何可恢复性——那个文件从未进入对象库，没有副本可指。
      blocked_occupied_directory: '该名称本应是目录，但当前位置是一个文件；取回会删除该文件。',
      // 同英文侧：这一句被禁止说两件事——「没有改动任何文件」（实测邻居文件已被改写）
      // 和任何听起来像撤销的话（本车道不移动引用，2.9.4 的撤销无据可依）。
      incomplete: '取回未能完成，部分文件可能已被替换。此操作无法撤销，请刷新查看当前状态。',
    },
    reword: {
      failed: '无法修改提交信息',
    },
    rollback: {
      conflicts_blocked: '请先解决冲突再回滚',
      nothing_selected: '请至少选择一个要回滚的文件',
    },
    // 同 en-US：git 无法把该名字读成一个版本（实测 unknown revision or path not in
    // the working tree）。与 compare.unknown_revision 区分：那句是比对前的解析失败，
    // 这句是命令发出后 git 自己的拒绝。
    revision: {
      unknown: 'Git 在本仓库中找不到该版本或路径',
    },
    revert: {
      // 同 en-US：错误码沿用 E_PATHSPEC_NO_MATCH（条件确实是「路径表达式在目标里没命中」），
      // 但句子不能复用 pathspec.no_match——那句说的是「仓库里没有文件与该路径匹配」，
      // 而这里文件明明存在，只是这个提交没碰它。照抄会把用户支去改一个没坏的路径。
      no_file_changes: '该提交没有改动所选文件中的任何一个',
      // 同 en-US：来自应用层（app/session.rs 的 revert），日志菜单不会触发，
      // 属于调用方同时要了两件互斥的事；句子说清该放弃哪个选项，而不是报内部参数名。
      no_commit_with_paths: '按文件还原只会把改动留在暂存区。要还原后不提交，请先取消文件选择。',
      // 同 en-US：E_MERGE_PICK_REFUSED 来自应用层（app/session.rs 的 revert）。按文件还原
      // 这条路径只会拿第一个父提交做比对（domain/revert.rs 把 --first-parent 钉死了），
      // 所以这里接受主线选择就等于在弹窗里答了「父 2」却按「父 1」执行。句子说明机制本身，
      // 不说「参数无效」——用户挑父提交这件事本身没有错。
      mainline_with_paths: '按文件还原始终与提交的第一个父提交比对。要改用其他父提交，请先取消文件选择。',

      failed: '无法还原该提交',
      // 同 en-US：git 给还原停止的是自己的一句话（实测 "could not revert <sha>"，
      // CONFLICT 行在 stdout），还原停下发「继续还原」的指令才对，不能拿变基的话
      // 覆盖——与 rebase.stopped_on_conflict 区分开 merge.stopped_on_conflict 同理。
      stopped_on_conflict: '还原在应用某个提交时遇到冲突而停止，解决冲突后即可继续。',

      // --- 按变更块还原（domain/hunk_revert.rs）--------------------------------
      // 与 en-US 同源：下面五条刻意不复用 unstage.rename / gitlink / new_file / binary 与
      // stage.whitespace_display_mismatch。
      // 诊断完全相同，但那几句都以「请改为取消暂存整个文件」收尾——用户点的是「还原此
      // Hunk」，这句把他支到了另一条命令上；unstage.rename 更离谱，它让一个从没说过自己
      // 暂存过的人去取消暂存；whitespace 那句结尾的「暂存区未发生任何变化」在本车道根本是
      // 假的（这里写的是工作区）。规则写在 stage.binary 的注释里：补救不同，键就必须不同。
      // 因此每条只说这一层确实存在的出口（外部编辑器、整文件回滚），没有确定出口就只说
      // 事实，不编按钮（D32）。
      // RevertRefusal::Rename：重命名成对，面板上被删掉的行属于旧名字，在当前名下按行
      // 重建 HEAD 无法让这层配对保持一致。只给编辑器这一条出口：回滚重命名行只会替换掉
      // 两个名字之一的内容，正是本拒绝要避开的一半配对，承诺它等于把同一个错误放大一号（D32）。
      rename: '该文件被重命名过，这份 Diff 移除的行属于它的旧名字，无法按变更块逐块放回。请自行编辑这些行。',
      // RevertRefusal::Gitlink：子模块记录的是一个提交而非 blob，这一层任何粒度都没有
      // 行可选，面板此处也不画变更块；只说事实——说某个整文件出口等于承诺这块面板开不了的操作。
      gitlink: '该路径是子模块，记录的是提交而非文件行，这里没有可还原的变更块。',
      // RevertRefusal::NewFile：没有 HEAD 一侧，任何 hunk 都没有「-」那一半。
      new_file: '该文件还没有已提交的版本，它的行没有"来自何处"可还原。请直接编辑掉不想要的行。',
      // RevertRefusal::NonText：与暂存两条道同一嗅探（前 8000 字节含 NUL / 超大），
      // 但不带上它们那句「请改为取消暂存整个文件」——这一行的整文件出口是回滚，不是取消暂存。
      binary: '该文件是二进制或过大，无法逐行比较，这里没有可还原的变更块。',
      // RevertRefusal::WorktreeMissing：不复用 unstage.*，也不说「找不到文件」——文件本该
      // 就是缺失的，点这一行做不到的是把行还原到一个不存在的底本上。句子直接点名能把
      // 文件取回来的那条命令（回滚），而不是含糊的「还原整个文件」——「还原」在本应用里
      // 指的是按提交还原（context.revert），会指错方向。
      worktree_missing: '该文件已在磁盘上删除，这里没有可还原的行。请改为回滚该文件把它取回。',
      // 同 en-US：模块选择拒绝而不是近似（一个 \r 会重排所有行，非严格 UTF-8 会用
      // U+FFFD 改写字节），所以文案不能承诺"再试一次"。给出两条都不动其它字节的出口；
      // 整文件那条点名"回滚"而不写"还原整个文件"——回滚按字节替换、不走行模型，正做到
      // 本车道做不到的事，而"还原"在本应用里是按提交的意思。
      lossy_bytes: '该文件的换行符或字节无法被逐行写入原样还原，此变更块已保持不动。请回滚整个文件（会连同其它改动一起丢弃），或自行编辑这些行。',
      // 与 en-US 同源：stage.whitespace_display_mismatch 说的是同一个分块问题，但结尾是
      // 「暂存区未发生任何变化」——本车道写的是工作区，那句关于后果的话在这里是假的。
      // 修复动作只作描述、不抄菜单名，理由与 stage.ts 相同：该选项名已有两处权威来源。
      whitespace_display_mismatch: '当前的空白处理会隐藏该文件的部分变更，屏幕上的变更块与本次写入所依据的变更块并不一致，文件未作任何改动。请把空白处理改为不忽略后重新选择。',
      // 同 en-US：这种状态下菜单项是禁用的，能读到这句说明请求发出后选择丢了（快捷键路径）。
      // 措辞是指引不是指责，也不能写成「没有可还原的内容」——文件确实有改动。
      empty_selection: '尚未选中变更块。请先选中要还原的行。',
      // 同 en-US：与 stage.stale_selection 不同，那句把原因归给暂存区，而本车道重算的是
      // HEAD 与工作区的差异、根本不读索引——动过的可能是 HEAD（面板开着时提交或拉取了一次）。
      // 同一诊断、不同责任方，所以另起一键；两句共有的补救（先刷新）也写进来。
      stale_hunk: '该文件的变更块已与屏幕上显示的对不上，未做任何还原。请刷新 Diff 后重新还原。',
      // 同 en-US：与 stage.stale_selection 不同，那句数的是"已离开历史的选中提交"，
      // 这里是同一个 hunk 下标指向了别的文本，所以补救是刷新，不是重新选择。
      stale_view: '此 Diff 计算之后文件在磁盘上已变化。请刷新 Diff 后重新还原。',
      // 同 en-US：这是兜底分支，且刻意不按成功播报——一次没改动任何字节的写入如果弹绿色
      // 成功提示，会教会用户"这一行对它没碰的 hunk 也管用"。
      changed_nothing: '还原此变更块后文件与现在完全一致。',
    },
    session: {
      path_not_changed: '该文件在磁盘上没有发生变化',
    },
    settings: {
      future_schema: '设置文件由更高版本写入，当前版本无法读取',
      config_dir: '设置与操作日志',
      logs_dir: '应用日志',
      cache_dir: '缓存',
      io: '无法读取或写入设置文件',
      parse: '设置文件不是合法的 JSON',
      // 不写具体区间：区间是 Rust 常量（ZOOM_*、CONTEXT_LINES_*），通用错误路径不做插值，
      // 句子只指向能显示区间的那个控件。
      context_range: '该上下文行数超出差异设置允许的范围。',
      zoom_range: '该缩放比例超出外观设置允许的范围。',
      // 与 en-US 同源：这两个命令动的是目录，不能回 `settings.io`（「无法读取或写入设置
      // 文件」）——用户要的是打开一个文件夹，句子却在讲一个他没提过的文件，只会让人回去
      // 找坏掉的设置文件。
      dir_unwritable: '该文件夹无法创建，因此打不开。',
      // 同 en-US：文件管理器自己启动失败，与 `tools.launch_failed` 分开，否则会误导用户
      // 去「外部工具」设置页修一个不在那里配置的东西。
      launch_failed: '无法打开文件管理器',
      // 与 en-US 成对：`read_settings_document` 在分配内存前就按 SETTINGS_DOCUMENT_MAX_BYTES
      // 拒读，所以这句话讲的是文件体积这个事实，而不是"文件坏了"——文件完好，只是这个版本
      // 不读这么大的设置。`{{context}}` 是引擎给的「实际 > 上限」两个数，都由
      // `format_document_size` 格式化，因此这里不写任何具体数值。
      // 句子只说事实与保证，不列操作：它的两个读者都已经把操作做成按钮——横幅
      // （`components/shell/SettingsDocumentBanner`）与设置对话框的错误行（底部就有导入 /
      // 恢复默认）。散文里再列一遍，同一屏上就出现了两份互相可能漂移的"该做什么"。
      over_cap: '设置文件超出这个版本可读取的大小（{{context}}）。你的文件没有被改动。',
    },
    stage: {
      failed: '暂存内容未能修改，暂存区没有变化。',
    },
    // 与 en-US 块成对（2.9.2，`session.rs three_way_read` / `three_way_stage`）。
    // 五个 unavailable 分支刻意只用一套说法：读侧把它渲染成分栏上方的横幅，写侧把它
    // 抛成错误，而"这个文件是二进制"不该有两种说法各自漂移。与上面的 unstage 家族一样，
    // 每句都说明文件是什么形态、以及哪条路走得通——这个视图绝不会自己退化成整文件暂存。
    // 句子都不写具体数值：上限是 Rust 常量（LARGE_FILE_BYTES、MAX_MYERS_LINES、
    // MAX_MYERS_EDIT_DISTANCE），通用错误路径不做插值，这里再写一遍就成了第二个事实源，
    // 阈值一调就说谎了。
    staging: {
      threeway: {
        // 子模块记的是提交指针，三侧都读不出字节，也就没有可交接的行。
        gitlink: '该路径是子模块，记录的是提交而非文件内容。请对整个子模块执行暂存。',
        // 在进入对齐器之前就被拒，是分栏横幅里最常见的一句。
        binary: '该文件是二进制文件，没有可在版本间交接的行。请对整个文件执行暂存。',
        // 超出文本界面能呈现的体积（2.9.2 选择明确拒绝而非退化：这个视图没有可退到的
        // 粗粒度并排对比）。
        oversized: '该文件过大，无法逐版本展示。请在差异查看器中查看，或对整个文件执行暂存。',
        // 没有 HEAD 意味着左栏根本没有可比对的仓库版本，而不只是"没暂存东西"——说后者
        // 既不对，还会诱导用户重试。
        no_head: '该仓库还没有任何提交，没有可供比对的仓库版本。请对整个文件执行暂存。',
        // 该文件归冲突编辑器管：它的三栏是另一组三元组（我方/基线/对方），
        // 沿用同样的左右读法会是误导（2.10 与 2.9.2 的栏序互为镜像）。
        unmerged: '该文件仍有冲突待解决，各版本尚未确定。请先解决冲突。',
        // 对齐器自身的保护：文件是文本且未超体积上限，但两处改动相隔太远，
        // 无法诚实地对齐（2.9.2 拒绝给出自己都无法担保的对齐结果）。
        too_large: '这两个版本相差的行过多，无法可靠对齐，因此未暂存任何内容。请对整个文件执行暂存。',
        // 读取分栏与写回之间索引或工作区发生了变化：屏幕上的选择已不再是对该文件的完整切分。
        stale: '读取各版本后该文件又发生了变化，屏幕上的选择已与它不符。未暂存任何内容——请刷新比对后重新选择。',
      },
    },
    stash: {
      empty_scope: '所选文件都没有本地改动，因此不会贮藏任何内容',
      failed: '贮藏操作失败',
      // 同 en-US：暂停状态的细节在 ApiError.context 里，通用错误路径不做插值，
      // 所以句子列出所有可能的暂停操作，而不是只说当前那一个。
      in_progress: '请先完成或中止正在进行的合并、变基、拣选或还原，再执行贮藏',
      invalid_selector: '请输入形如 stash@{0} 的贮藏条目',
      // 两个开关都是用户自己勾的，句子说清是哪两个冲突，不指责任意一个。
      keep_index_conflict: '「保留暂存改动」不能与「只贮藏选中文件」同时使用',
      not_found: '该贮藏条目已不存在',
      // 与贮藏面板的 `stash.empty`（「贮藏列表为空」）分开：那句描述列表为空，
      // 这句说明本次贮藏没有可收拢的改动。
      nothing_to_stash: '没有可贮藏的本地改动',
      // 与 en-US 同：「改名」出口的三种拒绝（app/session.rs `stash_rename_and_apply`、
      // adapters/git2.rs `rename_worktree_paths`）都意味着什么都没动、条目仍在列表里，
      // 所以三句都以「没有发生什么」开头；具体是哪个文件被卡住在 ApiError.context
      // 里，通用错误路径不做插值，因此句子不写路径也不写数量。
      // `rename_conflict` 是计划过期（挡路的文件被移走、目标名被占、源文件其实已被跟踪），
      // 出路是界面重新展示的那份新清单；`rename_failed` 是操作系统拒绝，出路在仓库之外，
      // 所以那句直接说出用户真能处理的两种原因；`rename_no_room` 是文件夹里腾不出
      // 可用名（带后缀的同名兄弟文件连编号的一排都被占了），重试不会改变任何事，
      // 出路是用户自己在文件夹里腾个名字出来。
      rename_conflict: '挡路的文件在改名之前发生了变化，因此没有改名，贮藏条目仍在列表中',
      rename_failed: '文件无法改名，贮藏条目未被应用。可能有程序正占用其中一个文件，或它是只读的。',
      rename_no_room: '挡路的文件一个都改不了名：可用的名字都被占用了。请在你的文件夹里删除或重命名其中某个文件，然后重试。',
      // 与 en-US 同：贮藏「先应用了已跟踪改动、随后拒绝恢复未跟踪那一半」的三种挡路形状，
      // 一个形状一句，理由见 domain/stash.rs::restore_partial_message_key——句子里可操作
      // 的那半要说清「移开什么」，而只有文件形状能点名条目自己的文件。
      // 三句都给两步出路，这是量出来的不是保险话：`.tmp/r82b-mixed.log` H2 表明只清开
      // 障碍直接重试仍会失败（「Your local changes to the following files would be
      // overwritten by merge」），`.tmp/r82c-remedy.log` L/M/N/O 表明只提交、只再贮藏一次、
      // 只撤销、改用 apply 四种单步出路全都照旧被拒；而 `.tmp/r82d-sequence.log` S/R 量到
      // 「先提交再移开」与「先撤销再移开」都是 rc 0、两半都恢复、条目被正常删掉。
      // 提交排在撤销前面，因为它不可逆性更低；句子明说为什么单重试不够，因为用户刚看着
      // 一次重试失败。不做插值：障碍路径在 ApiError.context 里，通用错误路径原样打印。
      restore_partial_file: '该条目仍在贮藏列表里。它对已跟踪文件的改动已经应用，但它的未跟踪文件没能恢复，因为你的文件夹里这个名字已经被占用。要收尾，请先提交或撤销刚才应用的这些改动，并把挡路的那个文件移开，然后再应用一次该条目——单独重试会失败，因为刚才应用的改动现在也挡在路上。',
      restore_partial_dir: '该条目仍在贮藏列表里。它对已跟踪文件的改动已经应用，但它的未跟踪文件没能恢复，因为要建目录的位置上现在是一个文件。要收尾，请先提交或撤销刚才应用的这些改动，并把那个文件移开，然后再应用一次该条目——单独重试会失败，因为刚才应用的改动现在也挡在路上。',
      restore_partial_unnamed: '该条目仍在贮藏列表里，它的一部分已经应用，其余部分没能恢复，而 git 没有说明是什么挡在路上。请查看刚才应用的这些改动，为条目还想写入的内容腾出位置，然后再应用一次该条目。',
    },
    status: {
      failed: '无法检查工作区是否有改动',
    },
    submodule: {
      parse_key_without_section: '.gitmodules 文件中有一个配置项写在第一个 [submodule] 段之前',
      parse_unterminated_section: '.gitmodules 文件中有一个段名缺少结尾的 "]"',
      parse_unterminated_quote: '.gitmodules 文件中有一个带引号的值缺少结尾的引号',
      parse_invalid_key: '.gitmodules 文件中有一个 "=" 前面没有配置项名称',
      parse_invalid_escape: '.gitmodules 文件使用了 Git 配置不允许的反斜杠转义',
      parse_missing_name: '.gitmodules 文件中有一个 [submodule] 段缺少名称',
      parse_missing_field: '.gitmodules 文件中有一个子模块未设置 path',
      parse_invalid_path: '.gitmodules 文件中有一个子模块路径不在仓库目录内',
      parse_duplicate_path: '.gitmodules 文件中有两个子模块指向同一路径',
      parse_record: 'Git 返回了当前版本无法解析的子模块状态',
      // 与英文一致：这些 key 来自 classify_submodule_error，按 git 自身的 stderr 关键词分类，
      // 带路径的原始报错在 ApiError.context 里，所以句子只说用户能做的修复。
      unconfigured: '该子模块在 .gitmodules 中没有对应条目，没有可克隆的地址。请补上映射，或移除已记录的目录。',
      missing_url: '.gitmodules 中该子模块的条目缺少 url 配置，请补上地址后重试。',
      commit_missing: '该子模块记录的提交已不存在于其远程，无法获取。请在父仓库中更新所记录的提交。',
      transport_blocked: 'Git 拒绝从本地目录克隆子模块。请改用 http:// 或 ssh:// 提供子仓库，或自行克隆。',
      path_not_found: '该路径下已没有记录的子模块，请刷新列表查看最新状态。',
      not_initialized: '该子模块尚未初始化，内容还没克隆下来，请先初始化再重试。',
      already_registered: '该路径已经有子模块，不能重复添加，请换一个路径。',
      // 与英文一致：这三条是 `submodule update --init --checkout` 在子模块侧被拒的情形。
      // 实测 git 拒绝后子模块分毫未动（.tmp/probe36.log V_pending_dirty_worktree 保住了
      // HEAD 也保住了改动），所以句子可以肯定地说「什么都没丢」；而「强制」是唯一的杠杆，
      // 它的代价写在确认对话框里，不写在这里。
      child_dirty:
        '该子模块有未提交的改动，Git 因此拒绝移动它的检出，而改动仍然在。只有在你确实想丢弃它们时，才用「强制」再次更新。',
      child_untracked:
        '该子模块此处有一个未跟踪文件会被检出覆盖，Git 因此拒绝检出，该文件仍在磁盘上。它不存在于任何提交中，「强制」会把它彻底删掉——请先打开该子模块处理它。',
      child_blocked:
        '该目录中已有文件，Git 不会把子模块克隆进去。Git 没有动这些文件；请清空或移走该目录后重试。',
      clone_failed:
        '该子模块克隆失败，内容未获取。原因见下方：仓库改名、没有访问权限，或网络不通。本仓库的其他部分未受影响。',
      path_empty: '请输入子模块目录在仓库内的相对路径。',
      path_option_like: '子模块路径不能以短横线开头，请换一个目录名。',
      path_absolute: '子模块路径相对仓库根目录，请去掉开头的斜杠或盘符。',
      // 与英文一致：这一组是路由/会话层的可用性状态，不是 git 的失败。刻意不复用
      // worktree.unavailable——两条车道在野外会各自坏掉，用户按的是子模块按钮，
      // 却看到一句关于工作树的话，等于什么都没说。
      unavailable: '子模块操作需要 Git 命令行，而本次启动未提供该程序。上方列表仍反映仓库当前状态。',
      selection_empty: '请先至少选中一个子模块。本程序不会在空选择的情况下对整个仓库执行更新。',
      // 与英文一致：fold_submodule_config 在 git 未按 -z 分帧返回时判定为不可解析。
      // 内置面板不可能触发它，触发即说明调用被改坏了；此处显示空列表会被读成
      // 「没有已登记的子模块」，也就是「没有任何东西过期」。
      config_framing: 'Git 以当前版本无法解析的格式返回了子模块配置，因此过期标记不可用。未改动任何子模块。',
    },
    // 与 en-US 一致：Update Project（domain/update.rs，DESIGN.md 2.9.7）按「贮藏 → 更新 →
    // 恢复 → 清理」的每条腿各占一个 key——各段失败留下的仓库残局不同，用户的下一步也
    // 不同。原始细节（贮藏 selector、git 的 stderr、逐分支的跳过原因）照旧经
    // ApiError.context 呈现，句子一律不做插值。
    sync: {
      update: {
        // 贮藏这一步就失败，整个流程没有开始——只有这个失败能如实承诺「什么都没动」。
        park_failed: '无法贮藏本地改动，更新未开始。未获取、未合并、未变基，也未删除任何分支。',
        // 与普通的 branch.protected 拒绝不同：这句可能在改动已被贮藏之后才出现，
        // 因此不能宣称什么都没发生：更新未执行，已贮藏的改动仍留在原处。
        protected_refused: '入站目标分支受保护，「重置到远程」的更新被拒绝。更新未执行；若改动已被贮藏，仍保留在贮藏条目中。',
        // 两段同时失败：更新没落地，贮藏也没能放回。绝不能写成改动丢了——条目还
        // 活着，在贮藏面板里就能看到。
        pull_failed: '更新被拒绝，已贮藏的改动也没能放回。改动仍保存在贮藏条目中；仓库未发生变化。',
        // 预览与执行两半共用一个 key，所以句子不断言更新跑没跑，只把「已删除分支」
        // 这半标记为可能不完整；清理被拒从来不是命令本身的失败，这也是它只是 key
        // 而非错误码。
        prune_unavailable: '无法向 Git 查询哪些远程跟踪引用已过期，本报告中关于已删除分支的部分可能不完整。',
        skip_current: '该分支是当前检出的分支，因此保留',
        // 只做标题：「尚未完全合并」与「被其他工作树使用」各自带着自己的引擎 key
        // 出现在详情里，两者修法不同，标题猜哪一个原因都是掷硬币。
        skip_delete_failed: 'Git 拒绝删除该分支，因此将其保留；拒绝原因见详情',
        skip_protected: '该分支在受保护分支列表中，因此保留',
        // checkout.stash_kept 在更新流程里的孪生条目，刻意不复用：那句以「已切换
        // 分支」开头，而这里用户没有换分支（是分支自己动了），「已更新」才是诚实的开头。
        stash_kept: '已更新，但贮藏的改动未能放回，仍保留在贮藏列表中',
      },
    },
    tag: {
      create_failed: '无法创建该标签',
      delete_failed: '无法删除该标签',
      exists: '同名标签已存在',
      not_found: '该标签已不存在',
    },
    tools: {
      diff_tool: '外部 Diff 工具设置',
      external_editor: '外部编辑器设置',
      not_configured: '此操作尚未配置外部工具',
      // 与 template_invalid 区分：模板本身没问题，是当前这个动作拿不到模板要的那个文件。
      role_missing: '外部工具需要的某个文件在本次操作中并不存在',
      // 与 en-US 同义：暂存读取的两条拒绝（`external_tools.rs::read_source` 工作区臂）。
      // 拆成两句而非合并成「打不开」，因为下一步不同：链接或目录是路径本身不对（换个程序
      // 打开），超大文件是路径对但尺寸读不了。两句都把路径放进 `context`；超大那句按其它
      // 读取闸门既有的 `path: measured / allowed bytes` 形状带尺寸对，支持日志里看不出是
      // 哪道闸门拒的也能读到同一句式。
      staged_not_file: '该路径不是普通文件，外部工具没有可打开的文件内容',
      staged_oversized: '该文件超出本应用读取的大小（{{context}}），外部工具未启动',
      template_invalid: '工具命令模板不可用',
      name_unsupported: '工具程序名称无法安全启动',
      merge_tool: '外部合并工具设置',
      launch: '外部工具无法准备就绪',
      launch_failed: '外部工具命令无法启动',
      terminal: '外部终端设置',
    },
    // 同 en-US：`undo.checkout` … 是路由器撤销列表携带的 UndoKind 标签（label_key）；
    // 错误 arm（`undo.no_change`、`undo.nothing`、`undo.stale`、`undo.unavailable`）
    // 的文案与 UI 侧判定文案一起放在 undo 命名空间里。
    undo: {
      no_commit: '该操作没有可返回的提交',
      root_commit: '初始提交无法以这种方式撤销',
    },
    // 行级取消暂存（2.9.1 写入档，`session.rs unstage_lines`）。每句的职责相同：
    // 只拒绝、绝不退化成整文件取消暂存，所以各自说出这一行的形状与真正可行的操作。
    // 每个产生点都把路径放进 `context`，但句子不引用它：通用错误路径不做插值，
    // 而且差异标签上已经写着是哪个文件。
    unstage: {
      // `FileDiff` 会嗅探两侧，二进制/超大内容没有可信的行边界，
      // 在不可读的字节上做投影无法说明自己删掉了什么。
      binary: '该文件是二进制或过大，无法逐行比较。请改为取消暂存整个文件。',
      // 与 `commit.conflicts_blocked`、`rollback.conflicts_blocked` 同一姿态：
      // 冲突解决前该文件归冲突编辑器管。
      conflicts_blocked: '请先解决冲突再按行取消暂存',
      // 子模块记录的是一个提交而非文件内容，HEAD 与索引两侧都读不到字节，
      // 没有可选的行。
      gitlink: '该路径是子模块，没有可取消暂存的文件行。请改为取消暂存整个子模块。',
      // 新增文件没有 HEAD 一侧，「去掉这些行引入的内容」无从去掉。
      new_file: '该文件是新增的，所有行一起被加入。请改为取消暂存整个文件。',
      nothing_selected: '请至少选择一个要取消暂存的变更行',
      // 打开这份差异与点击之间，这一行已不再是暂存行。
      nothing_staged: '该文件已没有暂存内容。请刷新变更列表查看当前状态。',
      // 重命名的两侧是两个路径，单路径的行定义无法表达（2.9.1 §1.3）。
      rename: '该文件被重命名，无法逐行取消暂存。请改为取消暂存整个文件。',
    },
    // 应用自身更新（DESIGN.md 4.11「更新与集成」），由 `src-tauri/src/update.rs` 发出。
    //
    // 分三组，因为用户在三处问的不是同一个问题：「为什么不问」（hold.*）、「问了之后
    // 怎样」（check.*）、「能不能装到我这台机器上」（delivery.*、install.*、
    // suppsessed.* → 见下）。每句都说明原因与下一步，且都不指责用户——只有两件事是他们
    // 自己造成的（关闭检查、跳过版本），措辞要写成他们的选择而不是故障。
    update: {
      // 同一个暂存槽不能同时容纳两次下载（见 `Lane::claim_download`）：后一个会校验自己
      // 的字节，然后悄悄覆盖前一个。
      busy: '已有一个更新正在下载，请等它完成，或重启应用后重试',
      // `update.check` / `update.install` / `update.suppressed` 只是这三组对应的
      // ApiError *code*，永远不会交给 i18next，因此这里是分组对象而非句子。
      check: {
        // 服务器应答了，但它签名的内容与它公布的版本对不上。措辞是「我们拒绝安装」：
        // 该发布可能只是打包错了，但两种情况下应用都不会运行它，而「下载失败」会诱导一次
        // 注定再次失败的重试。
        signature: '更新的签名与其公布的版本不一致，未安装',
        // 这个版本发布时没有带上可用的更新通道。这是发布侧的问题，句式因此点明缺的是哪一侧。
        misconfigured: '当前版本发布时未配置有效的更新地址',
        endpoint_error: '当前版本发布时携带的更新地址无法使用',
        // 通用网络答复。刻意不放 reqwest 的调试串：原始错误走「显示详情」
        // （`ApiError.context`）。
        network: '无法连接更新服务器，请检查网络后重试',
        // 服务器可访问，只是没有本平台的构建。必须与「已是最新」区分：重试没用，而且把
        // 打包缺口藏在正常答复里会误导用户。
        target_missing: '更新服务器尚未发布适配当前平台的版本',
      },
      delivery: {
        // 这些文件归别人管；诚实的下一步是去用那个管理者，而不是这里的按钮。
        system_package: '当前应用由系统包管理器维护，请通过系统更新',
        platform_unsupported: '当前平台不支持应用内更新，请手动安装新版本',
        // 与设置写错是两件事：这个构建编译时没带签名密钥，任何开关都补不上（见
        // `provision::Read`）。
        not_provisioned: '当前应用构建没有自带的更新通道',
      },
      hold: {
        // 用户自己的选择，就写成他的选择：不道歉，也不说成问题。
        policy_disabled: '设置中已关闭自动检查更新',
        // 中间那档策略（settings.rs `SoftwareUpdateCheck::ManualOnly`）：不自己打电话，
        // 但面板按钮照样可用。说出这点，才能区分「不会自动检查」和「面板坏了」。
        manual_only: '已关闭自动检查更新，只在你手动操作时才会检查',
        delivery_unavailable: '当前应用无法自行安装更新',
        throttled: '应用刚刚已经检查过更新',
      },
      install: {
        network: '更新下载失败，请重试',
        // 与 `check.signature` 同一定位：重试无用，且不是用户造成的。
        signature: '下载到的更新未通过签名校验，未安装',
        // 还没有任何东西暂存下来——是过期或重复的点击，不是故障。
        pending: '还没有已下载完成、可安装的更新',
        // 内存里的构建与按钮所点名的那个不是同一个（`Take::Mismatch`），而这正是给每
        // 一条进度事件都打上版本号要防的事。
        stale: '该版本已不是当前已下载的更新，请重新检查更新',
      },
      no_update: '更新服务器没有面向当前平台的发布',
      suppressed: {
        // 公布的版本号无法解析，因此算不出「是否更新」。如实说明缺了哪一步，而不是声称
        // 已是最新。
        unparsable: '无法解析已发布的版本号',
        not_newer: '你已在使用该版本或更新的版本',
        // 本通道的诚实之处：该发布确实存在，没推给你是因为你自己选了通道——绝口不提
        // 「不存在」。
        prerelease_on_stable: '已有预览版发布，但稳定通道不会接收预览版',
        skipped: '你已选择跳过该版本',
      },
      // 既非配置错误也非连不上：这个进程里根本没有更新器，因为只有带密钥的构建才注册插件。
      unavailable: '当前应用构建无法检查更新',
    },
    upstream: {
      invalid: '请使用已配置远程的 <远程>/<分支>',
    },
    watcher: {
      disabled: '自动变更检测不可用，只在你刷新时才会检查文件',
      overflow: '部分文件通知被丢弃，变更列表可能短暂滞后',
      parked: '该仓库在你切换到其他仓库时已被挂起，变更列表暂不更新',
      polling: '自动变更检测受限，将按固定间隔检查文件',
    },
    worktree: {
      already_locked: '该工作区已被锁定',
      already_registered: '该分支已在其他工作区检出',
      branch_exists: '同名分支已存在',
      branch_in_use: '该分支已在其他工作区检出',
      branch_name_required: '请填写新分支的名称',
      detach_conflict: '分离 HEAD 的工作区不能同时新建分支',
      dirty: '该工作区有未提交或未跟踪的文件，未执行删除',
      failed: 'Git 未能完成该工作区操作',
      is_main: '这是主工作副本，不能在此处删除',
      locked: '该工作区已锁定，请先解锁再删除',
      not_a_worktree: '该路径不是已注册的工作区',
      not_locked: '该工作区未被锁定',
      origin_required: '请选择要检出的提交或分支',
      path_empty: '请填写工作区所在位置',
      path_exists: '该位置已存在文件或文件夹',
      path_in_git_dir: '不能在 .git 目录内创建工作区',
      path_invalid: '该位置包含路径中不允许使用的字符',
      path_leading_dash: '该位置不能以“-”开头',
      path_rejected: 'Git 拒绝了该位置',
      request_invalid: '请选择已有分支或新分支名称，不能同时填写',
      unavailable: '工作区管理需要命令行 Git 通道',
    },
  },
  'zh-TW': {
    blame: {
      failed: "無法載入該檔案的溯源資訊",
    },
    blob: {
      too_large: "該檔案的倉庫版本過大，無法在此開啟。",
    },
    branch: {
      checked_out: "該分支已被檢出",
      create_failed: "無法建立該分支",
      delete_failed: "無法刪除該分支",
      exists: "同名分支已存在",
      lookup_failed: "無法從倉庫讀取該分支",
      not_found: "該分支已不存在",
      not_merged: "該分支尚未完全合併；如需刪除請使用強制刪除",
      protected: "該分支受保護，此操作已被阻止。請檢視設定中的「受保護分支」；倉庫覆蓋會替代全域列表，「檢視詳情」會說明生效的是哪個列表及命中的規則。",
      rename_failed: "無法重新命名該分支",
    },
    checkout: {
      block: {
        local_changes: "該檔案的本地修改會被目標分支覆蓋",
        staged_removal: "你在此處暫存的刪除會被目標分支覆蓋",
        untracked: "此處的未跟蹤檔案會被目標分支覆蓋",
      },
      discard_failed: "無法丟棄本地改動，未切換分支",
      failed: "工作區未能切換，未做任何改動。",
      no_head: "倉庫尚無可用於切換的提交",
      rename_no_room: "擋路的檔案一個都改不了名：可用的名字都被佔用了，因此未切換分支。請在你的資料夾裡刪除或重新命名其中某個檔案，然後重試。",
      stash_failed: "無法贮藏本地改動，未切換分支",
      stash_kept: "已切換分支，但贮藏的改動存在衝突，仍保留在贮藏列表中",
      unstage_failed: "無法取消暫存的刪除，未切換分支",
    },
    cherry_pick: {
      failed: "無法揀選該提交",
    },
    clipboard: {
      read_failed: "無法讀取剪貼簿",
      text_unavailable: "剪貼簿中已沒有可貼上的文本",
      too_large: "剪貼簿內容過大，無法在此貼上，請改為複製較小的內容後重試。",
    },
    clone: {
      auth_failed: "身份驗證失敗，請檢查憑據與遠端地址。",
      failed: "克隆失敗",
      network_failed: "無法連線遠端倉庫，請檢查網路與地址。",
      unavailable: "當前構建不支援克隆",
    },
    commit: {
      amend_no_head: "沒有可修補的提交",
      amend_no_message: "修補提交的提交資訊不能為空",
      conflicts_blocked: "請先解決衝突再提交",
      empty_message: "請輸入提交資訊",
      failed: "無法建立提交",
      gpg_failed: "無法使用 GPG 為提交簽名，請檢查是否已配置簽名工具",
      hook_failed: "Git 鉤子拒絕了這次提交",
      hook_timeout: "Git 鉤子執行時間過長已被停止，本次提交沒有發生。請修復該鉤子，或為本次提交關閉「執行 Git hooks」。",
      nothing_selected: "請至少選擇一個要提交的檔案",
      nothing_to_commit: "沒有需要提交的改動，請先暫存要提交的內容。",
    },
    compare: {
      unknown_revision: "無法解析該版本（分支/標籤/提交）",
    },
    config: {
      failed: "無法讀取倉庫配置",
      repair_refused: "本程式不會寫入該 Git 設定，因為我們無法確認這一改動是安全的",
    },
    conflict: {
      malformed: "該檔案的衝突標記格式有誤",
      unmerged_files: "仍有檔案處於未合併狀態，請先解決衝突",
      removal_blocked: "該檔案的衝突在於內容，刪除並不能解決它。請開啟檔案選擇保留哪一版。",
      removal_nothing_selected: "請至少選擇一個要移除的衝突檔案",
      removal_not_unmerged: "該檔案已不再處於衝突狀態，因此沒有刪除任何內容。請重新整理檢視當前狀態。",
      mark_resolved_side_kept: "該檔案在一側被刪除、在另一側被修改，因此「標記為已解決」會悄悄保留留在磁碟上的那一版。請改為選擇一側，或移除該檔案。",
      save_resolution_not_unmerged: "該檔案已不再處於衝突狀態，因此沒有向它寫入任何內容。請重新整理檢視當前狀態。",
      unterminated: "存在未閉合的衝突塊",
    },
    console: {
      invalid: "請輸入以 \"git\" 和子命令開頭的 git 命令",
    },
    credential: {
      applied: "憑據僅儲存在本次會話的記憶體中，關閉該標籤後即失效",
      config_unreadable: "無法讀取 Git 的憑據助手配置，無法確定應向哪條憑據助手鍊儲存",
      erase_done: "憑據助手已不再儲存該主機的憑據",
      erase_incomplete: "仍有憑據助手儲存著該主機的憑據，下次推送可能仍會使用它",
      erase_unverified: "Git 已接受刪除請求，但無法確認是否仍有憑據助手保留該憑據",
      helper_failed: "憑據助手退出時返回錯誤",
      incomplete: "請同時填寫使用者名稱與密碼或令牌",
      not_stored: "Git 已接受該憑據，但沒有憑據助手將其儲存",
      protocol_unsupported: "只有 http 與 https 遠端可以儲存在此輸入的憑據",
      stored: "憑據助手已儲存該主機的憑據",
      unavailable: "當前倉庫無法使用憑據儲存",
    },
    diff: {
      failed: "無法比對變更內容",
      not_changed: "該檔案沒有可顯示的變更",
    },
    drop: {
      no_paths_selected: "請至少選擇一個要從該提交中移除的檔案。",
      unborn: "倉庫還沒有任何提交，沒有可刪除的內容",
      not_in_history: "該提交已不在當前歷史中，請重新整理提交日誌後重試。",
      only_commit: "這是倉庫唯一的提交，刪除它會得到空倉庫；如需清空請刪除倉庫目錄。",
      merge_in_history: "該提交與分支頂端之間存在合併提交，刪除它會把合併壓平；請改用「還原該提交」。",
      index_dirty: "請先提交或贮藏已暫存的改動，再改寫歷史。",
      worktree_dirty: "請先提交或贮藏你的改動，再改寫歷史。",
      conflicts: "仍有未解決衝突的合併正在進行，請先解決衝突或中止該操作，再改寫歷史。",
      failed: "無法刪除該提交",
      partial_failed: "無法從該提交中移除這些改動，你的歷史與檔案均未被改動。",
    },
    edit: {
      refuse: {
        binary: "該檔案包含非文本位元組，在這裡編輯無法原樣儲存。",
        encoding: "該檔案不是 UTF-8 文本，在這裡編輯無法原樣儲存。",
        large: "該檔案超出內聯編輯器可開啟的大小。",
        lone_break: "文本中存在僅由一個回車構成的換行，git 不把它算作換行。請選擇一種行尾風格後再儲存。",
        lone_cr: "該檔案的行尾是單個回車，git 不把它算作換行。",
        not_file: "該路徑不是普通檔案，沒有可編輯的內容。",
        nothing_to_write: "沒有可寫入的內容：空檔案不可能同時以換行結尾。",
        stale: "該檔案在開啟後被磁碟上的改動更新，因此未覆蓋任何內容。請重新載入後繼續編輯。",
      },
      save: {
        not_file: "該路徑已不再是普通檔案，檔案未儲存。",
        stale: "該檔案在儲存過程中被磁碟上的改動更新，因此未覆蓋任何內容。",
        too_large: "編輯後的檔案超出本應用可從編輯器寫入的大小。",
        unexpected_body: "無法把已儲存的內容按文本讀回，因此其具體資訊未知。",
      },
    },
    eol: {
      action: {
        commit_as_is: "按原樣提交",
        fix_and_commit: "修復並提交",
      },
      autocrlf: {
        false: "已關閉",
        input: "存為 LF，本地檔案保持原樣",
        true: "存為 LF，檢出為 CRLF",
        unset: "未配置",
      },
      config_unusable: "該倉庫有一項行尾設定 Git 讀不懂，提交前無法完成檢查。",
      config_unreachable: "行尾修復未能執行。",
      nothing_selected: "沒有選中要檢查的檔案。",
      write_failed: "部分檔案的行尾修復未能寫入。",
      platform: {
        unix: "LF（Unix 約定）",
        windows: "CRLF（Windows 約定）",
      },
      profile: {
        crlf: "CRLF",
        empty: "無",
        lf: "LF",
        lone_cr: "孤立 CR",
        mixed: "混合",
      },
      refuse: {
        crlf_would_be_replaced_by_lf: "該檔案中的 CRLF 將被替換為 LF",
        lf_would_be_replaced_by_crlf: "該檔案中的 LF 將被替換為 CRLF",
      },
      safecrlf: {
        false: "已關閉",
        true: "拒絕有損轉換",
        warn: "照常轉換，但會提醒",
      },
      target: {
        crlf: "CRLF",
        lf: "LF",
        platform: "跟隨本系統",
      },
      unreadable: {
        attributes: "Git 未給出該檔案的行尾規則，因此未做檢查。",
        io: "該檔案無法開啟，因此未做檢查。",
        missing: "該檔案不在磁碟上，因此未做檢查。",
        too_large: "該檔案超出了提交前檢查的讀取範圍，因此未做檢查。",
      },
      warning: {
        crlf_to_lf: "提交會去掉該檔案行尾的 CR，且不會再恢復",
        lf_to_crlf: "檢出時會把該檔案的 LF 行尾變成 CRLF",
      },
    },
    error: {
      bare_repository: "裸倉庫無法在工作臺中開啟",
      crashed: "Git 在執行該命令時意外中止，未做任何改動",
      credential_rejected: "遠端伺服器拒絕了登入，或 Git 無法向你索要憑據，請檢查該主機使用的憑據。",
      credential_helper_failed: "Git 無法執行憑據助手，因此沒有傳送憑據。請檢查 credential.helper 設定（git config --get-all credential.helper），並確認該助手可以正常執行。",
      destination_occupied: "目標資料夾不是空的，Git 不會往裡寫入。請改選一個空資料夾。",
      disk_full: "倉庫所在的磁碟已滿，請清理出空間後重試。",
      git_failed: "git 命令執行失敗",
      git_not_found: "未在 PATH 中找到 Git，請安裝 Git 或配置其位置。",
      git_version_unsupported: "Git 版本過低，依賴命令列的功能已停用，請升級 Git 或指向更新的執行檔。",
      git_unparsable_version: "無法從配置的 Git 執行檔讀取版本號。",
      host_key_unverified: "SSH 無法驗證該伺服器的身份，Git 沒有建立連線。",
      index_lock: "另一個 Git 操作正在使用該倉庫，請關閉其他 Git 客戶端後重試。",
      internal: "發生內部錯誤，請檢視日誌瞭解詳情。",
      invalid_oid: "該提交雜湊不是合法的物件 ID，請從日誌中重新複製。",
      invalid_path: "無法開啟該路徑，請選擇一個確實存在的資料夾。",
      io: "檔案操作失敗",
      lfs_unavailable: "Git LFS 不可用，Git 未能完成該操作",
      none: "命令已成功完成，沒有報錯",
      not_a_repository: "該資料夾不是 Git 倉庫，請開啟它的上級目錄，或改為克隆。",
      not_found: "該 Git 物件已不存在，請重新整理後檢視最新狀態。",
      not_implemented: "當前配置的 Git 引擎不支援此操作。",
      open_failed: "無法開啟該倉庫",
      object_corrupt: "盤上有倉庫物件已損壞，Git 無法讀取",
      operation_in_progress: "變基、揀選、還原或合併尚未完成，請先完成或中止它。",
      porcelain_unsupported: "當前 Git 版本不支援所請求的命令輸出格式，請升級 Git。",
      repo_not_found: "該倉庫已不在此處開啟",
      read_lane_busy: "本應用還在處理其他倉庫的讀取，請稍後重試。",
      write_lane_busy: "其他倉庫操作仍在進行，本次操作尚未開始，請稍後重試。",
      source_not_a_repository: "該地址不是一個 Git 倉庫，請檢查你輸入的地址或路徑。",
      ssh_key_rejected: "遠端拒絕了所提供的 SSH 金鑰，請檢查連線該主機用的是哪把金鑰。",
      too_many_repositories: "開啟的倉庫過多，請先關閉一個再開啟新的倉庫。",
      transport_failed: "與遠端的連線在 Git 交換資料前就中斷了",
      unsafe_ownership: "該倉庫的目錄屬於另一個使用者賬戶，Git 拒絕開啟它。",
      window_limit: "開啟的視窗過多，請關閉一個後重試；上限為 {{context}} 個。",
      window_open_failed: "無法開啟新視窗（{{context}}）。",
      write_blocked: "Git 無法寫入倉庫，請確認其目錄存在且允許寫入。",
    },
    fetch: {
      auth_failed: "獲取時身份驗證失敗",
      cancelled: "獲取已停止，尚未訪問其餘遠端",
      complete: "已獲取全部遠端",
      failed: "獲取失敗",
      one_cancelled: "獲取已在遠端返回前停止",
      one_complete: "獲取已完成",
      partial: "已獲取部分遠端，以下遠端失敗：",
      unshallow_redundant: "該倉庫已包含完整歷史，無需再做深度獲取",
    },
    frame: {
      checksum: "有一條回覆在傳輸中損壞，已丟棄。請重試。",
      count: "有一條回覆缺少部分資料，未予採用。請重試。",
      expired: "這條回覆體積過大，已不再保留。請重試。",
      not_a_frame: "有一條回覆的格式本版本無法識別。請升級應用。",
      over_cap: "有一條回覆超過單條訊息的體積上限。請重試。",
      truncated: "有一條回覆被截斷。請重試。",
      version: "有一條回覆使用了比當前版本更新的訊息格式。請升級應用。",
    },
    gitop: {
      idle: "沒有進行中的操作",
      merging: "正在合併",
      rebasing: "正在變基",
      cherry_picking: "正在揀選提交",
      reverting: "正在還原提交",
      conflict_blocked: "請先解決剩餘的衝突",
    },
    head: {
      detached: "當前處於分離 HEAD 狀態，沒有檢出任何分支；請選擇要繼續工作的分支。",
      failed: "無法解析 HEAD",
    },
    history_order: {
      too_far: "這些提交在歷史中的跨度超過單次操作的 {{context}} 個提交上限。請分成幾次處理。",
      stale_selection: "選中的提交裡有 {{context}} 個已不在當前歷史中。請重新整理日誌後重新選擇。",
    },
    hostkey: {
      alias_unresolved: "此地址中的主機名來自你的 SSH 配置且無法解析；請檢查 ~/.ssh/config 中的別名",
      line_body: "該條目中的金鑰資料無法作為金鑰讀取",
      line_control: "該條目包含不能出現在 known_hosts 中的字元",
      line_fields: "該條目缺少 known_hosts 條目所需的組成部分",
      line_pattern: "該條目的主機部分無法按原樣使用",
      line_shape: "該條目不是合法的 known_hosts 金鑰行，因此未寫入任何內容",
      line_type: "該條目宣告的金鑰型別不被當前 SSH 識別",
      no_home: "找不到你的使用者目錄，因此無法定位 known_hosts",
      not_ssh: "該遠端已不是 SSH 地址，沒有需要確認的主機金鑰",
      not_ssh_url: "該地址不是 SSH 地址，沒有需要確認的主機金鑰",
      probe_failed: "無法連線到該主機以讀取它提供的金鑰",
      tool_output: "SSH 金鑰工具返回的內容無法解析，因此無法顯示指紋",
      tool_unavailable: "無法啟動 git 自帶的 SSH 金鑰工具，因此無法驗證主機金鑰",
      write_failed: "主機金鑰未能寫入 known_hosts",
    },
    identity: {
      email_invalid: "請輸入合法的郵箱地址",
      missing: "提交前請先設定 user.name 與 user.email",
      name_required: "請輸入作者名稱",
    },
    ignore: {
      address: {
        unsupported: "該檔案不是本應用可編輯的忽略檔案。",
      },
      exclude: "加入 .git/info/exclude",
      gitignore: "加入 .gitignore",
      not_untracked: "只有未跟蹤的檔案才能被忽略",
      nothing_selected: "請至少選擇一個要忽略的檔案",
      read: {
        too_large: "該忽略檔案過大，無法在此開啟編輯。",
      },
      save: {
        stale: "該忽略檔案自開啟後已在磁碟上被修改，請重新載入後再儲存。",
        too_large: "該忽略檔案過大，無法在此儲存。",
      },
    },
    image: {
      file_too_large: "磁碟上的檔案過大，無法在此讀取。",
      file_unreadable: "無法讀取磁碟上的該檔案。",
      malformed_header: "該圖片的檔案頭聲明瞭不可能成立的尺寸，因此未做任何解碼。檔案可能不完整。",
      missing_side: "該檔案不參與對比的這一側不存在。",
      too_many_bytes: "該圖片檔案過大，無法在此預覽。",
      too_many_pixels: "該圖片的畫素數超出此預覽可渲染的上限。",
      unsupported_format: "該圖片格式沒有預覽。",
    },
    index: {
      failed: "無法讀取或儲存暫存清單，原因請檢視詳情。",
    },
    init: {
      unavailable: "當前構建不支援初始化倉庫",
    },
    job: {
      cancelled: "操作已取消",
      auto_fetch: "自動獲取",
      clone: "克隆",
      commit: "提交",
      fetch: "獲取",
      fetch_all: "獲取全部遠端",
      fetch_unshallow: "正在下載缺失的歷史",
      fsck: "倉庫檢查",
      op: "Git 操作",
      pull: "更新（拉取）",
      update: "更新專案",
      push: "推送",
      pushTag: "推送標籤",
      submodule_update: "正在獲取子模組內容",
      probe_host_key: "正在核對伺服器身份",
      lfs_fetch: "正在下載 LFS 物件",
      lfs_pull: "正在將檔案中的 LFS 指標替換為實際內容",
      lfs_push: "正在上傳 LFS 物件",
      deleteRemoteBranch: "刪除遠端分支",
    },
    lfs: {
      unavailable: "本視窗無法使用 Git LFS 功能，因為負責執行 Git LFS 的元件未啟動。",
      available: "Git LFS 可用",
      binary_missing: "未安裝 Git LFS，大檔案將保持為指標。",
      version_too_old: "當前 Git LFS 版本過舊，無法傳輸物件。請升級 Git LFS 後重試。",
      version_unreadable: "無法識別當前 Git LFS 版本，大檔案將保持為指標。請檢查 Git LFS 的安裝。",
      not_initialised: "此倉庫尚未配置 Git LFS，不會傳輸其物件。執行 git lfs install 完成配置。",
      state_unknown: "無法讀取此倉庫的 Git LFS 配置狀態，因此不會傳輸物件，檔案將保持為指標。",
      paths_unreadable: "部分選中檔案的內容無法讀取，因此沒有傳輸任何物件。請重新整理狀態、重新確認選擇後再開始傳輸。",
      initialised: {
        yes: "此倉庫已配置 Git LFS",
        no: "此倉庫尚未配置 Git LFS",
        unknown: "無法讀取 Git LFS 的配置狀態",
      },
      filters: {
        absent: "此倉庫未配置 Git LFS 內容篩選器。",
        partial: "此倉庫的 Git LFS 內容篩選器只配置了一部分，大檔案會被存成什麼無法預期。",
        complete: "此倉庫已配置 Git LFS 內容篩選器。",
      },
      hooks: {
        owned: "此倉庫的 Git LFS 鉤子已就緒。",
        none: "此倉庫沒有任何鉤子。",
        foreign: "此倉庫存在不屬於 Git LFS 的鉤子，完成配置會覆蓋它們。",
      },
      hook_spawn_failed: "無法啟動 Git LFS 的檢出鉤子。",
      remote_missing_object: "伺服器缺少某個 Git LFS 物件，該檔案無法下載。",
      missing_local_object: "本機缺少某個 Git LFS 物件，無法上傳。請先獲取該物件。",
      transport: "Git LFS 無法連線到伺服器。",
      smudge_failed: "Git LFS 無法把檔案替換成真實內容，該檔案可能在工作區中缺失。",
      unknown_failure: "Git LFS 操作失敗。",
      plan: {
        ready: "物件已準備好傳輸",
        nothing_to_do: "本次選擇的內容都已在本機",
        empty_scope: "未選擇任何檔案，因此沒有可傳輸的內容。",
        no_eligible_paths: "所選檔案都不是用 Git LFS 儲存的。",
        unaddressable_scope: "Git LFS 無法按名稱選中檔案 {{context}}，因為其檔名含有這幾個字元之一（ , [ ? * ）。Git LFS 會把它們讀成列表分隔符或萬用字元，而不是檔名的一部分。未傳輸任何內容。可改為傳輸全部檔案，但那會包含倉庫中的所有內容。",
        push_oids_unresolved: "本機不掌握某個所選檔案對應的 Git LFS 物件，只有上傳整個倉庫才能傳送它。未上傳任何內容。",
        stale: "本次傳輸所依據的檔案與倉庫當前的實際狀態已不一致，因此未傳輸任何內容。請先重新整理倉庫狀態，重新確認選擇，再發起傳輸。",
      },
      spawn: {
        no_dry_run: "Git LFS 不支援預覽該操作，因此未執行任何命令。",
        empty_oid_list: "本次上傳沒有指定要傳送的物件，因此未上傳任何內容。",
        missing_remote: "本次上傳沒有可傳送物件的遠端，因此未上傳任何內容。",
      },
      push: {
        no_remote: "此倉庫沒有可供 Git LFS 推送物件的遠端，因此未上傳任何內容。請先新增遠端。",
      },
      install: {
        failed: "無法為此倉庫配置 Git LFS，具體報告見詳情。",
      },
      entry: {
        needs_transfer: "需要傳輸",
        transfer_not_needed: "物件已在本機",
        content_present: "工作區已是真實內容",
        not_lfs_tracked: "未用 Git LFS 儲存",
        malformed_pointer: "指標檔案格式不正確，將保持原樣",
        missing_local_object: "本機缺少物件，上傳會失敗",
      },
    },
    log: {
      commit_not_found: "該提交已不可達",
      invalid_path: "路徑篩選條件不是合法的倉庫路徑",
      invalid_regex: "篩選條件不是合法的正規表示式",
      no_start: "請選擇日誌的起始分支或提交",
    },
    longpaths: {
      blocked: "有路徑超出了 Windows 允許的長度，Git 無法處理，請啟用長路徑支援後重試。",
      warning: "部分路徑超出了 Windows 允許的長度，Git 未能全部讀取，此列表可能不完整，請啟用長路徑支援。",
    },
    merge: {
      failed: "合併失敗",
      stopped_on_conflict: "合併因存在待解決的衝突而停止",
    },
    merge_pick: {
      needs_choice: "這是一次合併提交，它有多個父提交。請先選擇在哪個父提交的基礎上應用這些改動。",
      not_a_merge: "該提交只有一個父提交，沒有主幹可選。請不帶主幹選項重新執行。",
      mainline_out_of_range: "所選的主幹不在該提交的父提交之中。分支可能已被再次合併，請重新選擇。",
      mainline_not_positive: "主幹序號從 1 開始，不能為零或負數。請從列表中選擇父提交。",
    },
    object: {
      invalid: "該名稱沒有指向合法的 Git 物件，請重新選擇分支、標籤或提交",
    },
    oplog: {
      io: "無法寫入操作歷史",
      parse: "操作歷史已損壞",
    },
    pathspec: {
      no_match: "倉庫中沒有檔案與該路徑匹配",
    },
    pull: {
      auth_failed: "更新時身份驗證失敗",
      blocked: {
        local_changes: "你的未提交改動會被本次更新覆蓋",
        untracked: "此處的未跟蹤檔案會被本次更新覆蓋",
      },
      conflicting_flags: "這些更新選項不能同時使用",
      failed: "更新失敗",
      flags_not_applicable: "這些選項僅適用於合併方式的更新",
      invalid_options: "更新選項無效",
      no_current_branch: "分離 HEAD 狀態下沒有可更新的分支",
    },
    push: {
      auth_failed: "推送時身份驗證失敗",
      detached: "分離 HEAD 狀態無法推送",
      failed: "推送失敗",
      hook_declined: "該分支受服務端規則限制，遠端拒絕了這次推送",
      no_destination: "該分支還沒有可推送的遠端倉庫，請先新增遠端",
      no_head: "沒有可推送的提交",
      remote_checked_out: "你要推送到的那個倉庫正在自己的工作區裡檢出這個分支，因此不接受更新。請推送其他分支，或把遠端改為裸倉庫。",
      rejected: "遠端存在更新的提交，推送被拒絕",
      shallow_rejected: "這是一個淺克隆：它的一部分歷史從未下載過，而遠端不接受建立在這部分缺失歷史之上的提交。",
      unsupported_combo: "這些推送選項不能同時使用",
    },
    rebase: {
      failed: "變基未能完成，請先解決衝突或中止變基後重試。",
      pause: {
        applying: "變基正在逐個應用補丁。",
        awaiting: "變基已在該提交處暫停，等待繼續。",
        conflicts: "變基因衝突停在該提交處。",
        editing: "變基已暫停，你可以修補該提交。",
      },
      stopped_on_conflict: "變基在應用某個提交時遇到衝突而停止，解決衝突後即可繼續。",
      skip_drops_unrelated_work: "跳過這個提交會丟棄 {{context}} 處與衝突解決無關的未提交改動，而 Git 會一邊丟棄一邊報成功。這些內容無法恢復。請先完成或暫存這些改動，或改用橫幅裡的「跳過」，它會點名這些檔案並先問你一次。",
      abort_drops_unrelated_work: "中止本次變基會丟棄 {{context}} 處與衝突解決無關的未提交改動，而 Git 會一邊丟棄一邊報成功。這些內容無法恢復。請先完成或暫存這些改動，或改用橫幅裡的「中止」，它會點名這些檔案並先問你一次。",
    },
    recovery: {
      applied: {
        longpaths: "已為本倉庫啟用長路徑支援",
        trusted: "Git 現在信任此倉庫",
      },
      clone_from_origin: "從遠端重新克隆一份新副本",
      fsck: {
        clean: "倉庫完整性檢查未發現損壞",
        corrupt: "Git 無法讀取該倉庫的部分物件，歷史可能不完整",
        unclassified: "倉庫完整性檢查返回了本程式無法理解的答覆",
        unreachable: "有些物件已不被任何分支引用，這屬正常，無需修復",
      },
      discard_untracked_and_retry: "刪除未跟蹤檔案並重試",
      fetch_unshallow: "下載缺失的歷史",
      install_lfs: "安裝 Git LFS",
      none: "該故障沒有安全的自動修復方式",
      open_conflict_resolution: "解決衝突",
      open_operation_status: "檢視操作狀態",
      open_remote_setup: "管理遠端倉庫",
      open_signing_settings: "開啟簽名設定",
      pull_then_retry: "先拉取再推送",
      retry_same_command: "重試",
      retry_with_auth: "使用新憑據重試",
      review_host_key: "核對主機金鑰",
      run_fsck: "檢查倉庫是否損壞",
      set_config_and_retry: "應用建議的設定並重試",
      set_identity: "設定提交身份",
      stash_then_retry: "贮藏改動並重試",
      trust_repository: "信任此倉庫",
    },
    ref: {
      locked: "存在擋路的鎖檔案，Git 無法更新引用，請關閉其他 Git 程序後重試。",
    },
    refname: {
      at_brace: "引用名不能包含 \"@{\"",
      component_lock: "引用名各段不能以 \".lock\" 開頭",
      component_start_dot: "引用名各段不能以 \".\" 開頭",
      consecutive_slashes: "引用名不能包含連續的斜槓",
      control_or_space: "引用名不能包含空格或控制字元",
      double_dot: "引用名不能包含 \"..\"",
      empty: "引用名不能為空",
      forbidden_char: "名稱包含引用中不允許的字元",
      invalid: "請輸入合法的 Git 引用名",
      leading_dash: "引用名不能以 \"-\" 開頭",
      leading_dot: "引用名不能以 \".\" 開頭",
      lone_at: "引用名不能只是 \"@\"",
      trailing_dot: "引用名不能以 \".\" 結尾",
      trailing_slash: "引用名不能以 \"/\" 結尾",
    },
    remote: {
      empty_url: "請輸入遠端地址",
      invalid_name: "請輸入合法的遠端名稱",
      invalid_url: "請輸入合法的遠端地址或路徑",
      name: "請輸入遠端名稱",
      not_found: "該遠端在此倉庫中不存在",
    },
    repair: {
      unavailable: "本程式無法檢查或修復此倉庫，因為為它提供 Git 操作的元件不具備這些能力",
    },
    repo: {
      unborn: "該倉庫尚無提交",
      audit_unavailable: "本程式未能檢查該倉庫是否包含可執行的 Git 配置，因此沒有執行該操作",
    },
    reset: {
      failed: "重置未能完成，請重新整理檢視當前狀態。",
      hard_drops_work: "在此硬重置會丟棄 {{context}} 項尚未提交的已跟蹤修改，而 git 會在丟棄的同時報告成功，沒有任何東西能找回它們。請先暫存或提交這些修改，或從提交列表／reflog 執行重置——那兩處會點名這些檔案並先徵求確認。",
    },
    restore: {
      nothing_selected: "請至少選擇一個要從該提交取回的檔案",
      missing_in_commit: "該提交不包含這個檔案",
      not_a_file: "該名稱在該提交中是目錄或子模組，不是可單獨取回的文本檔案",
      blocked_unmerged: "該檔案仍有未解決的衝突，取回會丟棄你的衝突解決結果。",
      blocked_untracked: "該位置的檔案未被 Git 跟蹤，取回會直接覆蓋且無法復原。",
      blocked_occupied_directory: "該名稱本應是目錄，但當前位置是一個檔案；取回會刪除該檔案。",
      incomplete: "取回未能完成，部分檔案可能已被替換。此操作無法復原，請重新整理檢視當前狀態。",
    },
    revert: {
      no_file_changes: "該提交沒有改動所選檔案中的任何一個",
      no_commit_with_paths: "按檔案還原只會把改動留在暫存區。要還原後不提交，請先取消檔案選擇。",
      mainline_with_paths: "按檔案還原始終與提交的第一個父提交比對。要改用其他父提交，請先取消檔案選擇。",
      failed: "無法還原該提交",
      stopped_on_conflict: "還原在應用某個提交時遇到衝突而停止，解決衝突後即可繼續。",
      rename: "該檔案被重新命名過，這份 Diff 移除的行屬於它的舊名字，無法按變更塊逐塊放回。請自行編輯這些行。",
      gitlink: "該路徑是子模組，記錄的是提交而非檔案行，這裡沒有可還原的變更塊。",
      new_file: "該檔案還沒有已提交的版本，它的行沒有\"來自何處\"可還原。請直接編輯掉不想要的行。",
      binary: "該檔案是二進位制或過大，無法逐行比較，這裡沒有可還原的變更塊。",
      worktree_missing: "該檔案已在磁碟上刪除，這裡沒有可還原的行。請改為回滾該檔案把它取回。",
      lossy_bytes: "該檔案的換行符或位元組無法被逐行寫入原樣還原，此變更塊已保持不動。請回滾整個檔案（會連同其它改動一起丟棄），或自行編輯這些行。",
      whitespace_display_mismatch: "當前的空白處理會隱藏該檔案的部分變更，螢幕上的變更塊與本次寫入所依據的變更塊並不一致，檔案未作任何改動。請把空白處理改為不忽略後重新選擇。",
      empty_selection: "尚未選中變更塊。請先選中要還原的行。",
      stale_hunk: "該檔案的變更塊已與螢幕上顯示的對不上，未做任何還原。請重新整理 Diff 後重新還原。",
      stale_view: "此 Diff 計算之後檔案在磁碟上已變化。請重新整理 Diff 後重新還原。",
      changed_nothing: "還原此變更塊後文件與現在完全一致。",
    },
    revision: {
      unknown: "Git 在本倉庫中找不到該版本或路徑",
    },
    reword: {
      failed: "無法修改提交資訊",
    },
    rollback: {
      conflicts_blocked: "請先解決衝突再回滾",
      nothing_selected: "請至少選擇一個要回滾的檔案",
    },
    session: {
      path_not_changed: "該檔案在磁碟上沒有發生變化",
    },
    settings: {
      future_schema: "設定檔案由更高版本寫入，當前版本無法讀取",
      io: "無法讀取或寫入設定檔案",
      parse: "設定檔案不是合法的 JSON",
      context_range: "該上下文行數超出差異設定允許的範圍。",
      zoom_range: "該縮放比例超出外觀設定允許的範圍。",
      config_dir: "設定與操作日誌",
      logs_dir: "應用日誌",
      cache_dir: "快取",
      dir_unwritable: "該資料夾無法建立，因此打不開。",
      launch_failed: "無法開啟檔案管理器",
      over_cap: "設定檔案超出這個版本可讀取的大小（{{context}}）。你的檔案沒有被改動。",
    },
    stage: {
      failed: "暫存內容未能修改，暫存區沒有變化。",
    },
    staging: {
      threeway: {
        gitlink: "該路徑是子模組，記錄的是提交而非檔案內容。請對整個子模組執行暫存。",
        binary: "該檔案是二進位制檔案，沒有可在版本間交接的行。請對整個檔案執行暫存。",
        oversized: "該檔案過大，無法逐版本展示。請在差異檢視器中檢視，或對整個檔案執行暫存。",
        no_head: "該倉庫還沒有任何提交，沒有可供比對的倉庫版本。請對整個檔案執行暫存。",
        unmerged: "該檔案仍有衝突待解決，各版本尚未確定。請先解決衝突。",
        too_large: "這兩個版本相差的行過多，無法可靠對齊，因此未暫存任何內容。請對整個檔案執行暫存。",
        stale: "讀取各版本後該檔案又發生了變化，螢幕上的選擇已與它不符。未暫存任何內容——請重新整理比對後重新選擇。",
      },
    },
    stash: {
      empty_scope: "所選檔案都沒有本地改動，因此不會贮藏任何內容",
      failed: "贮藏操作失敗",
      in_progress: "請先完成或中止正在進行的合併、變基、揀選或還原，再執行贮藏",
      invalid_selector: "請輸入形如 stash@{0} 的贮藏條目",
      keep_index_conflict: "「保留暫存改動」不能與「只贮藏選中檔案」同時使用",
      not_found: "該贮藏條目已不存在",
      nothing_to_stash: "沒有可贮藏的本地改動",
      rename_conflict: "擋路的檔案在改名之前發生了變化，因此沒有改名，贮藏條目仍在列表中",
      rename_failed: "檔案無法改名，贮藏條目未被應用。可能有程式正佔用其中一個檔案，或它是隻讀的。",
      rename_no_room: "擋路的檔案一個都改不了名：可用的名字都被佔用了。請在你的資料夾裡刪除或重新命名其中某個檔案，然後重試。",
      restore_partial_file: "該條目仍在贮藏列表裡。它對已跟蹤檔案的改動已經應用，但它的未跟蹤檔案沒能恢復，因為你的資料夾裡這個名字已經被佔用。要收尾，請先提交或復原剛才應用的這些改動，並把擋路的那個檔案移開，然後再應用一次該條目——單獨重試會失敗，因為剛才應用的改動現在也擋在路上。",
      restore_partial_dir: "該條目仍在贮藏列表裡。它對已跟蹤檔案的改動已經應用，但它的未跟蹤檔案沒能恢復，因為要建目錄的位置上現在是一個檔案。要收尾，請先提交或復原剛才應用的這些改動，並把那個檔案移開，然後再應用一次該條目——單獨重試會失敗，因為剛才應用的改動現在也擋在路上。",
      restore_partial_unnamed: "該條目仍在贮藏列表裡，它的一部分已經應用，其餘部分沒能恢復，而 git 沒有說明是什麼擋在路上。請檢視剛才應用的這些改動，為條目還想寫入的內容騰出位置，然後再應用一次該條目。",
    },
    status: {
      failed: "無法檢查工作區是否有改動",
    },
    submodule: {
      parse_key_without_section: ".gitmodules 檔案中有一個配置項寫在第一個 [submodule] 段之前",
      parse_unterminated_section: ".gitmodules 檔案中有一個段名缺少結尾的 \"]\"",
      parse_unterminated_quote: ".gitmodules 檔案中有一個帶引號的值缺少結尾的引號",
      parse_invalid_key: ".gitmodules 檔案中有一個 \"=\" 前面沒有配置項名稱",
      parse_invalid_escape: ".gitmodules 檔案使用了 Git 配置不允許的反斜槓轉義",
      parse_missing_name: ".gitmodules 檔案中有一個 [submodule] 段缺少名稱",
      parse_missing_field: ".gitmodules 檔案中有一個子模組未設定 path",
      parse_invalid_path: ".gitmodules 檔案中有一個子模組路徑不在倉庫目錄內",
      parse_duplicate_path: ".gitmodules 檔案中有兩個子模組指向同一路徑",
      parse_record: "Git 返回了當前版本無法解析的子模組狀態",
      unconfigured: "該子模組在 .gitmodules 中沒有對應條目，沒有可克隆的地址。請補上對映，或移除已記錄的目錄。",
      missing_url: ".gitmodules 中該子模組的條目缺少 url 配置，請補上地址後重試。",
      commit_missing: "該子模組記錄的提交已不存在於其遠端，無法獲取。請在父倉庫中更新所記錄的提交。",
      transport_blocked: "Git 拒絕從本地目錄克隆子模組。請改用 http:// 或 ssh:// 提供子倉庫，或自行克隆。",
      path_not_found: "該路徑下已沒有記錄的子模組，請重新整理列表檢視最新狀態。",
      not_initialized: "該子模組尚未初始化，內容還沒克隆下來，請先初始化再重試。",
      already_registered: "該路徑已經有子模組，不能重複新增，請換一個路徑。",
      child_dirty: "該子模組有未提交的改動，Git 因此拒絕移動它的檢出，而改動仍然在。只有在你確實想丟棄它們時，才用「強制」再次更新。",
      child_untracked: "該子模組此處有一個未跟蹤檔案會被檢出覆蓋，Git 因此拒絕檢出，該檔案仍在磁碟上。它不存在於任何提交中，「強制」會把它徹底刪掉——請先開啟該子模組處理它。",
      child_blocked: "該目錄中已有檔案，Git 不會把子模組克隆進去。Git 沒有動這些檔案；請清空或移走該目錄後重試。",
      clone_failed: "該子模組克隆失敗，內容未獲取。原因見下方：倉庫改名、沒有訪問權限，或網路不通。本倉庫的其他部分未受影響。",
      path_empty: "請輸入子模組目錄在倉庫內的相對路徑。",
      path_option_like: "子模組路徑不能以短橫線開頭，請換一個目錄名。",
      path_absolute: "子模組路徑相對倉庫根目錄，請去掉開頭的斜槓或磁碟機代號。",
      unavailable: "子模組操作需要 Git 命令列，而本次啟動未提供該程式。上方列表仍反映倉庫當前狀態。",
      selection_empty: "請先至少選中一個子模組。本程式不會在空選擇的情況下對整個倉庫執行更新。",
      config_framing: "Git 以當前版本無法解析的格式返回了子模組配置，因此過期標記不可用。未改動任何子模組。",
    },
    sync: {
      update: {
        park_failed: "無法贮藏本地改動，更新未開始。未獲取、未合併、未變基，也未刪除任何分支。",
        protected_refused: "入站目標分支受保護，「重置到遠端」的更新被拒絕。更新未執行；若改動已被贮藏，仍保留在贮藏條目中。",
        pull_failed: "更新被拒絕，已贮藏的改動也沒能放回。改動仍儲存在贮藏條目中；倉庫未發生變化。",
        prune_unavailable: "無法向 Git 查詢哪些遠端跟蹤引用已過期，本報告中關於已刪除分支的部分可能不完整。",
        skip_current: "該分支是當前檢出的分支，因此保留",
        skip_delete_failed: "Git 拒絕刪除該分支，因此將其保留；拒絕原因見詳情",
        skip_protected: "該分支在受保護分支列表中，因此保留",
        stash_kept: "已更新，但贮藏的改動未能放回，仍保留在贮藏列表中",
      },
    },
    tag: {
      create_failed: "無法建立該標籤",
      delete_failed: "無法刪除該標籤",
      exists: "同名標籤已存在",
      not_found: "該標籤已不存在",
    },
    tools: {
      diff_tool: "外部 Diff 工具設定",
      external_editor: "外部編輯器設定",
      not_configured: "此操作尚未配置外部工具",
      role_missing: "外部工具需要的某個檔案在本次操作中並不存在",
      staged_not_file: "該路徑不是普通檔案，外部工具沒有可開啟的檔案內容",
      staged_oversized: "該檔案超出本應用讀取的大小（{{context}}），外部工具未啟動",
      template_invalid: "工具命令模板不可用",
      name_unsupported: "工具程式名稱無法安全啟動",
      merge_tool: "外部合併工具設定",
      launch: "外部工具無法準備就緒",
      launch_failed: "外部工具命令無法啟動",
      terminal: "外部終端設定",
    },
    undo: {
      no_commit: "該操作沒有可返回的提交",
      root_commit: "初始提交無法以這種方式復原",
    },
    unstage: {
      binary: "該檔案是二進位制或過大，無法逐行比較。請改為取消暫存整個檔案。",
      conflicts_blocked: "請先解決衝突再按行取消暫存",
      gitlink: "該路徑是子模組，沒有可取消暫存的檔案行。請改為取消暫存整個子模組。",
      new_file: "該檔案是新增的，所有行一起被加入。請改為取消暫存整個檔案。",
      nothing_selected: "請至少選擇一個要取消暫存的變更行",
      nothing_staged: "該檔案已沒有暫存內容。請重新整理變更列表檢視當前狀態。",
      rename: "該檔案被重新命名，無法逐行取消暫存。請改為取消暫存整個檔案。",
    },
    update: {
      busy: "已有一個更新正在下載，請等它完成，或重啟應用後重試",
      check: {
        signature: "更新的簽名與其公佈的版本不一致，未安裝",
        misconfigured: "當前版本發布時未配置有效的更新地址",
        endpoint_error: "當前版本發布時攜帶的更新地址無法使用",
        network: "無法連線更新伺服器，請檢查網路後重試",
        target_missing: "更新伺服器尚未發布適配當前平臺的版本",
      },
      delivery: {
        system_package: "當前應用由系統包管理器維護，請通過系統更新",
        platform_unsupported: "當前平臺不支援應用內更新，請手動安裝新版本",
        not_provisioned: "當前應用構建沒有自帶的更新通道",
      },
      hold: {
        policy_disabled: "設定中已關閉自動檢查更新",
        manual_only: "已關閉自動檢查更新，只在你手動操作時才會檢查",
        delivery_unavailable: "當前應用無法自行安裝更新",
        throttled: "應用剛剛已經檢查過更新",
      },
      install: {
        network: "更新下載失敗，請重試",
        signature: "下載到的更新未通過簽名校驗，未安裝",
        pending: "還沒有已下載完成、可安裝的更新",
        stale: "該版本已不是當前已下載的更新，請重新檢查更新",
      },
      no_update: "更新伺服器沒有面向當前平臺的發布",
      suppressed: {
        unparsable: "無法解析已發布的版本號",
        not_newer: "你已在使用該版本或更新的版本",
        prerelease_on_stable: "已有預覽版發布，但穩定通道不會接收預覽版",
        skipped: "你已選擇跳過該版本",
      },
      unavailable: "當前應用構建無法檢查更新",
    },
    upstream: {
      invalid: "請使用已配置遠端的 <遠端>/<分支>",
    },
    watcher: {
      disabled: "自動變更檢測不可用，只在你重新整理時才會檢查檔案",
      overflow: "部分檔案通知被丟棄，變更列表可能短暫滯後",
      parked: "該倉庫在你切換到其他倉庫時已被掛起，變更列表暫不更新",
      polling: "自動變更檢測受限，將按固定間隔檢查檔案",
    },
    worktree: {
      already_locked: "該工作區已被鎖定",
      already_registered: "該分支已在其他工作區檢出",
      branch_exists: "同名分支已存在",
      branch_in_use: "該分支已在其他工作區檢出",
      branch_name_required: "請填寫新分支的名稱",
      detach_conflict: "分離 HEAD 的工作區不能同時新建分支",
      dirty: "該工作區有未提交或未跟蹤的檔案，未執行刪除",
      failed: "Git 未能完成該工作區操作",
      is_main: "這是主工作副本，不能在此處刪除",
      locked: "該工作區已鎖定，請先解鎖再刪除",
      not_a_worktree: "該路徑不是已註冊的工作區",
      not_locked: "該工作區未被鎖定",
      origin_required: "請選擇要檢出的提交或分支",
      path_empty: "請填寫工作區所在位置",
      path_exists: "該位置已存在檔案或資料夾",
      path_in_git_dir: "不能在 .git 目錄內建立工作區",
      path_invalid: "該位置包含路徑中不允許使用的字元",
      path_leading_dash: "該位置不能以“-”開頭",
      path_rejected: "Git 拒絕了該位置",
      request_invalid: "請選擇已有分支或新分支名稱，不能同時填寫",
      unavailable: "工作區管理需要命令列 Git 通道",
    },
  },
  'ja-JP': {
    blame: {
      failed: "このファイルの blame を読み込めませんでした",
    },
    blob: {
      too_large: "このファイルの保存済みバージョンは大きすぎてここでは開けません。",
    },
    branch: {
      checked_out: "そのブランチはすでにチェックアウトされています",
      create_failed: "ブランチを作成できませんでした",
      delete_failed: "ブランチを削除できませんでした",
      exists: "同じ名前のブランチがすでに存在します",
      lookup_failed: "ブランチをリポジトリから読み込めませんでした",
      not_found: "ブランチはもう存在しません",
      not_merged: "ブランチは完全にマージされていません。強制削除で削除してください",
      protected: "ブランチが保護されているため、この操作はブロックされました。設定の「保護されたブランチ」を確認してください。リポジトリ別の設定はグローバルの一覧を置き換え、「詳細を表示」を開くと適用された一覧と規則が示されます。",
      rename_failed: "ブランチの名前を変更できませんでした",
    },
    checkout: {
      block: {
        local_changes: "このファイルには、対象ブランチが上書きするローカルの変更があります",
        staged_removal: "ここでステージした削除を、対象ブランチが上書きします",
        untracked: "ここにある未追跡ファイルを、対象ブランチが上書きします",
      },
      discard_failed: "ローカルの変更を破棄できなかったため、ブランチを切り替えませんでした",
      failed: "作業ツリーを切り替えられませんでした。何も変更されていません。",
      no_head: "切り替え元のコミットがリポジトリにありません",
      rename_no_room: "邪魔になっているファイルをリネームできませんでした。使える名前がすべて埋まっているため、ブランチは切り替えていません。どちらかをフォルダーで削除または名前変更してから再試行してください。",
      stash_failed: "ローカルの変更をスタッシュできなかったため、ブランチを切り替えませんでした",
      stash_kept: "切り替えはしましたが、スタッシュした変更が競合しているためスタッシュ一覧に残っています",
      unstage_failed: "ステージした削除をアンステージできなかったため、ブランチを切り替えませんでした",
    },
    cherry_pick: {
      failed: "コミットをチェリーピックできませんでした",
    },
    clipboard: {
      read_failed: "クリップボードを読み込めませんでした",
      text_unavailable: "クリップボードに貼り付けられるテキストが残っていません",
      too_large: "クリップボードのテキストが大きすぎてここに貼り付けられません。もう少し小さい範囲をコピーして再試行してください。",
    },
    clone: {
      auth_failed: "認証に失敗しました。資格情報とリモート URL を確認してください。",
      failed: "クローンに失敗しました",
      network_failed: "リモートリポジトリに接続できませんでした。ネットワークと URL を確認してください。",
      unavailable: "このビルドではクローンは利用できません",
    },
    commit: {
      amend_no_head: "Amend 対象のコミットがありません",
      amend_no_message: "Amend 後のコミットのメッセージが空になります",
      conflicts_blocked: "コミットする前に競合を解決してください",
      empty_message: "コミットメッセージを入力してください",
      failed: "コミットを作成できませんでした",
      gpg_failed: "コミットを GPG で署名できませんでした。署名ツールが設定されているか確認してください。",
      hook_failed: "Git Hook がコミットを拒否しました",
      hook_timeout: "Git Hook の実行が長すぎるため停止し、このコミットは行われませんでした。Hook を直すか、このコミットでは「Git Hooks を実行」をオフにしてください。",
      nothing_selected: "コミットするファイルを 1 つ以上選択してください",
      nothing_to_commit: "コミットするものがありません。含めたい変更を先にステージしてください。",
    },
    compare: {
      unknown_revision: "リビジョンを解決できませんでした",
    },
    config: {
      failed: "リポジトリの設定を読み込めませんでした",
      repair_refused: "変更が安全だと検証できないため、このプログラムはその Git 設定を書き込みません",
    },
    conflict: {
      malformed: "このファイルの競合マーカーの形式が正しくありません",
      unmerged_files: "未マージのファイルが残っています。先に競合を解決してください",
      removal_blocked: "このファイルの競合は内容に関するものなので、削除は解決になりません。ファイルを開いてどちらのバージョンを残すか選んでください。",
      removal_nothing_selected: "削除する競合ファイルを 1 つ以上選択してください",
      removal_not_unmerged: "このファイルはもう競合していないため、何も削除しませんでした。更新して現在の状態を確認してください。",
      mark_resolved_side_kept: "このファイルは一方側で削除され、もう一方側で変更されているため、「解決済みとしてマーク」するとディスク上にあるバージョンを黙って残します。どちらかを選ぶか、ファイルを削除してください。",
      save_resolution_not_unmerged: "このファイルはもう競合していないため、何も書き込みませんでした。更新して現在の状態を確認してください。",
      unterminated: "競合ブロックが終了していません",
    },
    console: {
      invalid: "「git」とサブコマンドで始まる git コマンドを入力してください",
    },
    credential: {
      applied: "資格情報はこのセッションの間だけメモリに保持され、タブを閉じると消えます",
      config_unreadable: "Git の資格情報ヘルパー設定を読み込めなかったため、どの資格情報ヘルパーの列に保存すべきか分かりません",
      erase_done: "このホストの資格情報を保持している資格情報ヘルパーはもうありません",
      erase_incomplete: "このホストの資格情報をまだ保持している資格情報ヘルパーがあるため、次のプッシュで使われる可能性があります",
      erase_unverified: "Git は削除を受け入れましたが、保持しているヘルパーがもうないと確認できませんでした",
      helper_failed: "資格情報ヘルパーがエラーで終了しました",
      incomplete: "ユーザー名と、パスワードまたはトークンの両方を入力してください",
      not_stored: "Git は資格情報を受け入れましたが、資格情報ヘルパーは保存しませんでした",
      protocol_unsupported: "ここで入力した資格情報を保持できるのは http と https のリモートだけです",
      stored: "資格情報ヘルパーがこのホストの資格情報を保存しました",
      unavailable: "このリポジトリでは資格情報の保存を利用できません",
    },
    diff: {
      failed: "変更を比較できませんでした",
      not_changed: "このファイルに表示する変更はありません",
    },
    drop: {
      no_paths_selected: "このコミットから削除するファイルを 1 つ以上選択してください。",
      unborn: "リポジトリにまだコミットがないため、削除するものがありません",
      not_in_history: "このコミットは現在の履歴にありません。ログを更新してから再試行してください。",
      only_commit: "これはリポジトリで唯一のコミットで、削除すると空のリポジトリになります。代わりにリポジトリを削除してください。",
      merge_in_history: "このコミットと先端の間にマージがあり、削除するとそのマージが潰れます。代わりにコミットを revert してください。",
      index_dirty: "履歴の書き換えの前に、ステージした変更をコミットするかスタッシュしてください。",
      worktree_dirty: "履歴の書き換えの前に、変更をコミットするかスタッシュしてください。",
      conflicts: "未解決の競合を抱えたマージがまだ進行中です。解決するか中止してから履歴を書き換えてください。",
      failed: "コミットを削除できませんでした",
      partial_failed: "このコミットから変更を削除できませんでした。履歴とファイルは変更していません。",
    },
    edit: {
      refuse: {
        binary: "このファイルはテキストでないバイト列を含むため、ここでの編集でそのまま保存できませんでした。",
        encoding: "このファイルは UTF-8 テキストでないため、ここでの編集でそのまま保存できませんでした。",
        large: "このファイルはインラインエディターが開ける大きさを超えています。",
        lone_break: "テキストに単一のキャリッジ リターンだけで作られた改行が含まれており、git はこれを 1 行として数えません。行末スタイルを選んでから保存してください。",
        lone_cr: "このファイルは行の終わりが単一のキャリッジ リターンで、git はこれを改行として数えません。",
        not_file: "このパスは通常ファイルではないため、ここに編集できる内容がありません。",
        nothing_to_write: "書き込むものがありません: 空のファイルが改行で終わることはありません。",
        stale: "このファイルは開いた後にディスク上で変化したため、上書きしませんでした。読み込んでから編集を続けてください。",
      },
      save: {
        not_file: "このパスは通常ファイルでなくなったため、ファイルを保存しませんでした。",
        stale: "このファイルは保存の最中にディスク上で変化したため、上書きしませんでした。",
        too_large: "編集後のファイルは、このアプリがエディターから書き込める大きさを超えています。",
        unexpected_body: "保存した内容をテキストとして読み返せなかったため、詳細は不明です。",
      },
    },
    eol: {
      action: {
        commit_as_is: "そのままコミット",
        fix_and_commit: "修正してコミット",
      },
      autocrlf: {
        false: "オフ",
        input: "LF で保存し、ファイルはそのままにします",
        true: "LF で保存し、CRLF でチェックアウトします",
        unset: "未設定",
      },
      config_unusable: "このリポジトリには Git が読み込めない行末設定があるため、コミット前に何も確認できませんでした。",
      config_unreachable: "行末の修正を実行できませんでした。",
      nothing_selected: "確認するファイルが選択されていません。",
      write_failed: "行末の修正を一部のファイルに書き込めませんでした。",
      platform: {
        unix: "LF（Unix 慣例）",
        windows: "CRLF（Windows 慣例）",
      },
      profile: {
        crlf: "CRLF",
        empty: "なし",
        lf: "LF",
        lone_cr: "単独 CR",
        mixed: "混在",
      },
      refuse: {
        crlf_would_be_replaced_by_lf: "このファイルで CRLF が LF に置き換えられます",
        lf_would_be_replaced_by_crlf: "このファイルで LF が CRLF に置き換えられます",
      },
      safecrlf: {
        false: "オフ",
        true: "可逆でない変換を拒否します",
        warn: "警告して続行します",
      },
      target: {
        crlf: "CRLF",
        lf: "LF",
        platform: "プラットフォームの既定値",
      },
      unreadable: {
        attributes: "Git はこのファイルの行末規則を報告しなかったため、確認していません。",
        io: "このファイルを開けなかったため、確認していません。",
        missing: "このファイルはディスク上にないため、確認していません。",
        too_large: "このファイルはコミット前確認が読み込む大きさを超えているため、確認していません。",
      },
      warning: {
        crlf_to_lf: "コミットするとこのファイルの CR 行末は失われ、戻ってきません",
        lf_to_crlf: "チェックアウトするとこのファイルの LF 行末が CRLF になります",
      },
    },
    error: {
      bare_repository: "ベアリポジトリはワークベンチで開けません",
      crashed: "コマンド実行中に git が予期せず停止しました。何も変更されていません",
      credential_rejected: "リモートがサインインを拒否したか、git が資格情報を要求できませんでした。このホストに使っている資格情報を確認してください。",
      credential_helper_failed: "git が資格情報ヘルパーを実行できなかったため、資格情報は送信されませんでした。credential.helper 設定（git config --get-all credential.helper）と、ヘルパーが実行できることを確認してください。",
      destination_occupied: "移動先のフォルダーが空でないため、git はそこへ書き込みません。空のフォルダーを選んでください。",
      disk_full: "このリポジトリを格納しているディスクが満杯です。空きを作って再試行してください。",
      git_failed: "git コマンドが失敗しました",
      git_not_found: "PATH 上に git が見つかりません。git をインストールするか、その場所を設定してください。",
      git_version_unsupported: "この Git のバージョンは古すぎるため、コマンドライン機能は無効です。Git を更新するか、より新しい実行ファイルを指定してください。",
      git_unparsable_version: "設定された実行ファイルから Git のバージョンを読み取れませんでした。",
      host_key_unverified: "SSH がこのサーバーの身元を検証できなかったため、git は接続しませんでした。",
      index_lock: "別の Git 操作がこのリポジトリをまだ使用中です。他の Git クライアントを閉じて再試行してください。",
      internal: "内部エラーが発生しました。詳細はログを確認してください。",
      invalid_oid: "そのコミット ハッシュは有効なオブジェクト ID ではありません。ログからもう一度コピーしてください。",
      invalid_path: "このパスは開けません。存在するフォルダーを選択してください。",
      io: "ファイル操作が失敗しました",
      lfs_unavailable: "Git LFS が利用できないため、git は操作を完了できませんでした",
      none: "コマンドはエラーなく完了しました",
      not_a_repository: "このフォルダーは Git リポジトリではありません。親のフォルダーを開くか、クローンしてください。",
      not_found: "その Git オブジェクトはもう存在しません。更新して現在の状態を確認してください。",
      not_implemented: "設定された Git エンジンはこの操作をサポートしていません。",
      open_failed: "リポジトリを開けませんでした",
      object_corrupt: "ディスク上の一部のリポジトリ オブジェクトが破損しており、git はそれを読み込めません",
      operation_in_progress: "リベース、チェリーピック、revert、マージのいずれかがまだ進行中です。先に完了させるか中止してください。",
      porcelain_unsupported: "この Git のバージョンは要求されたコマンド形式をサポートしていません。Git を更新してください。",
      repo_not_found: "そのリポジトリはここで開かれていません",
      read_lane_busy: "このアプリはまだ他のリポジトリ読み込みに追いついています。しばらくしてから再試行してください。",
      write_lane_busy: "他のリポジトリ操作がまだ実行中です。これは開始していません。後で再試行してください。",
      source_not_a_repository: "そのアドレスは Git リポジトリではありません。アドレスまたは入力したパスを確認してください。",
      ssh_key_rejected: "リモートは渡された SSH キーを拒否しました。このホストにどのキーを使っているか確認してください。",
      too_many_repositories: "開いているリポジトリが多すぎます。いずれかを閉じてから他のものを開いてください。",
      transport_failed: "git がデータをやり取りする前にリモートとの接続が切れました",
      unsafe_ownership: "このリポジトリのフォルダーは別のユーザーアカウントに属しているため、git は開きません。",
      window_limit: "開いているウィンドウが多すぎます。いずれかを閉じて再試行してください。上限は {{context}} です。",
      window_open_failed: "新しいウィンドウを開けませんでした（{{context}}）。",
      write_blocked: "git はリポジトリに書き込めませんでした。フォルダーが存在して書き込みを許可しているか確認してください。",
    },
    fetch: {
      auth_failed: "フェッチ中の認証に失敗しました",
      cancelled: "フェッチはここで停止し、以下のリモートには接続していません",
      complete: "すべてのリモートをフェッチしました",
      failed: "フェッチに失敗しました",
      one_cancelled: "リモートの完了前にフェッチが停止しました",
      one_complete: "フェッチが完了しました",
      partial: "一部のリモートはフェッチしましたが、次が失敗しました:",
      unshallow_redundant: "このリポジトリはすでに完全な履歴を持っているため、深く取得する残りがありません",
    },
    frame: {
      checksum: "応答が転送中に破損したため破棄しました。再試行してください。",
      count: "応答に一部が欠けていたため使いませんでした。再試行してください。",
      expired: "この回答は大きすぎてこれ以上待てませんでした。再試行してください。",
      not_a_frame: "応答がこのバージョンで読めない形式で返ってきました。アプリを更新してください。",
      over_cap: "応答が 1 メッセージの上限より大きかったです。再試行してください。",
      truncated: "応答が途中で切れて返ってきました。再試行してください。",
      version: "応答はこのバージョンが理解できない新しいメッセージ形式を使っています。アプリを更新してください。",
    },
    gitop: {
      idle: "進行中の操作はありません",
      merging: "マージ進行中",
      rebasing: "リベース進行中",
      cherry_picking: "Cherry-pick 進行中",
      reverting: "Revert 進行中",
      conflict_blocked: "残りの競合を先に解決してください",
    },
    head: {
      detached: "現在どのブランチもチェックアウトされていません。作業を続けるブランチを選んでください。",
      failed: "HEAD を解決できませんでした",
    },
    history_order: {
      too_far: "これらのコミットは履歴上で、1 操作あたり {{context}} コミットの上限より離れています。数件ずつ適用してください。",
      stale_selection: "選択したコミットのうち {{context}} 件はもうこの履歴にありません。ログを更新して選び直してください。",
    },
    hostkey: {
      alias_unresolved: "このアドレスのホスト名は SSH 設定由来で解決できませんでした。~/.ssh/config のエイリアスを確認してください",
      line_body: "そのエントリのキーデータをキーとして読み取れません",
      line_control: "そのエントリに known_hosts に使えない文字が含まれています",
      line_fields: "そのエントリには known_hosts のエントリに必要な部分がありません",
      line_pattern: "そのエントリのホスト部分は、書かれたままでは使えません",
      line_shape: "そのエントリは有効な known_hosts のキー行ではないため、何も書き込みませんでした",
      line_type: "そのエントリは、この SSH が認識しないキー タイプを指定しています",
      no_home: "ユーザー フォルダーが見つからず、known_hosts の場所を特定できませんでした",
      not_ssh: "このリモートはもう SSH アドレスではないため、確認するホスト キーがありません",
      not_ssh_url: "このアドレスは SSH アドレスではないため、確認するホスト キーがありません",
      probe_failed: "ホストに接続して、提示されているキーを読み取れませんでした",
      tool_output: "SSH キー ツールが読み取れないものを返したため、指紋を表示できませんでした",
      tool_unavailable: "git に同梱の SSH キー ツールを起動できなかったため、ホスト キーを検証できませんでした",
      write_failed: "ホスト キーを known_hosts に書き込めませんでした",
    },
    identity: {
      email_invalid: "有効なメールアドレスを入力してください",
      missing: "コミットの前に user.name と user.email を設定してください",
      name_required: "作成者名を入力してください",
    },
    ignore: {
      address: {
        unsupported: "そのファイルはこのアプリが編集できる ignore ファイルではありません。",
      },
      exclude: ".git/info/exclude に追加",
      gitignore: ".gitignore に追加",
      not_untracked: "無視できるのは未追跡ファイルだけです",
      nothing_selected: "無視するファイルを 1 つ以上選択してください",
      read: {
        too_large: "この ignore ファイルは大きすぎてここでは編集用に開けません。",
      },
      save: {
        stale: "この ignore ファイルは開いた後にディスク上で変化したため、保存前に読み込んでください。",
        too_large: "この ignore ファイルは大きすぎてここから保存できません。",
      },
    },
    image: {
      file_too_large: "ディスク上のファイルが大きすぎてここで読み取れません。",
      file_unreadable: "ディスク上のファイルを読み取れませんでした。",
      malformed_header: "この画像のヘッダーは現実的でない寸法を主張しているため、何もデコードしませんでした。ファイルが不完全な可能性があります。",
      missing_side: "比較のその側にこのファイルは存在しません。",
      too_many_bytes: "この画像ファイルは大きすぎてここでプレビューできません。",
      too_many_pixels: "この画像はここでプレビューできる像素数を超えています。",
      unsupported_format: "この画像形式にはプレビューがありません。",
    },
    index: {
      failed: "ステージ済み一覧を読み込むか保存できませんでした。理由を詳細で確認してください。",
    },
    init: {
      unavailable: "このビルドではリポジトリの初期化は利用できません",
    },
    job: {
      cancelled: "操作をキャンセルしました",
      auto_fetch: "自動フェッチ",
      clone: "クローン",
      commit: "コミット",
      fetch: "フェッチ",
      fetch_all: "すべてのリモートをフェッチ",
      fetch_unshallow: "不足している履歴をダウンロードしています",
      fsck: "リポジトリ検査",
      op: "Git 操作",
      pull: "更新（プル）",
      update: "プロジェクト更新",
      push: "プッシュ",
      pushTag: "タグをプッシュ",
      submodule_update: "サブモジュールの内容を取得しています",
      probe_host_key: "サーバーの身元を確認しています",
      lfs_fetch: "LFS オブジェクトをダウンロードしています",
      lfs_pull: "ファイル内の LFS ポインターを実データに置き換えています",
      lfs_push: "LFS オブジェクトをアップロードしています",
      deleteRemoteBranch: "リモートブランチを削除",
    },
    lfs: {
      unavailable: "Git LFS を実行するコンポーネントが起動していないため、このウィンドウでは Git LFS の機能を利用できません。",
      available: "Git LFS は利用できます",
      binary_missing: "Git LFS がインストールされていないため、大きなファイルはポインターのままです。",
      version_too_old: "この Git LFS のバージョンは古すぎてオブジェクトを転送できません。Git LFS を更新してから再試行してください。",
      version_unreadable: "この Git LFS のバージョンを特定できなかったため、大きなファイルはポインターのままです。Git LFS のインストールを確認してください。",
      not_initialised: "このリポジトリは Git LFS の設定がされていないため、オブジェクトは転送されません。 git lfs install を実行して設定してください。",
      state_unknown: "このリポジトリの Git LFS 設定を読み込めなかったため、オブジェクトは転送されません。ファイルはポインターのままです。",
      paths_unreadable: "選択した一部のファイルの内容を読み込めなかったため、オブジェクトは転送しませんでした。状態を更新して選択を確認し、転送を再度開始してください。",
      initialised: {
        yes: "このリポジトリは Git LFS の設定が終わっています",
        no: "このリポジトリは Git LFS の設定がされていません",
        unknown: "Git LFS の設定状態を読み込めませんでした",
      },
      filters: {
        absent: "このリポジトリには Git LFS の内容フィルターが設定されていません。",
        partial: "Git LFS の内容フィルターが一部しか設定されていないため、大きなファイルについてこのリポジトリが何を保存するか予測できません。",
        complete: "Git LFS の内容フィルターは設定されています。",
      },
      hooks: {
        owned: "Git LFS の Hooks はすでにここにインストールされています。",
        none: "このリポジトリには Hooks がインストールされていません。",
        foreign: "このリポジトリには Git LFS の所有でない Hooks があるため、設定するとそれらを置き換えます。",
      },
      hook_spawn_failed: "Git LFS のチェックアウト Hook を起動できませんでした。",
      remote_missing_object: "サーバーに Git LFS オブジェクトがないため、このファイルをダウンロードできません。",
      missing_local_object: "このマシンに Git LFS オブジェクトがないため、アップロードできません。先にフェッチしてください。",
      transport: "Git LFS はサーバーに接続できませんでした。",
      smudge_failed: "Git LFS はファイルを実データに置き換えられなかったため、作業ツリーに内容が欠けている可能性があります。",
      unknown_failure: "Git LFS の操作が失敗しました。",
      plan: {
        ready: "オブジェクトは転送の準備ができています",
        nothing_to_do: "この選択範囲はすべてすでにここに揃っています",
        empty_scope: "ファイルが選択されていないため、転送するものがありません。",
        no_eligible_paths: "選択したファイルのうち Git LFS に保存されているものはありません。",
        unaddressable_scope: "Git LFS はファイル {{context}} を名前で指定できません。名前に ( , [ ? * のいずれかを含み、Git LFS はこれをリストの区切りまたはワイルドカードとして読み、名前の一部として扱いません。何も転送していません。全ファイルの転送は動作しますが、リポジトリ全体を取得します。",
        push_oids_unresolved: "選択した一部のファイルの裏にある Git LFS オブジェクトがローカルで不明なため、リポジトリ全体のアップロードでしか送れません。何もアップロードしていません。",
        stale: "この転送の計画の元になったファイルは、リポジトリの報告と合わなくなったため、何も転送しませんでした。リポジトリの状態を更新して選択を確認し、転送を再度開始してください。",
      },
      spawn: {
        no_dry_run: "この操作に Git LFS にプレビューがないため、何も実行しませんでした。",
        empty_oid_list: "アップロードは送るオブジェクトを指定しなかったため、何もアップロードしませんでした。",
        missing_remote: "アップロードにオブジェクトを送るリモートがなかったため、何もアップロードしませんでした。",
      },
      push: {
        no_remote: "Git LFS がオブジェクトをプッシュできるリモートがこのリポジトリにないため、何もアップロードしませんでした。まずリモートを追加してください。",
      },
      install: {
        failed: "このリポジトリに Git LFS を設定できませんでした。報告内容は詳細を確認してください。",
      },
      entry: {
        needs_transfer: "転送が必要です",
        transfer_not_needed: "オブジェクトはすでにこのマシンにあります",
        content_present: "実データはすでに作業ツリーにあります",
        not_lfs_tracked: "Git LFS には保存されていません",
        malformed_pointer: "ポインターファイルの形式が正しくないため触りません",
        missing_local_object: "オブジェクトがローカルにありません——アップロードは失敗します",
      },
    },
    log: {
      commit_not_found: "このコミットはもう到達できません",
      invalid_path: "パス フィルターは有効なリポジトリ パスではありません",
      invalid_regex: "フィルターは有効な正規表現ではありません",
      no_start: "ログの開始点になるブランチまたはコミットを選択してください",
    },
    longpaths: {
      blocked: "パスが Windows の許容長を超えているため、git を処理できませんでした。長パスサポートを有効にして再試行してください。",
      warning: "一部のパスが Windows の許容長を超えているため、git はすべてのパスを読み込めず、この一覧は不完全な可能性があります。長パスサポートを有効にしてください。",
    },
    merge: {
      failed: "マージに失敗しました",
      stopped_on_conflict: "マージは解決が必要な競合で停止しました",
    },
    merge_pick: {
      needs_choice: "このコミットはマージであるため親が複数あります。適用前に、どの親に対して変更を保つかを選択してください。",
      not_a_merge: "このコミットの親は 1 つだけなので、選ぶべきメインラインがありません。指定なしで再実行してください。",
      mainline_out_of_range: "選んだメインラインはこのコミットの親の 1 つではありません。ブランチがもう一度マージされた可能性があります。選び直してください。",
      mainline_not_positive: "メインラインは 1 から数えるため、0 や負の値にはできません。一覧から親を選択してください。",
    },
    object: {
      invalid: "その名前は有効な Git オブジェクトを指していません。ブランチ、タグ、コミットを選び直してください。",
    },
    oplog: {
      io: "操作履歴を書き込めませんでした",
      parse: "操作履歴が破損しています",
    },
    pathspec: {
      no_match: "そのパスに一致するファイルがリポジトリにありません",
    },
    pull: {
      auth_failed: "更新中の認証に失敗しました",
      blocked: {
        local_changes: "未コミットの変更が更新で上書きされてしまいます",
        untracked: "ここにある未追跡ファイルが更新で上書きされてしまいます",
      },
      conflicting_flags: "これらの更新オプションは組み合わせできません",
      failed: "更新に失敗しました",
      flags_not_applicable: "これらのオプションはマージによる更新にのみ適用されます",
      invalid_options: "更新オプションが無効です",
      no_current_branch: "Detached HEAD には更新すべきブランチがありません",
    },
    push: {
      auth_failed: "プッシュ中の認証に失敗しました",
      detached: "Detached HEAD はプッシュできません",
      failed: "プッシュに失敗しました",
      hook_declined: "このブランチに対するサーバー側の規則により、リモートがプッシュを拒否しました",
      no_destination: "このブランチにはプッシュ先のリモートリポジトリがありません。先にリモートを追加してください。",
      no_head: "プッシュするコミットがありません",
      remote_checked_out: "プッシュ先のリポジトリは自身の作業コピーでこのブランチをチェックアウト中のため、更新を受け付けません。別のブランチをプッシュするか、リモートをベアリポジトリにしてください。",
      rejected: "リモートに新しいコミットがあるため、プッシュが拒否されました",
      shallow_rejected: "これは浅いクローンです。履歴の一部が一度もダウンロードされておらず、リモートはその欠落部分の上に作られたコミットを受け付けません。",
      unsupported_combo: "これらのプッシュオプションは組み合わせできません",
    },
    rebase: {
      failed: "リベースは完了前に停止しました。解決するか中止してから再試行してください。",
      pause: {
        applying: "リベースはパッチを 1 件ずつ適用しています。",
        awaiting: "リベースはこのコミットで一時停止し、続行を待っています。",
        conflicts: "リベースは競合で一時停止しています。",
        editing: "リベースはこのコミットの Amend ができるように一時停止しています。",
      },
      stopped_on_conflict: "リベースはコミットが競合したため停止しました。解決してから続けてください。",
      skip_drops_unrelated_work: "このコミットをスキップすると、競合解決ではない未コミットの変更 {{context}} が破棄され、git はそれをやりながら成功と表示します。復元する方法はありません。先にそれらの変更を仕上げるかスタッシュするか、まず名前を挙げて確認するバナーの「スキップ」を使ってください。",
      abort_drops_unrelated_work: "このリベースを中止すると、競合解決ではない未コミットの変更 {{context}} が破棄され、git はそれをやりながら成功と表示します。復元する方法はありません。先にそれらの変更を仕上げるかスタッシュするか、まず名前を挙げて確認するバナーの「中止」を使ってください。",
    },
    recovery: {
      applied: {
        longpaths: "このリポジトリの長パスサポートを有効にしました",
        trusted: "git はこのリポジトリを信頼しました",
      },
      clone_from_origin: "リモートから新しくコピーをクローンする",
      fsck: {
        clean: "リポジトリ検査では破損は見つかりませんでした",
        corrupt: "git はいくつかのリポジトリ オブジェクトを読み込めないため、履歴が不完全な可能性があります",
        unclassified: "リポジトリ検査はこのプログラムで解釈できない回答を返して終了しました",
        unreachable: "どのブランチからも到達できなくなったオブジェクトがありますが、これは正常で修復は不要です",
      },
      discard_untracked_and_retry: "未追跡ファイルを削除して再試行する",
      fetch_unshallow: "不足している履歴をダウンロードする",
      install_lfs: "Git LFS をインストールする",
      none: "この失敗に安全な自動修復はありません",
      open_conflict_resolution: "競合を解決する",
      open_operation_status: "操作状態を開く",
      open_remote_setup: "リモートを管理する",
      open_signing_settings: "署名設定を開く",
      pull_then_retry: "プルしてからもう一度プッシュする",
      retry_same_command: "再試行する",
      retry_with_auth: "新しい資格情報で再試行する",
      review_host_key: "ホスト キーを確認する",
      run_fsck: "リポジトリに破損がないか検査する",
      set_config_and_retry: "推奨設定を適用して再試行する",
      set_identity: "身元を設定する",
      stash_then_retry: "変更をスタッシュして再試行する",
      trust_repository: "このリポジトリを信頼する",
    },
    ref: {
      locked: "ロック ファイルが邪魔をしているため、git は ref を更新できませんでした。他の Git プロセスを閉じて再試行してください。",
    },
    refname: {
      at_brace: "ref 名に \"@{\" は使えません",
      component_lock: "ref 名の構成要素を \".lock\" で始めることはできません",
      component_start_dot: "ref 名の構成要素を \".\" で始めることはできません",
      consecutive_slashes: "ref 名に連続したスラッシュは使えません",
      control_or_space: "ref 名に空白または制御文字は使えません",
      double_dot: "ref 名に \"..\" は使えません",
      empty: "ref 名を空にすることはできません",
      forbidden_char: "名前に ref で許可されていない文字が含まれています",
      invalid: "有効な Git ref 名を入力してください",
      leading_dash: "ref 名を \"-\" で始めることはできません",
      leading_dot: "ref 名を \".\" で始めることはできません",
      lone_at: "ref 名を \"@\" だけにすることはできません",
      trailing_dot: "ref 名を \".\" で終わることはできません",
      trailing_slash: "ref 名を \"/\" で終わることはできません",
    },
    remote: {
      empty_url: "リモート URL を入力してください",
      invalid_name: "有効なリモート名を入力してください",
      invalid_url: "有効なリモート URL またはパスを入力してください",
      name: "リモート名を入力してください",
      not_found: "その名前のリモートはこのリポジトリに存在しません",
    },
    repair: {
      unavailable: "このプログラムの Git 操作は検査・修復機能のないコンポーネントが提供しているため、このリポジトリを検査または修復できません",
    },
    repo: {
      unborn: "リポジトリにまだコミットがありません",
      audit_unavailable: "このプログラムは実行可能な Git 設定についてこのリポジトリを検査できなかったため、この操作を実行しませんでした",
    },
    reset: {
      failed: "リセットは完了しませんでした。更新して現在の状態を確認してください。",
      hard_drops_work: "ここでのハード リセットは未コミットの追跡変更 {{context}} を破棄し、git はそれをやりながら成功と報告します。復元する方法はありません。先にそれらの変更をスタッシュするかコミットするか、名前を挙げて確認するコミット一覧または reflog からリセットを実行してください。",
    },
    restore: {
      nothing_selected: "このコミットから取得するファイルを 1 つ以上選択してください",
      missing_in_commit: "このコミットにそのファイルは含まれていません",
      not_a_file: "その名前はコミット内でフォルダーまたはサブモジュールであり、単一のバージョンを取得できるファイルではありません",
      blocked_unmerged: "このファイルにはまだ未解決の競合があるため、復元するとあなたの解決内容が破棄されます。",
      blocked_untracked: "ここにあるファイルは Git に追跡されていないため、復元すると取り消し不能な上書きになります。",
      blocked_occupied_directory: "この名前のフォルダーを作るべき場所にファイルが立っています。復元するとそのファイルを削除してしまいます。",
      incomplete: "復元は完了せず、一部のファイルはすでに置き換わっている可能性があります。これは元に戻せません——更新して現在の状態を確認してください。",
    },
    revert: {
      no_file_changes: "そのコミットは選択したファイルを変更していません",
      no_commit_with_paths: "ファイル単位の revert は常にその変更をステージしたまま残します。ステージせずに revert するにはファイル選択を解除してください。",
      mainline_with_paths: "ファイル単位の revert は常にコミットの第一親と比較します。別の親を選ぶにはファイル選択を解除してください。",
      failed: "コミットを revert できませんでした",
      stopped_on_conflict: "revert はコミットが競合したため停止しました。解決してから続けてください。",
      rename: "このファイルは名前変更されているため、この diff が削除する行は古い名前に属し、変更ブロックごとにもとに戻せません。これらの行は自分で編集してください。",
      gitlink: "このパスはサブモジュールで、ファイルの行ではなくコミットを記録するため、ここに revert すべき変更ブロックがありません。",
      new_file: "このファイルにはまだコミット済みバージョンがないため、どこかから来てそこに戻すべき行がありません。消したい行は自分で編集して消してください。",
      binary: "このファイルはバイナリ、または行単位で比較するには大きいため、ここに revert すべき変更ブロックがありません。",
      worktree_missing: "このファイルはディスク上から削除されているため、ここに revert する行がありません。ファイルをロールバックして戻してください。",
      lossy_bytes: "このファイルの行末またはバイトは行単位の書き込みで正確に復元できないため、変更ブロックには手をつけませんでした。ファイル全体をロールバック——他の変更も一緒に破棄されます——するか、これらの行を自分で編集してください。",
      whitespace_display_mismatch: "空白を無視しているためこのファイルの一部の変更が表示されておらず、画面の変更ブロックはこの書き込みが使うブロックと一致しないため、ファイルは変更していません。空白の無視をオフにしてから再度選択してください。",
      empty_selection: "変更ブロックが選択されていません。revert する行を先に選択してください。",
      stale_hunk: "このファイルの変更ブロックはもう画面のものと一致しないため、何も revert しませんでした。diff を更新してから再度 revert してください。",
      stale_view: "この diff の算出後にファイルがディスク上で変化したため、diff を更新してから再度 revert してください。",
      changed_nothing: "この変更ブロックを revert してもファイルは現在とまったく同じになります。",
    },
    revision: {
      unknown: "git はこのリポジトリでそのリビジョンまたはパスを見つけられませんでした",
    },
    reword: {
      failed: "コミットメッセージを変更できませんでした",
    },
    rollback: {
      conflicts_blocked: "ロールバックする前に競合を解決してください",
      nothing_selected: "ロールバックするファイルを 1 つ以上選択してください",
    },
    session: {
      path_not_changed: "ファイルはディスク上で変化していません",
    },
    settings: {
      future_schema: "設定ファイルはより新しいバージョンによって書き込まれており、読み込めません",
      io: "設定ファイルを読み書きできませんでした",
      parse: "設定ファイルは有効な JSON ではありません",
      context_range: "そのコンテキストサイズは diff 設定の許容範囲外です。",
      zoom_range: "そのズーム レベルは外観設定の許容範囲外です。",
      config_dir: "設定と操作ログ",
      logs_dir: "アプリのログ",
      cache_dir: "キャッシュ",
      dir_unwritable: "このフォルダーを作成できなかったため、開けません。",
      launch_failed: "ファイル マネージャーを開けませんでした",
      over_cap: "設定ファイルはこのバージョンが読み込む上限（{{context}}）を超えています。あなたのファイルは変更していません。",
    },
    stage: {
      failed: "ステージ済み集合を変更できませんでした。何もステージしていません。",
    },
    staging: {
      threeway: {
        gitlink: "このパスはサブモジュールで、ファイル内容ではなくコミットを記録します。サブモジュール全体をステージしてください。",
        binary: "このファイルはバイナリのため、バージョン間に出し入れする行がありません。ファイル全体をステージしてください。",
        oversized: "このファイルは大きすぎてバージョンごとには表示できません。diff ビューアーで確認するか、ファイル全体をステージしてください。",
        no_head: "このリポジトリにはまだコミットがないため、比較すべきリポジトリ側バージョンがありません。ファイル全体をステージしてください。",
        unmerged: "このファイルにはまだ解決すべき競合があり、バージョンが確定していません。先に競合を解決してください。",
        too_large: "これらのバージョンの差が多すぎて確実に行を対応付けできないため、何もステージしませんでした。ファイル全体をステージしてください。",
        stale: "バージョンを読み込んでからこのファイルが変化したため、画面の選択ももはや一致していません。何もステージしていません——比較を更新して選び直してください。",
      },
    },
    stash: {
      empty_scope: "選択したファイルにローカルの変更がないため、スタッシュされるものがありません",
      failed: "スタッシュ操作に失敗しました",
      in_progress: "進行中のマージ、リベース、チェリーピック、revert を完了または中止してからスタッシュしてください",
      invalid_selector: "stash@{0} のようなスタッシュ エントリを入力してください",
      keep_index_conflict: "「ステージした変更を保持」は選択したファイルのスタッシュと組み合わせできません",
      not_found: "そのスタッシュ エントリはもう存在しません",
      nothing_to_stash: "スタッシュするローカルの変更がありません",
      rename_conflict: "邪魔をしていたファイルをリネームする前に変わられたため、何もリネームできず、スタッシュ エントリは一覧に残っています",
      rename_failed: "ファイルをリネームできなかったため、スタッシュ エントリを適用しませんでした。いずれかのファイルをプログラムが開いたままか、読み取り専用です。",
      rename_no_room: "じゃまをしているファイルを 1 つもリネームできませんでした。使える名前がすべて埋まっています。フォルダーでいずれかを削除または名前変更してから再試行してください。",
      restore_partial_file: "エントリはスタッシュ一覧のまま残っています。追跡ファイルへの変更は適用されましたが、未追跡ファイルは名前がフォルダー内で既に使われているため復元できませんでした。始末するには、いま適用した変更をコミットするか元に戻してじゃまのファイルをどかし、それからエントリをもう一度適用してください——むやみに再試行しても、いま適用済みの変更が新たにじゃまになるため失敗します。",
      restore_partial_dir: "エントリはスタッシュ一覧のまま残っています。追跡ファイルへの変更は適用されましたが、未追跡ファイルはフォルダーを作るべき場所にファイルが立っているため復元できませんでした。始末するには、いま適用した変更をコミットするか元に戻してそのファイルをどかし、それからエントリをもう一度適用してください——むやみに再試行しても、いま適用済みの変更が新たにじゃまになるため失敗します。",
      restore_partial_unnamed: "エントリはスタッシュ一覧に残り、一部は適用されましたが、残りは復元できず、git はじゃまのものを教えていません。いま適用された変更を確認してエントリがまだ書き込みたい分の場所を空け、それからエントリをもう一度適用してください。",
    },
    status: {
      failed: "作業ツリーに変更がないか確認できませんでした",
    },
    submodule: {
      parse_key_without_section: ".gitmodules に、最初の [submodule] セクションより上に設定があります",
      parse_unterminated_section: ".gitmodules に、閉じ \"]\" のないセクションヘッダーがあります",
      parse_unterminated_quote: ".gitmodules に、閉じ引用符のない引用値があります",
      parse_invalid_key: ".gitmodules に、「=」より前に設定名のない値があります",
      parse_invalid_escape: ".gitmodules に、Git config が許可しないバックスラッシュ エスケープが使われています",
      parse_missing_name: ".gitmodules の [submodule] セクションに名前がありません",
      parse_missing_field: ".gitmodules のサブモジュールに path が設定されていません",
      parse_invalid_path: ".gitmodules のサブモジュールのパスがリポジトリ内のパスではありません",
      parse_duplicate_path: ".gitmodules の 2 つのサブモジュールが同じパスを指しています",
      parse_record: "git がこのバージョンで読めないサブモジュール状態を報告しました",
      unconfigured: "このサブモジュールは .gitmodules にエントリがないため、クローン元の URL がありません。対応を追加するか、記録されたフォルダーを削除してください。",
      missing_url: ".gitmodules にこのサブモジュールのエントリがありますが、url 設定がありません。URL を追加してから再試行してください。",
      commit_missing: "このサブモジュールが記録するコミットはもうそのリモートに存在しないため、取得できません。親リポジトリ側の記録コミットを更新してください。",
      transport_blocked: "git はローカルフォルダー パスからのサブモジュールのクローンを拒否します。子リポジトリを http:// または ssh:// で配信するか、自分でクローンしてください。",
      path_not_found: "そのパスにもうサブモジュールは記録されていません。一覧を更新して現在の状態を確認してください。",
      not_initialized: "このサブモジュールは初期化されていないため、内容がクローンされていません。初期化してから再試行してください。",
      already_registered: "そのパスにはすでにサブモジュールがあるため、二重に追加できません。別のパスを選んでください。",
      child_dirty: "未コミットの変更があるため、git はこのサブモジュールを動かすことを拒否し、それらの変更はそのままです。破棄することが目的の場合だけ「強制」付きで再度更新してください。",
      child_untracked: "ここにある未追跡ファイルが上書きされるため、git はこのサブモジュールのチェックアウトを拒否し、そのファイルはディスクに残っています。どのコミットにも含まれないため、「強制」はそれを完全に削除してしまいます——先にサブモジュールを開いて対処してください。",
      child_blocked: "そのフォルダーにすでにファイルがあるため、git はサブモジュールをそこへクローンしませんでした。git はそれらのファイルに触れていません。フォルダーを空にするか移動してから再試行してください。",
      clone_failed: "サブモジュールをクローンできなかったため、内容を取得しませんでした。理由は以下にあります: リポジトリの名前変更、アクセス不足、ネットワークなし。このリポジトリの他は何も変更していません。",
      path_empty: "リポジトリ内のサブモジュール フォルダーのパスを入力してください。",
      path_option_like: "サブモジュールのパスをダッシュで始めることはできません。そうでないフォルダー名を選んでください。",
      path_absolute: "サブモジュールのパスはリポジトリ ルートからの相対です。先頭のスラッシュまたはドライブレターを削除してください。",
      unavailable: "サブモジュール操作には Git コマンドラインが必要ですが、このビルドには与えられていません。上の一覧は引き続きリポジトリを反映しています。",
      selection_empty: "まずサブモジュールを 1 つ以上選択してください。このアプリは選択なしでリポジトリ内の全サブモジュールへの更新を実行しません。",
      config_framing: "git はサブモジュール設定をこのバージョンで読めない形で報告したため、古さのマークを利用できません。サブモジュールは変更していません。",
    },
    sync: {
      update: {
        park_failed: "ローカルの変更を退避できなかったため、更新を開始しませんでした。何もフェッチ、マージ、リベース、削除していません。",
        protected_refused: "受信側の対象ブランチが保護されているため、リモートへリセットする更新は拒否されました。更新は実行されておらず、すでに退避した変更があればスタッシュ エントリに残っています。",
        pull_failed: "更新は拒否され、退避した変更を戻すこともできませんでした。それらはスタッシュ エントリに残っており、リポジトリは変更していません。",
        prune_unavailable: "どのリモート追跡 ref が古いかを git に尋ねられなかったため、この報告のブランチ削除の部は不完全な可能性があります。",
        skip_current: "現在チェックアウト中のブランチであるため保持しました",
        skip_delete_failed: "git がブランチの削除を拒否したため保持しました。拒否理由は詳細にそれ自身の報告があります",
        skip_protected: "保護ブランチ一覧に載っているためブランチを保持しました",
        stash_kept: "更新はしましたが、スタッシュした変更を復元できなかったためスタッシュ一覧に残っています",
      },
    },
    tag: {
      create_failed: "タグを作成できませんでした",
      delete_failed: "タグを削除できませんでした",
      exists: "同じ名前のタグがすでに存在します",
      not_found: "タグはもう存在しません",
    },
    tools: {
      diff_tool: "外部 diff ツールの設定",
      external_editor: "外部エディターの設定",
      not_configured: "この操作に外部ツールが設定されていません",
      role_missing: "外部ツールが、この操作にないファイルを要求しています",
      staged_not_file: "このパスは通常ファイルではないため、外部ツールが開くファイル内容がありません。",
      staged_oversized: "このファイルはこのアプリが読み込む大きさ（{{context}}）を超えているため、外部ツールを開きませんでした。",
      template_invalid: "ツールのコマンド テンプレートが使える形式ではありません",
      name_unsupported: "ツールのプログラム名を安全に起動できません",
      merge_tool: "外部マージ ツールの設定",
      launch: "外部ツールを準備できませんでした",
      launch_failed: "外部ツールのコマンドを開始できませんでした",
      terminal: "外部ターミナルの設定",
    },
    undo: {
      no_commit: "この操作には戻るべきコミットがありません",
      root_commit: "初期コミットはこの方法で取り消せません",
    },
    unstage: {
      binary: "このファイルはバイナリ、または行単位で比較するには大きすぎます。ファイル全体をアンステージしてください。",
      conflicts_blocked: "行をアンステージする前に競合を解決してください",
      gitlink: "このパスはサブモジュールで、アンステージするファイルの行がありません。サブモジュール全体をアンステージしてください。",
      new_file: "このファイルは新規のため、すべての行がまとめて追加されたものです。ファイル全体をアンステージしてください。",
      nothing_selected: "アンステージする変更行を 1 つ以上選択してください",
      nothing_staged: "このファイルにもうステージされたものはありません。変更一覧を更新して現在の状態を確認してください。",
      rename: "このファイルは名前変更されているため、行を 1 つずつアンステージできません。ファイル全体をアンステージしてください。",
    },
    update: {
      busy: "更新はすでにダウンロード中です。完了を待つか、アプリを再起動して再試行してください。",
      check: {
        signature: "更新の署名が告知したバージョンと一致しないため、インストールしませんでした",
        misconfigured: "このバージョンのアプリは有効な更新アドレスなしで公開されました",
        endpoint_error: "このバージョンが公開時に使った更新アドレスを利用できません",
        network: "更新サーバーに接続できませんでした。接続を確認して再試行してください。",
        target_missing: "更新サーバーにこのプラットフォーム向けのリリースがまだありません",
      },
      delivery: {
        system_package: "このコピーのアプリはシステムのパッケージ マネージャーが管理しているため、更新もそこから行われます",
        platform_unsupported: "このプラットフォームにはアプリ内アップデータがないため、新しいバージョンを手動でインストールしてください",
        not_provisioned: "このビルドのアプリには自身の更新チャネルがありません",
      },
      hold: {
        policy_disabled: "設定で自動更新チェックがオフになっています",
        manual_only: "自動更新チェックがオフのため、アプリは指示があったときだけ尋ねます",
        delivery_unavailable: "このコピーのアプリは更新を自分でインストールできません",
        throttled: "アプリは最近更新についてすでに尋ねています",
      },
      install: {
        network: "更新をダウンロードできませんでした。再試行してください。",
        signature: "ダウンロードした更新は署名チェックに合格しなかったため、インストールしませんでした",
        pending: "インストール-ready なダウンロード済み更新がまだありません",
        stale: "そのバージョンはもうダウンロードしたものではありません。もう一度更新を確認してください。",
      },
      no_update: "更新サーバーにこのプラットフォーム向けに公開されたものはありません",
      suppressed: {
        unparsable: "公開されたバージョン番号を解釈できませんでした",
        not_newer: "あなたはこのバージョンか、それより新しいバージョンをすでに使っています",
        prerelease_on_stable: "プレリリースが利用できますが、安定チャネルにはプレリリースが配信されません",
        skipped: "あなたはこのバージョンをスキップすることを選びました",
      },
      unavailable: "このビルドのアプリは更新を確認できません",
    },
    upstream: {
      invalid: "設定済みリモートの <remote>/<branch> を使ってください",
    },
    watcher: {
      disabled: "自動変更検出が利用できないため、ファイルは更新したときだけ確認されます",
      overflow: "一部のファイル通知がスキップされたため、変更一覧が一時的に遅れる可能性があります",
      parked: "他のリポジトリで作業している間このリポジトリは保留されているため、その変更一覧は更新されていません",
      polling: "自動変更検出が制限されているため、ファイルはタイマーで確認されます",
    },
    worktree: {
      already_locked: "このワークツリーはすでにロックされています",
      already_registered: "そのブランチは別のワークツリーでチェックアウトされています",
      branch_exists: "同じ名前のブランチがすでに存在します",
      branch_in_use: "そのブランチは別のワークツリーでチェックアウトされています",
      branch_name_required: "新しいブランチの名前を入力してください",
      detach_conflict: "detached ワークツリーで新しいブランチを同時に作成することはできません",
      dirty: "このワークツリーに未コミットまたは未追跡のファイルがあるため、何も削除しませんでした",
      failed: "git はワークツリー操作を完了できませんでした",
      is_main: "ここはメインの作業コピーのため、ここから削除できません",
      locked: "このワークツリーはロックされています。削除前にロックを解除してください",
      not_a_worktree: "このパスは登録済みワークツリーではありません",
      not_locked: "このワークツリーはロックされていません",
      origin_required: "チェックアウトするコミットまたはブランチを選んでください",
      path_empty: "ワークツリーの場所を入力してください",
      path_exists: "その場所にファイルまたはフォルダーがすでに存在します",
      path_in_git_dir: ".git フォルダーの中にワークツリーは作成できません",
      path_invalid: "その場所にパスで使えない文字が含まれています",
      path_leading_dash: "その場所を \"-\" で始めることはできません",
      path_rejected: "git がその場所を拒否しました",
      request_invalid: "既存のブランチか新しいブランチ名のどちらかを選んでください。両方は選べません",
      unavailable: "ワークツリー管理にはコマンドラインの git レーンが必要です",
    },
  },
  'ko-KR': {
    blame: {
      failed: "이 파일의 blame을 불러올 수 없습니다",
    },
    blob: {
      too_large: "저장된 이 파일의 버전이 너무 커서 여기서 열 수 없습니다.",
    },
    branch: {
      checked_out: "해당 브랜치는 이미 체크아웃되어 있습니다",
      create_failed: "브랜치를 만들 수 없습니다",
      delete_failed: "브랜치를 삭제할 수 없습니다",
      exists: "이름이 같은 브랜치가 이미 있습니다",
      lookup_failed: "저장소에서 브랜치를 읽을 수 없습니다",
      not_found: "브랜치가 더 이상 존재하지 않습니다",
      not_merged: "브랜치가 완전히 병합되지 않았습니다. 강제 삭제로 제거하십시오",
      protected: "브랜치가 보호되어 있어 이 작업이 차단되었습니다. 설정의 보호 브랜치를 참조하십시오. 저장소 재설정 전역 목록을 대체하며, \"자세히 보기\"를 누르면 적용된 목록과 규칙이 표시됩니다.",
      rename_failed: "브랜치 이름을 바꿀 수 없습니다",
    },
    checkout: {
      block: {
        local_changes: "이 파일의 로컬 변경사항을 대상 브랜치가 덮어씁니다",
        staged_removal: "여기에 스테이징한 삭제 항목을 대상 브랜치가 덮어씁니다",
        untracked: "여기의 추적 되지 않은 파일을 대상 브랜치가 덮어씁니다",
      },
      discard_failed: "로컬 변경사항을 버릴 수 없어 브랜치를 전환하지 않았습니다",
      failed: "작업 트리를 전환할 수 없습니다. 아무것도 변경되지 않았습니다.",
      no_head: "전환할 커밋이 저장소에 없습니다",
      rename_no_room: "장애가 되는 파일을 모두 이름 바꿀 수 없습니다: 사용 가능한 이름이 모두 이미 사용 중이라 브랜치를 전환하지 않았습니다. 폴더에서 그중 하나를 삭제하거나 이름을 바꾼 뒤 다시 시도하십시오.",
      stash_failed: "로컬 변경사항을 스태시할 수 없어 브랜치를 전환하지 않았습니다",
      stash_kept: "전환했지만 스태시한 변경사항이 충돌하며 스태시 목록에 남아 있습니다",
      unstage_failed: "스테이징된 삭제를 스테이징 해제할 수 없어 브랜치를 전환하지 않았습니다",
    },
    cherry_pick: {
      failed: "커밋을 체리픽할 수 없습니다",
    },
    clipboard: {
      read_failed: "클립보드를 읽을 수 없습니다",
      text_unavailable: "클립보드에 붙여넣을 텍스트가 더 이상 없습니다",
      too_large: "클립보드 텍스트가 너무 커서 여기에 붙여넣을 수 없습니다. 더 작은 범위를 복사해 다시 시도하십시오.",
    },
    clone: {
      auth_failed: "인증 실패. 자격 증명과 원격 URL을 확인하십시오.",
      failed: "클론 실패",
      network_failed: "원격 저장소에 연결할 수 없습니다. 네트워크와 URL을 확인하십시오.",
      unavailable: "이 빌드에서는 클론을 사용할 수 없습니다",
    },
    commit: {
      amend_no_head: "수정(amend)할 커밋이 없습니다",
      amend_no_message: "수정한 커밋의 메시지가 비어가 됩니다",
      conflicts_blocked: "커밋하기 전에 충돌을 해결하십시오",
      empty_message: "커밋 메시지를 입력하십시오",
      failed: "커밋을 만들 수 없습니다",
      gpg_failed: "커밋에 GPG 서명을 할 수 없습니다. 서명 도구가 구성되어 있는지 확인하십시오.",
      hook_failed: "Git hook이 커밋을 거부했습니다",
      hook_timeout: "Git hook이 너무 오래 실행되어 중지되었으므로 이 커밋이 이루어지지 않았습니다. hook을 수정하거나 이 커밋에 대해 Git hook 실행을 끄십시오.",
      nothing_selected: "커밋할 파일을 하나 이상 선택하십시오",
      nothing_to_commit: "커밋할 항목이 없습니다. 포함할 변경사항을 먼저 스테이징하십시오.",
    },
    compare: {
      unknown_revision: "리비전을 해석할 수 없습니다",
    },
    config: {
      failed: "저장소 구성을 읽을 수 없습니다",
      repair_refused: "변경이 안전한지 확인할 수 없으므로 이 프로그램은 해당 Git 설정을 쓰지 않습니다",
    },
    conflict: {
      malformed: "이 파일의 충돌 마커가 잘못된 형식입니다",
      unmerged_files: "아직 병합되지 않은 파일이 있습니다. 먼저 충돌을 해결하십시오",
      removal_blocked: "이 파일의 충돌은 내용에 관한 것이므로 삭제하는 것은 해결책이 아닙니다. 파일을 열어 유지할 버전을 선택하십시오.",
      removal_nothing_selected: "제거할 충돌 파일을 하나 이상 선택하십시오",
      removal_not_unmerged: "이 파일은 더 이상 충돌 상태가 아니므로 아무것도 삭제되지 않았습니다. 새로고침하여 현재 상태를 확인하십시오.",
      mark_resolved_side_kept: "이 파일은 한쪽에서 삭제되고 다른 쪽에서 변경되었으므로, \"해결됨 표시\"는 디스크에 있는 버전을 조용히 유지하게 됩니다. 대신 유지할 쪽을 선택하거나 파일을 제거하십시오.",
      save_resolution_not_unmerged: "이 파일은 더 이상 충돌 상태가 아니므로 아무것도 쓰지 않았습니다. 새로고침하여 현재 상태를 확인하십시오.",
      unterminated: "충돌 블록이 종료되지 않았습니다",
    },
    console: {
      invalid: "\"git\"과 하위 명령으로 시작하는 git 명령을 입력하십시오",
    },
    credential: {
      applied: "자격 증명은 이 세션에서만 메모리에 보관되며 탭을 닫으면 사라집니다",
      config_unreadable: "Git의 자격 증명 도우미 구성을 읽을 수 없어 어떤 자격 증명 도우미 체인에 저장할지 알 수 없습니다",
      erase_done: "이 호스트의 자격 증명을 보관하는 자격 증명 도우미가 더 이상 없습니다",
      erase_incomplete: "이 호스트의 자격 증명을 보관하는 자격 증명 도우미가 남아 있어 다음 푸시에서 여전히 사용될 수 있습니다",
      erase_unverified: "Git이 삭제를 받아들였지만, 자격 증명을 보관하는 도우미가 없는지 확인하지 못했습니다",
      helper_failed: "자격 증명 도우미가 오류로 종료되었습니다",
      incomplete: "사용자 이름과 암호 또는 토큰을 모두 입력하십시오",
      not_stored: "Git이 자격 증명을 받아들였지만 자격 증명 도우미가 저장하지 않았습니다",
      protocol_unsupported: "여기에 입력한 자격 증명은 http 및 https 원격에만 저장할 수 있습니다",
      stored: "자격 증명 도우미가 이 호스트의 자격 증명을 저장했습니다",
      unavailable: "이 저장소에서는 자격 증명 저장을 사용할 수 없습니다",
    },
    diff: {
      failed: "변경사항을 비교할 수 없습니다",
      not_changed: "이 파일에는 표시할 변경사항이 없습니다",
    },
    drop: {
      no_paths_selected: "이 커밋에서 제거할 파일을 하나 이상 선택하십시오.",
      unborn: "이 저장소에는 아직 커밋이 없으므로 제거할 항목이 없습니다",
      not_in_history: "이 커밋은 더 이상 현재 이력에 없습니다. 로그를 새로고침하고 다시 시도하십시오.",
      only_commit: "이 저장소의 유일한 커밋이며, 이를 삭제하면 빈 저장소가 됩니다. 대신 저장소를 삭제하십시오.",
      merge_in_history: "이 커밋과 선두 사이에 병합이 있어 삭제하면 그 병합이 평탄화됩니다. 대신 커밋을 되돌리십시오(revert).",
      index_dirty: "이력을 다시 쓰기 전에 스테이징된 변경사항을 커밋하거나 스태시하십시오.",
      worktree_dirty: "이력을 다시 쓰기 전에 변경사항을 커밋하거나 스태시하십시오.",
      conflicts: "병합이 아직 진행 중이며 미해결 충돌이 남아 있습니다. 이력을 다시 쓰기 전에 해결하거나 중단하십시오.",
      failed: "커밋을 삭제(drop)할 수 없습니다",
      partial_failed: "이 커밋에서 변경사항을 제거할 수 없습니다. 이력과 파일은 그대로 유지되었습니다.",
    },
    edit: {
      refuse: {
        binary: "이 파일은 텍스트가 아닌 바이트를 포함하므로 여기서 편집해도 그대로 저장할 수 없습니다.",
        encoding: "이 파일은 UTF-8 텍스트가 아니므로 여기서 편집해도 그대로 저장할 수 없습니다.",
        large: "이 파일은 인라인 편집기가 열 수 있는 크기보다 큽니다.",
        lone_break: "텍스트에 git이 줄로 세지 않는 단일 캐리지 리턴으로 된 줄 바꿈이 포함되어 있습니다. 저장할 줄 바꿈 형식을 선택하십시오.",
        lone_cr: "이 파일은 줄을 단일 캐리지 리턴으로 종료하며 git은 이를 줄 바꿈으로 세지 않습니다.",
        not_file: "이 경로는 일반 파일이 아니므로 편집할 내용이 없습니다.",
        nothing_to_write: "쓸 항목이 없습니다: 빈 파일이 줄 바꿈으로 끝날 수는 없습니다.",
        stale: "연 이후 디스크에서 이 파일이 변경되었으므로 아무것도 덮어쓰지 않았습니다. 다시 불러와 편집을 계속하십시오.",
      },
      save: {
        not_file: "이 경로가 더 이상 일반 파일이 아니므로 파일을 저장하지 않았습니다.",
        stale: "저장하는 동안 디스크에서 이 파일이 변경되었으므로 아무것도 덮어쓰지 않았습니다.",
        too_large: "편집된 파일이 이 애플리케이션이 편집기에서 쓸 수 있는 크기보다 큽니다.",
        unexpected_body: "저장된 내용을 텍스트로 다시 읽을 수 없어 세부 정보를 알 수 없습니다.",
      },
    },
    eol: {
      action: {
        commit_as_is: "있는 그대로 커밋",
        fix_and_commit: "수정 후 커밋",
      },
      autocrlf: {
        false: "꺼짐",
        input: "LF로 저장, 파일은 그대로 둠",
        true: "LF로 저장, CRLF로 체크아웃",
        unset: "구성되지 않음",
      },
      config_unusable: "이 저장소에는 Git이 읽을 수 없는 줄 바꿈 설정이 있어 커밋 전에 확인할 수 없었습니다.",
      config_unreachable: "줄 바꿈 수정을 실행할 수 없습니다.",
      nothing_selected: "확인할 파일이 선택되지 않았습니다.",
      write_failed: "줄 바꿈 수정을 일부 파일에 쓸 수 없습니다.",
      platform: {
        unix: "LF(Unix 규칙)",
        windows: "CRLF(Windows 규칙)",
      },
      profile: {
        crlf: "CRLF",
        empty: "없음",
        lf: "LF",
        lone_cr: "단일 CR",
        mixed: "혼합",
      },
      refuse: {
        crlf_would_be_replaced_by_lf: "이 파일에서 CRLF가 LF로 대체됩니다",
        lf_would_be_replaced_by_crlf: "이 파일에서 LF가 CRLF로 대체됩니다",
      },
      safecrlf: {
        false: "꺼짐",
        true: "손실 변환 거부",
        warn: "경고하지만 변환은 수행",
      },
      target: {
        crlf: "CRLF",
        lf: "LF",
        platform: "플랫폼 기본값",
      },
      unreadable: {
        attributes: "Git이 이 파일의 줄 바꿈 규칙을 보고하지 않아 확인하지 않았습니다.",
        io: "이 파일을 열 수 없어 확인하지 않았습니다.",
        missing: "이 파일이 디스크에 없어 확인하지 않았습니다.",
        too_large: "이 파일이 커밋 전 확인이 읽는 크기보다 커서 확인하지 않았습니다.",
      },
      warning: {
        crlf_to_lf: "커밋하면 이 파일의 CR 줄 바꿈이 사라지며 복구할 수 없습니다",
        lf_to_crlf: "체크아웃 시 이 파일의 LF 줄 바꿈이 CRLF로 바뀝니다",
      },
    },
    error: {
      bare_repository: "베어 저장소는 작업대에서 열 수 없습니다",
      crashed: "이 명령 실행 중 Git이 예상치 못하게 중지되었습니다. 아무것도 변경되지 않았습니다",
      credential_rejected: "원격이 로그인을 거부했거나 Git이 자격 증명을 요청하지 못했습니다. 이 호스트에 사용한 자격 증명을 확인하십시오.",
      credential_helper_failed: "Git이 자격 증명 도우미를 실행할 수 없어 자격 증명을 보내지 않았습니다. credential.helper 설정(git config --get-all credential.helper)과 도우미가 실행되는지 확인하십시오.",
      destination_occupied: "대상 폴더가 비어 있지 않아 Git이 여기에 쓰지 않습니다. 빈 폴더를 선택하십시오.",
      disk_full: "이 저장소가 있는 디스크가 가득 찼습니다. 공간을 확보한 뒤 다시 시도하십시오.",
      git_failed: "git 명령이 실패했습니다",
      git_not_found: "PATH에서 Git을 찾을 수 없습니다. Git을 설치하거나 위치를 구성하십시오.",
      git_version_unsupported: "이 Git 버전이 너무 오래되어 명령줄 기능이 비활성화되었습니다. Git을 업그레이드하거나 더 최신 실행 파일을 지정하십시오.",
      git_unparsable_version: "구성된 실행 파일에서 Git 버전을 읽을 수 없습니다.",
      host_key_unverified: "SSH가 이 서버의 신원을 확인하지 못해 Git이 연결하지 않았습니다.",
      index_lock: "다른 Git 작업이 이 저장소를 아직 사용 중입니다. 다른 Git 클라이언트를 닫고 다시 시도하십시오.",
      internal: "내부 오류가 발생했습니다. 자세한 내용은 로그를 확인하십시오.",
      invalid_oid: "해당 커밋 해시가 유효한 개체 ID가 아닙니다. 로그에서 다시 복사하십시오.",
      invalid_path: "이 경로를 열 수 없습니다. 실제 존재하는 폴더를 선택하십시오.",
      io: "파일 작업이 실패했습니다",
      lfs_unavailable: "Git LFS를 사용할 수 없어 Git이 작업을 완료하지 못했습니다",
      none: "명령이 오류 없이 완료되었습니다",
      not_a_repository: "이 폴더는 Git 저장소가 아닙니다. 상위 폴더를 열거나 클론하십시오.",
      not_found: "해당 Git 개체가 더 이상 존재하지 않습니다. 새로고침하여 현재 상태를 확인하십시오.",
      not_implemented: "구성된 Git 엔진이 이 작업을 지원하지 않습니다.",
      open_failed: "저장소를 열 수 없습니다",
      object_corrupt: "디스크의 일부 저장소 개체가 손상되어 Git이 읽을 수 없습니다",
      operation_in_progress: "리베이스, 체리픽, 되돌리기(revert) 또는 병합이 아직 진행 중입니다. 먼저 완료하거나 중단하십시오.",
      porcelain_unsupported: "이 Git 버전은 요청된 명령 형식을 지원하지 않습니다. Git을 업그레이드하십시오.",
      repo_not_found: "해당 저장소는 여기서 더 이상 열려 있지 않습니다",
      read_lane_busy: "이 앱은 여전히 다른 저장소 읽기를 처리 중입니다. 잠시 후 다시 시도하십시오.",
      write_lane_busy: "다른 저장소 작업이 아직 실행 중입니다. 이 작업은 시작되지 않았습니다. 다시 시도하십시오.",
      source_not_a_repository: "해당 주소는 Git 저장소가 아닙니다. 입력한 주소 또는 경로를 확인하십시오.",
      ssh_key_rejected: "원격이 제공된 SSH 키를 거부했습니다. 이 호스트에 사용하는 키를 확인하십시오.",
      too_many_repositories: "열린 저장소가 너무 많습니다. 하나를 닫은 뒤 다시 여십시오.",
      transport_failed: "Git이 데이터를 교환하기 전에 원격 연결이 종료되었습니다",
      unsafe_ownership: "저장소 폴더가 다른 사용자 계정 소유이므로 Git이 열지 않습니다.",
      window_limit: "열린 창이 너무 많습니다. 하나를 닫고 다시 시도하십시오. 한도는 {{context}}입니다.",
      window_open_failed: "새 창을 열 수 없습니다({{context}}).",
      write_blocked: "Git이 저장소에 쓸 수 없습니다. 폴더가 존재하고 쓰기가 허용되는지 확인하십시오.",
    },
    fetch: {
      auth_failed: "페치 중 인증 실패",
      cancelled: "여기서 페치를 중지했으며 아래 원격에는 연결하지 않았습니다",
      complete: "모든 원격을 페치했습니다",
      failed: "페치 실패",
      one_cancelled: "원격 페치가 끝나기 전에 페치가 중지되었습니다",
      one_complete: "페치가 완료되었습니다",
      partial: "일부 원격을 페치했지만 다음이 실패했습니다:",
      unshallow_redundant: "이 저장소는 이미 전체 이력을 가지고 있어 더 깊게 페치할 항목이 없습니다",
    },
    frame: {
      checksum: "응답이 전송 중 손상되어 폐기되었습니다. 다시 시도하십시오.",
      count: "응답 일부가 누락되어 사용하지 않았습니다. 다시 시도하십시오.",
      expired: "이 응답이 너무 커서 더 이상 열어 둘 수 없습니다. 다시 시도하십시오.",
      not_a_frame: "응답이 이 버전이 읽을 수 없는 형식으로 돌아왔습니다. 앱을 업데이트하십시오.",
      over_cap: "응답이 단일 메시지 허용 크기를 초과했습니다. 다시 시도하십시오.",
      truncated: "응답이 잘린 채로 돌아왔습니다. 다시 시도하십시오.",
      version: "응답이 이 버전이 이해하는 것보다 최신 메시지 형식을 사용합니다. 앱을 업데이트하십시오.",
    },
    gitop: {
      idle: "진행 중인 작업 없음",
      merging: "병합 진행 중",
      rebasing: "리베이스 진행 중",
      cherry_picking: "체리픽 진행 중",
      reverting: "되돌리기(revert) 진행 중",
      conflict_blocked: "남은 충돌을 먼저 해결하십시오",
    },
    head: {
      detached: "현재 체크아웃된 브랜치가 없습니다. 작업을 계속할 브랜치를 선택하십시오.",
      failed: "HEAD를 해석할 수 없습니다",
    },
    history_order: {
      too_far: "이 커밋들의 이력 거리가 한 작업의 {{context}}개 커밋 한도를 초과했습니다. 몇 개씩 나누어 적용하십시오.",
      stale_selection: "선택한 커밋 중 {{context}}이(가) 더 이상 이 이력에 없습니다. 로그를 새로고침하고 다시 선택하십시오.",
    },
    hostkey: {
      alias_unresolved: "이 주소의 호스트 이름은 SSH 구성에서 온 별칭이며 해석할 수 없었습니다. ~/.ssh/config의 별칭을 확인하십시오",
      line_body: "해당 항목의 키 데이터를 키로 읽을 수 없습니다",
      line_control: "해당 항목에 known_hosts에 올 수 없는 문자가 포함되어 있습니다",
      line_fields: "해당 항목에 known_hosts 항목에 필요한 부분이 없습니다",
      line_pattern: "해당 항목의 호스트 부분을 표시된 대로 사용할 수 없습니다",
      line_shape: "해당 항목이 유효한 known_hosts 키 줄이 아니므로 아무것도 쓰지 않았습니다",
      line_type: "해당 항목이 이 SSH가 인식하지 못하는 키 형식을 지정했습니다",
      no_home: "사용자 폴더를 찾을 수 없어 known_hosts를 위치시킬 수 없습니다",
      not_ssh: "이 원격은 더 이상 SSH 주소가 아니므로 확인할 호스트 키가 없습니다",
      not_ssh_url: "이 주소는 SSH 주소가 아니므로 확인할 호스트 키가 없습니다",
      probe_failed: "제시 중인 키를 읽으려면 호스트에 연결할 수 없습니다",
      tool_output: "SSH 키 도구가 읽을 수 없는 결과를 반환해 지문(Fingerprint)을 표시할 수 없습니다",
      tool_unavailable: "git과 함께 제공되는 SSH 키 도구를 시작할 수 없어 호스트 키를 확인할 수 없었습니다",
      write_failed: "호스트 키를 known_hosts에 쓸 수 없습니다",
    },
    identity: {
      email_invalid: "유효한 이메일 주소를 입력하십시오",
      missing: "커밋하기 전에 user.name과 user.email을 설정하십시오",
      name_required: "저자 이름을 입력하십시오",
    },
    ignore: {
      address: {
        unsupported: "해당 파일은 이 애플리케이션이 편집할 수 있는 ignore 파일이 아닙니다.",
      },
      exclude: ".git/info/exclude에 추가",
      gitignore: ".gitignore에 추가",
      not_untracked: "추적되지 않는 파일만 무시할 수 있습니다",
      nothing_selected: "무시할 파일을 하나 이상 선택하십시오",
      read: {
        too_large: "이 ignore 파일이 너무 커서 여기서 편집용으로 열 수 없습니다.",
      },
      save: {
        stale: "연 이후 디스크에서 이 ignore 파일이 변경되었습니다. 저장하기 전에 다시 불러오십시오.",
        too_large: "이 ignore 파일이 너무 커서 여기서 저장할 수 없습니다.",
      },
    },
    image: {
      file_too_large: "디스크의 파일이 너무 커서 여기서 읽을 수 없습니다.",
      file_unreadable: "디스크의 파일을 읽을 수 없습니다.",
      malformed_header: "이 이미지 헤더의 크기가 실제일 수 없는 값을 주장해 디코딩하지 않았습니다. 파일이 불완전할 수 있습니다.",
      missing_side: "이 파일은 비교의 해당 쪽에 존재하지 않습니다.",
      too_many_bytes: "이 이미지 파일이 너무 커서 여기서 미리 볼 수 없습니다.",
      too_many_pixels: "이 이미지의 픽셀 수가 이 미리보기가 렌더링할 수 있는 한도보다 많습니다.",
      unsupported_format: "이 이미지 형식에는 미리보기가 없습니다.",
    },
    index: {
      failed: "스테이징 목록을 읽거나 저장할 수 없습니다. 이유를 확인하려면 세부 정보를 보십시오.",
    },
    init: {
      unavailable: "이 빌드에서는 저장소 초기화를 사용할 수 없습니다",
    },
    job: {
      cancelled: "작업이 취소되었습니다",
      auto_fetch: "자동 페치",
      clone: "클론",
      commit: "커밋",
      fetch: "페치",
      fetch_all: "모든 원격 페치",
      fetch_unshallow: "누락된 이력 다운로드 중",
      fsck: "저장소 검사",
      op: "Git 작업",
      pull: "업데이트(pull)",
      update: "프로젝트 업데이트",
      push: "푸시",
      pushTag: "태그 푸시",
      submodule_update: "서브모듈 내용 페치 중",
      probe_host_key: "서버 신원 확인 중",
      lfs_fetch: "LFS 개체 다운로드 중",
      lfs_pull: "파일의 LFS 포인터 교체 중",
      lfs_push: "LFS 개체 업로드 중",
      deleteRemoteBranch: "원격 브랜치 삭제",
    },
    lfs: {
      unavailable: "Git LFS 실행 구성 요소가 시작되지 않아 이 창에서는 Git LFS 기능을 사용할 수 없습니다.",
      available: "Git LFS 사용 가능",
      binary_missing: "Git LFS가 설치되지 않아 큰 파일은 포인터로 남아 있습니다.",
      version_too_old: "이 Git LFS 버전은 너무 오래되어 개체를 전송할 수 없습니다. Git LFS를 업데이트하고 다시 시도하십시오.",
      version_unreadable: "이 Git LFS 버전을 확인할 수 없어 큰 파일은 포인터로 남아 있습니다. Git LFS 설치를 확인하십시오.",
      not_initialised: "이 저장소는 Git LFS용 설정이 되어 있지 않아 개체를 전송하지 않습니다. git lfs install을 실행해 설정하십시오.",
      state_unknown: "이 저장소의 Git LFS 설정 상태를 읽을 수 없어 개체를 전송하지 않습니다. 파일은 포인터로 남아 있습니다.",
      paths_unreadable: "선택한 파일 일부의 내용을 읽을 수 없어 개체를 전송하지 않았습니다. 상태를 새로고침하고 선택을 확인한 뒤 전송을 다시 시작하십시오.",
      initialised: {
        yes: "이 저장소에 Git LFS가 설정되어 있습니다",
        no: "이 저장소에 Git LFS가 설정되어 있지 않습니다",
        unknown: "Git LFS 설정 상태를 읽을 수 없습니다",
      },
      filters: {
        absent: "이 저장소에는 Git LFS 내용 필터가 구성되어 있지 않습니다.",
        partial: "Git LFS 내용 필터가 일부만 구성되어 있어 큰 파일에 대해 이 저장소가 저장하는 내용이 예측할 수 없습니다.",
        complete: "Git LFS 내용 필터가 구성되어 있습니다.",
      },
      hooks: {
        owned: "Git LFS hook이 이미 여기에 설치되어 있습니다.",
        none: "이 저장소에는 설치된 hook이 없습니다.",
        foreign: "이 저장소에는 Git LFS가 소유하지 않은 hook이 있어 설정하면 대체됩니다.",
      },
      hook_spawn_failed: "Git LFS 체크아웃 hook을 시작할 수 없습니다.",
      remote_missing_object: "서버에 Git LFS 개체가 없어 이 파일을 다운로드할 수 없습니다.",
      missing_local_object: "이 기기에 Git LFS 개체가 없어 업로드할 수 없습니다. 먼저 페치하십시오.",
      transport: "Git LFS가 서버에 연결할 수 없습니다.",
      smudge_failed: "Git LFS가 파일을 실제 내용으로 교체하지 못해 작업 트리에 내용이 없을 수 있습니다.",
      unknown_failure: "Git LFS 작업이 실패했습니다.",
      plan: {
        ready: "개체를 전송할 준비가 되었습니다",
        nothing_to_do: "이 선택의 모든 항목이 이미 여기 있습니다",
        empty_scope: "파일이 선택되지 않아 전송할 항목이 없습니다.",
        no_eligible_paths: "선택한 파일 중 Git LFS로 저장된 파일이 없습니다.",
        unaddressable_scope: "Git LFS는 파일 {{context}}을(를) 이름으로 선택할 수 없습니다. 이름에 다음 문자 중 하나( , [ ? * )가 포함되어 Git LFS가 이를 목록 구분자나 와일드카드로 해석하기 때문입니다. 파일 이름의 일부로는 취급하지 않습니다. 아무것도 전송하지 않았습니다. 전체 파일 전송은 동작하지만 저장소의 모든 내용을 가져옵니다.",
        push_oids_unresolved: "선택한 파일 뒤의 Git LFS 개체를 로컬에서 알 수 없어 저장소 전체 업로드만 보낼 수 있습니다. 아무것도 업로드하지 않았습니다.",
        stale: "이 전송의 계획 근거가 된 파일이 저장소가 보고하는 내용과 더 이상 일치하지 않아 아무것도 전송하지 않았습니다. 저장소 상태를 새로고침하고 선택을 확인한 뒤 전송을 다시 시작하십시오.",
      },
      spawn: {
        no_dry_run: "Git LFS에 이 작업의 미리보기가 없어 실행하지 않았습니다.",
        empty_oid_list: "업로드가 보낼 개체를 지정하지 않아 아무것도 업로드하지 않았습니다.",
        missing_remote: "업로드에 개체를 보낼 원격이 없어 아무것도 업로드하지 않았습니다.",
      },
      push: {
        no_remote: "Git LFS가 개체를 푸시할 원격이 이 저장소에 없어 아무것도 업로드하지 않았습니다. 먼저 원격을 추가하십시오.",
      },
      install: {
        failed: "이 저장소에 Git LFS를 설정할 수 없습니다. 보고된 내용은 세부 정보를 참조하십시오.",
      },
      entry: {
        needs_transfer: "전송 필요",
        transfer_not_needed: "개체가 이미 이 기기에 있음",
        content_present: "실제 내용이 이미 작업 트리에 있음",
        not_lfs_tracked: "Git LFS로 저장되지 않음",
        malformed_pointer: "포인터 파일 형식이 잘못되어 건드리지 않음",
        missing_local_object: "개체 로컬에 없음 — 업로드 실패함",
      },
    },
    log: {
      commit_not_found: "커밋이 더 이상 도달 가능하지 않습니다",
      invalid_path: "경로 필터가 유효한 저장소 경로가 아닙니다",
      invalid_regex: "필터가 유효한 정규식이 아닙니다",
      no_start: "로그를 시작할 브랜치나 커밋을 선택하십시오",
    },
    longpaths: {
      blocked: "경로가 Windows가 허용하는 길이보다 길어 Git이 처리할 수 없었습니다. 긴 경로 지원을 켠 뒤 다시 시도하십시오.",
      warning: "일부 경로가 Windows가 허용하는 길이보다 길어 Git이 모든 경로를 읽지 못했으므로 이 목록이 불완전할 수 있습니다. 긴 경로 지원을 켜십시오.",
    },
    merge: {
      failed: "병합 실패",
      stopped_on_conflict: "병합이 해결해야 할 충돌에서 중지되었습니다",
    },
    merge_pick: {
      needs_choice: "이 커밋은 병합이므로 부모가 둘 이상입니다. 어떤 부모를 기준으로 변경을 유지할지 선택한 뒤 적용하십시오.",
      not_a_merge: "이 커밋의 부모는 하나뿐이므로 선택할 메인라인이 없습니다. 메인라인 없이 다시 실행하십시오.",
      mainline_out_of_range: "선택한 메인라인이 이 커밋의 부모가 아닙니다. 브랜치가 다시 병합되었을 수 있습니다. 다시 선택하십시오.",
      mainline_not_positive: "메인라인은 1부터 세므로 0이나 음수일 수 없습니다. 목록에서 부모를 선택하십시오.",
    },
    object: {
      invalid: "해당 이름은 유효한 Git 개체를 가리키지 않습니다. 브랜치, 태그 또는 커밋을 다시 선택하십시오.",
    },
    oplog: {
      io: "작업 기록을 쓸 수 없습니다",
      parse: "작업 기록이 손상되었습니다",
    },
    pathspec: {
      no_match: "저장소에 그 경로와 일치하는 파일이 없습니다",
    },
    pull: {
      auth_failed: "업데이트 중 인증 실패",
      blocked: {
        local_changes: "미커밋 변경을 업데이트가 덮어씁니다",
        untracked: "여기의 추적되지 않은 파일을 업데이트가 덮어씁니다",
      },
      conflicting_flags: "이 업데이트 옵션들은 함께 쓸 수 없습니다",
      failed: "업데이트 실패",
      flags_not_applicable: "이 옵션들은 병합 업데이트에만 적용됩니다",
      invalid_options: "업데이트 옵션이 유효하지 않습니다",
      no_current_branch: "분리된 HEAD에는 업데이트할 브랜치가 없습니다",
    },
    push: {
      auth_failed: "푸시 중 인증 실패",
      detached: "분리된 HEAD는 푸시할 수 없습니다",
      failed: "푸시 실패",
      hook_declined: "원격이 이 브랜치의 서버 측 규칙으로 인해 푸시를 거부했습니다",
      no_destination: "이 브랜치에는 푸시할 원격 저장소가 없습니다. 먼저 원격을 추가하십시오.",
      no_head: "푸시할 커밋이 없습니다",
      remote_checked_out: "푸시 대상 저장소가 이 브랜치를 자체 작업 복사본에 체크아웃하고 있어 업데이트를 받아들이지 않습니다. 다른 브랜치를 푸시하거나 베어 저장소를 원격으로 사용하십시오.",
      rejected: "원격에 더 최신 커밋이 있어 푸시가 거부되었습니다",
      shallow_rejected: "이것은 얕은(shallow) 클론입니다: 이력의 일부가 한 번도 다운로드되지 않았고, 원격은 그 누락된 부분을 기반으로 하는 커밋을 받아들이지 않습니다.",
      unsupported_combo: "이 푸시 옵션들은 함께 쓸 수 없습니다",
    },
    rebase: {
      failed: "리베이스가 끝나기 전에 중지되었습니다. 해결하거나 중단한 뒤 다시 시도하십시오.",
      pause: {
        applying: "리베이스가 패치를 하나씩 적용 중입니다.",
        awaiting: "리베이스가 이 커밋에서 계속되기를 기다리며 일시 중지되어 있습니다.",
        conflicts: "리베이스가 충돌에서 일시 중지되어 있습니다.",
        editing: "이 커밋을 수정(amend)할 수 있도록 리베이스가 일시 중지되어 있습니다.",
      },
      stopped_on_conflict: "커밋이 충돌에 걸려 리베이스가 중지되었습니다. 계속하려면 충돌을 해결하십시오.",
      skip_drops_unrelated_work: "이 커밋을 건너뛰면 충돌 해결이 아닌 미커밋 변경 {{context}}이(가) 버려지며, git은 그 과정에서 성공을 출력합니다. 복구할 방법은 없습니다. 그런 변경을 먼저 완료하거나 스태시하거나, 먼저 이름을 밝혀 묻는 배너의 건너뛰기를 사용하십시오.",
      abort_drops_unrelated_work: "이 리베이스를 중단하면 충돌 해결이 아닌 미커밋 변경 {{context}}이(가) 버려지며, git은 그 과정에서 성공을 출력합니다. 복구할 방법은 없습니다. 그런 변경을 먼저 완료하거나 스태시하거나, 먼저 이름을 밝혀 묻는 배너의 중단을 사용하십시오.",
    },
    recovery: {
      applied: {
        longpaths: "이 저장소에 긴 경로 지원이 이제 활성화되었습니다",
        trusted: "Git이 이제 이 저장소를 신뢰합니다",
      },
      clone_from_origin: "원격에서 새 사본을 클론",
      fsck: {
        clean: "저장소 검사에서 손상을 찾지 못했습니다",
        corrupt: "Git이 이 저장소의 개체 일부를 읽을 수 없어 이력이 불완전할 수 있습니다",
        unclassified: "저장소 검사가 이 프로그램이 해석할 수 없는 응답으로 종료되었습니다",
        unreachable: "일부 개체가 어떤 브랜치에서도 도달 가능하지 않지만, 이는 정상이며 수리가 필요 없습니다",
      },
      discard_untracked_and_retry: "추적되지 않은 파일을 삭제하고 재시도",
      fetch_unshallow: "누락된 이력 다운로드",
      install_lfs: "Git LFS 설치",
      none: "이 실패에 안전한 자동 수리는 없습니다",
      open_conflict_resolution: "충돌 해결",
      open_operation_status: "작업 상태 열기",
      open_remote_setup: "원격 관리",
      open_signing_settings: "서명 설정 열기",
      pull_then_retry: "풀한 뒤 다시 푸시",
      retry_same_command: "다시 시도",
      retry_with_auth: "새 자격 증명으로 재시도",
      review_host_key: "호스트 키 검토",
      run_fsck: "저장소 손상 검사",
      set_config_and_retry: "제안된 설정을 적용하고 재시도",
      set_identity: "신원 설정",
      stash_then_retry: "변경 스태시 후 재시도",
      trust_repository: "이 저장소 신뢰",
    },
    ref: {
      locked: "잠금 파일이 방해되어 Git이 ref를 갱신할 수 없습니다. 다른 Git 프로세스를 닫고 다시 시도하십시오.",
    },
    refname: {
      at_brace: "ref 이름에는 \"@{\"를 쓸 수 없습니다",
      component_lock: "ref 이름 구성 요소는 \".lock\"으로 시작할 수 없습니다",
      component_start_dot: "ref 이름 구성 요소는 \".\"으로 시작할 수 없습니다",
      consecutive_slashes: "ref 이름에는 연속된 슬래시를 쓸 수 없습니다",
      control_or_space: "ref 이름에는 공백이나 제어 문자를 쓸 수 없습니다",
      double_dot: "ref 이름에는 \"..\"를 쓸 수 없습니다",
      empty: "ref 이름은 비워 둘 수 없습니다",
      forbidden_char: "이름에 ref에서 허용되지 않는 문자가 포함되어 있습니다",
      invalid: "유효한 Git ref 이름을 입력하십시오",
      leading_dash: "ref 이름은 \"-\"로 시작할 수 없습니다",
      leading_dot: "ref 이름은 \".\"으로 시작할 수 없습니다",
      lone_at: "ref 이름을 \"@\"만으로 할 수 없습니다",
      trailing_dot: "ref 이름은 \".\"으로 끝날 수 없습니다",
      trailing_slash: "ref 이름은 \"/\"로 끝날 수 없습니다",
    },
    remote: {
      empty_url: "원격 URL을 입력하십시오",
      invalid_name: "유효한 원격 이름을 입력하십시오",
      invalid_url: "유효한 원격 URL 또는 경로를 입력하십시오",
      name: "원격 이름을 입력하십시오",
      not_found: "이 저장소에 그 이름의 원격이 없습니다",
    },
    repair: {
      unavailable: "이 프로그램의 Git 작업은 해당 능력이 없는 구성 요소가 제공하므로, 이 저장소를 검사하거나 수리할 수 없습니다",
    },
    repo: {
      unborn: "저장소에 아직 커밋이 없습니다",
      audit_unavailable: "이 프로그램은 이 저장소의 실행 가능한 Git 구성을 확인할 수 없어 이 작업을 실행하지 않았습니다",
    },
    reset: {
      failed: "리셋이 완료되지 않았습니다. 새로고침하여 현재 상태를 확인하십시오.",
      hard_drops_work: "여기서 하드 리셋하면 추적되는 미커밋 변경 {{context}}이(가) 버려지며, git은 그 과정에서 성공을 보고합니다. 복구할 방법은 없습니다. 그런 변경을 먼저 스태시하거나 커밋하거나, 이름을 밝혀 먼저 묻는 커밋 목록이나 reflog에서 리셋을 실행하십시오.",
    },
    restore: {
      nothing_selected: "이 커밋에서 가져올 파일을 하나 이상 선택하십시오",
      missing_in_commit: "이 커밋에 그 파일이 포함되어 있지 않습니다",
      not_a_file: "해당 이름은 이 커밋에서 폴더 또는 서브모듈이며, 단일 버전으로 가져올 수 있는 파일이 아닙니다",
      blocked_unmerged: "이 파일에는 아직 미해결 충돌이 있습니다. 복원하면 본인 해결 결과가 버려집니다.",
      blocked_untracked: "여기의 파일이 Git에 추적되지 않아, 복원하면 그것을 덮어쓰고 실행 취소할 수 없게 됩니다.",
      blocked_occupied_directory: "이 이름의 폴더가 있어야 할 자리에 파일이 서 있습니다. 복원하면 그 파일이 삭제됩니다.",
      incomplete: "복원이 완료되지 않았고 일부 파일은 이미 대체되었을 수 있습니다. 이는 실행 취소할 수 없습니다 — 새로고침하여 현재 상태를 확인하십시오.",
    },
    revert: {
      no_file_changes: "그 커밋은 선택한 파일을 변경하지 않습니다",
      no_commit_with_paths: "파일별 되돌리기는 변경을 항상 스테이징된 상태로 남깁니다. 커밋 없이 되돌리려면 파일 선택을 해제하십시오.",
      mainline_with_paths: "파일별 되돌리기는 항상 커밋의 첫 번째 부모와 비교합니다. 다른 부모를 선택하려면 파일 선택을 해제하십시오.",
      failed: "커밋을 되돌릴 수 없습니다",
      stopped_on_conflict: "커밋이 충돌에 걸려 되돌리기가 중지되었습니다. 계속하려면 충돌을 해결하십시오.",
      rename: "이 파일은 이름이 변경되어, 이 diff가 제거하는 줄은 옛 이름에 속하며 변경 블록 단위로 되돌릴 수 없습니다. 이 줄들은 직접 편집하십시오.",
      gitlink: "이 경로는 파일 줄이 아니라 커밋을 기록하는 서브모듈이므로, 되돌릴 변경 블록이 없습니다.",
      new_file: "이 파일에는 아직 커밋된 버전이 없어 줄들 중 되돌아갈 출처가 있는 것이 없습니다. 지울 줄들은 직접 편집하십시오.",
      binary: "이 파일은 바이너리이거나 너무 커서 줄 단위로 비교할 수 없으므로, 되돌릴 변경 블록이 없습니다.",
      worktree_missing: "이 파일은 디스크에서 삭제되어 여기에 되돌릴 줄이 없습니다. 파일을 롤백해 복원하십시오.",
      lossy_bytes: "이 파일은 줄 단위 쓰기로 정확히 복원할 수 없는 줄 바꿈 또는 바이트를 가지고 있어 변경 블록을 건드리지 않았습니다. 파일 전체를 롤백하세요 — 다른 변경도 함께 버려집니다 — 또는 이 줄들을 직접 편집하십시오.",
      whitespace_display_mismatch: "공백 무시 설정이 이 파일의 일부 변경을 숨기고 있어, 화면의 변경 블록이 이 쓰기가 사용할 블록과 다르며 파일은 그대로 유지되었습니다. 공백 무시를 끄고 다시 선택하십시오.",
      empty_selection: "선택된 변경 블록이 없습니다. 먼저 되돌릴 줄을 선택하십시오.",
      stale_hunk: "이 파일의 변경 블록이 화면의 블록과 더 이상 일치하지 않아 되돌리지 않았습니다. diff를 새로고침한 뒤 다시 되돌리십시오.",
      stale_view: "이 diff를 계산한 뒤 디스크에서 파일이 변경되었습니다. diff를 새로고침한 뒤 다시 되돌리십시오.",
      changed_nothing: "이 변경 블록을 되돌리면 파일이 지금과 완전히 같은 상태가 됩니다.",
    },
    revision: {
      unknown: "Git이 이 저장소에서 해당 리비전이나 경로를 찾지 못했습니다",
    },
    reword: {
      failed: "커밋 메시지를 변경할 수 없습니다",
    },
    rollback: {
      conflicts_blocked: "롤백하기 전에 충돌을 해결하십시오",
      nothing_selected: "롤백할 파일을 하나 이상 선택하십시오",
    },
    session: {
      path_not_changed: "파일은 디스크에서 변경되지 않았습니다",
    },
    settings: {
      future_schema: "설정 파일이 더 최신 버전이 써서 읽을 수 없습니다",
      io: "설정 파일을 읽거나 쓸 수 없습니다",
      parse: "설정 파일이 유효한 JSON이 아닙니다",
      context_range: "해당 컨텍스트 크기는 diff 설정이 허용하는 범위 밖입니다.",
      zoom_range: "해당 확대/축소 배율은 모양 설정이 허용하는 범위 밖입니다.",
      config_dir: "설정 및 작업 로그",
      logs_dir: "애플리케이션 로그",
      cache_dir: "캐시",
      dir_unwritable: "이 폴더를 만들 수 없어 열 수 없습니다.",
      launch_failed: "파일 관리자를 열 수 없습니다",
      over_cap: "설정 파일이 이 버전이 읽는 크기({{context}})보다 큽니다. 파일은 변경되지 않았습니다.",
    },
    stage: {
      failed: "스테이징 집합을 변경할 수 없습니다. 스테이징된 것은 없습니다.",
    },
    staging: {
      threeway: {
        gitlink: "이 경로는 파일 내용이 아니라 커밋을 기록하는 서브모듈입니다. 서브모듈 전체를 스테이징하십시오.",
        binary: "이 파일은 바이너리라 한 버전에서 다음 버전으로 넘길 줄이 없습니다. 파일 전체를 스테이징하십시오.",
        oversized: "이 파일은 버전별 표시에 너무 큽니다. diff 뷰어에서 확인하거나 파일 전체를 스테이징하십시오.",
        no_head: "이 저장소에는 아직 커밋이 없어 비교할 저장소 버전이 없습니다. 파일 전체를 스테이징하십시오.",
        unmerged: "이 파일에는 아직 해결할 충돌이 있어 버전이 확정되지 않았습니다. 먼저 충돌을 해결하십시오.",
        too_large: "두 버전의 차이 줄 수가 너무 많아 신뢰성 있게 정렬할 수 없어 스테이징하지 않았습니다. 파일 전체를 스테이징하십시오.",
        stale: "버전을 읽은 뒤 이 파일이 변경되어 화면의 선택이 더 이상 일치하지 않습니다. 스테이징하지 않았습니다 — 비교를 새로고침하고 다시 선택하십시오.",
      },
    },
    stash: {
      empty_scope: "선택한 파일 중 로컬 변경이 있는 것이 없어 스태시될 것이 없습니다",
      failed: "스태시 작업 실패",
      in_progress: "진행 중인 병합, 리베이스, 체리픽 또는 되돌리기를 끝내거나 중단한 뒤 스태시하십시오",
      invalid_selector: "stash@{0} 같은 스태시 항목을 입력하십시오",
      keep_index_conflict: "\"스테이징된 변경 유지\"는 선택 파일 스태시와 함께 쓸 수 없습니다",
      not_found: "스태시 항목이 더 이상 존재하지 않습니다",
      nothing_to_stash: "스태시할 로컬 변경이 없습니다",
      rename_conflict: "장애가 된 파일들이 이름 변경 전에 바뀌어 아무것도 이름 변경되지 않았고, 스태시 항목은 여전히 목록에 있습니다",
      rename_failed: "파일을 이름 바꿀 수 없어 스태시 항목을 적용하지 않았습니다. 프로그램이 그중 하나를 열어 두고 있거나 읽기 전용일 수 있습니다.",
      rename_no_room: "장애가 되는 파일을 모두 이름 바꿀 수 없습니다: 사용 가능한 이름이 모두 이미 사용 중입니다. 폴더에서 그중 하나를 삭제하거나 이름 바꾼 뒤 다시 시도하십시오.",
      restore_partial_file: "항목은 여전히 스태시 목록에 있습니다. 추적되는 파일에 대한 변경은 적용되었지만, 추적되지 않은 파일은 그 이름이 폴더에서 이미 사용 중이라 복원할 수 없었습니다. 마치려면 방금 적용된 변경을 커밋하거나 실행 취소하고 장애가 된 파일을 다른 곳으로 옮긴 뒤 항목을 다시 적용하십시오 — 방금 들어온 변경도 이제 방해가 되므로 그냥 재시도하면 실패합니다.",
      restore_partial_dir: "항목은 여전히 스태시 목록에 있습니다. 추적되는 파일에 대한 변경은 적용되었지만, 폴더를 만들어야 할 자리에 파일이 서 있어 추적되지 않은 파일들을 복원할 수 없었습니다. 마치려면 방금 적용된 변경을 커밋하거나 실행 취소하고 그 파일을 다른 곳으로 옮긴 뒤 항목을 다시 적용하십시오 — 방금 들어온 변경도 이제 방해가 되므로 그냥 재시도하면 실패합니다.",
      restore_partial_unnamed: "항목은 여전히 스태시 목록에 있고 일부는 적용되었지만, 나머지는 복원하지 못했고 git은 무엇이 방해하는지 말하지 않았습니다. 방금 적용된 변경을 살펴보고 항목이 아직 쓰려는 것을 위한 자리를 만든 뒤 항목을 다시 적용하십시오.",
    },
    status: {
      failed: "작업 트리에서 변경을 확인할 수 없습니다",
    },
    submodule: {
      parse_key_without_section: ".gitmodules 파일에 첫 [submodule] 섹션 위에 설정이 있습니다",
      parse_unterminated_section: ".gitmodules 파일에 닫는 \"]\"가 없는 섹션 헤더가 있습니다",
      parse_unterminated_quote: ".gitmodules 파일에 닫는 따옴표 없는 인용 값이 있습니다",
      parse_invalid_key: ".gitmodules 파일에 \"=\" 앞에 설정 이름이 없는 값이 있습니다",
      parse_invalid_escape: ".gitmodules 파일에 Git config가 허용하지 않는 백슬래시 이스케이프를 사용했습니다",
      parse_missing_name: ".gitmodules 파일의 [submodule] 섹션에 이름이 없습니다",
      parse_missing_field: ".gitmodules 파일의 서브모듈에 path가 설정되지 않았습니다",
      parse_invalid_path: ".gitmodules 파일의 서브모듈 경로가 저장소 내부 경로가 아닙니다",
      parse_duplicate_path: ".gitmodules 파일의 두 서브모듈이 같은 경로를 가리킵니다",
      parse_record: "Git이 이 버전이 읽을 수 없는 서브모듈 상태를 보고했습니다",
      unconfigured: "이 서브모듈은 .gitmodules 파일에 항목이 없어 클론할 URL이 없습니다. 매핑을 추가하거나 기록된 폴더를 제거하십시오.",
      missing_url: ".gitmodules 파일에 이 서브모듈의 url 설정 없는 항목이 있습니다. URL을 추가하고 다시 시도하십시오.",
      commit_missing: "이 서브모듈이 기록한 커밋이 원격에 더 이상 존재하지 않아 페치할 수 없습니다. 부모 저장소에서 기록된 커밋을 업데이트하십시오.",
      transport_blocked: "Git은 로컬 폴더 경로에서 서브모듈을 클론하는 것을 거부합니다. 자식 저장소를 http:// 또는 ssh://로 제공하거나 직접 클론하십시오.",
      path_not_found: "그 경로에 더 이상 기록된 서브모듈이 없습니다. 목록을 새로고침해 현재 상태를 확인하십시오.",
      not_initialized: "이 서브모듈은 초기화되지 않아 내용이 클론되지 않았습니다. 초기화한 뒤 다시 시도하십시오.",
      already_registered: "그 경로에는 이미 서브모듈이 있어 두 번 추가할 수 없습니다. 다른 경로를 선택하십시오.",
      child_dirty: "미커밋 변경이 있어 Git이 이 서브모듈 이동을 거부했으며 변경은 그대로 있습니다. 버리는 것이 의도일 때만 \"강제\"로 다시 업데이트하십시오.",
      child_untracked: "여기의 추적되지 않은 파일이 덮어써질까 Git이 이 서브모듈 체크아웃을 거부했으며 그 파일은 아직 디스크에 있습니다. 어떤 커밋에도 없으므로 \"강제\"는 그것을 영구 삭제합니다 — 먼저 서브모듈을 열어 처리하십시오.",
      child_blocked: "그 폴더에 이미 파일이 있어 Git이 서브모듈을 그 안으로 클론하지 않았습니다. Git은 그 파일들을 건드리지 않았습니다. 폴더를 비우거나 옮긴 뒤 다시 시도하십시오.",
      clone_failed: "서브모듈을 클론하지 못해 내용을 페치하지 않았습니다. 이유는 아래에: 이름 변경된 저장소, 접근 불가 또는 네트워크 없음. 이 저장소의 다른 것은 변경되지 않았습니다.",
      path_empty: "저장소 안의 서브모듈 폴더 경로를 입력하십시오.",
      path_option_like: "서브모듈 경로는 대시로 시작할 수 없습니다. 대시로 시작하지 않는 폴더 이름을 선택하십시오.",
      path_absolute: "서브모듈 경로는 저장소 루트 기준 상대경로입니다. 앞의 슬래시나 드라이브 문자를 제거하십시오.",
      unavailable: "서브모듈 작업에는 이 빌드에 주어지지 않은 git 명령줄이 필요합니다. 위 목록은 여전히 저장소를 반영합니다.",
      selection_empty: "먼저 서브모듈을 하나 이상 선택하십시오. 이 앱은 선택 없이 저장소의 모든 서브모듈에 업데이트를 실행하지 않습니다.",
      config_framing: "Git이 서브모듈 설정을 이 버전이 읽을 수 없는 형태로 보고해 낡음 표시를 사용할 수 없습니다. 서브모듈은 변경되지 않았습니다.",
    },
    sync: {
      update: {
        park_failed: "로컬 변경을 따로 보관할 수 없어 업데이트를 시작하지 않았습니다. 페치, 병합, 리베이스, 삭제가 이루어지지 않았습니다.",
        protected_refused: "유입 대상 브랜치가 보호되어 있어 원격 기준 재설정 업데이트가 거부되었습니다. 업데이트는 실행되지 않았고, 이미 보관된 변경은 스태시 항목에 그대로 있습니다.",
        pull_failed: "업데이트가 거부되었고 보관된 변경도 되돌리지 못했습니다. 변경은 여전히 스태시 항목에 있으며 저장소는 변경되지 않았습니다.",
        prune_unavailable: "어느 원격 추적 ref가 낡았는지 Git에 물어볼 수 없어 이 보고서의 삭제된 브랜치 부분은 불완전할 수 있습니다.",
        skip_current: "현재 체크아웃된 브랜치이므로 유지했습니다",
        skip_delete_failed: "Git이 브랜치 삭제를 거부해 유지되었습니다. 거부 사유는 세부 정보에 그대로 보고됩니다",
        skip_protected: "보호 브랜치 목록에 있어 브랜치를 유지했습니다",
        stash_kept: "업데이트되었지만 스태시한 변경을 복원하지 못해 스태시 목록에 남아 있습니다",
      },
    },
    tag: {
      create_failed: "태그를 만들 수 없습니다",
      delete_failed: "태그를 삭제할 수 없습니다",
      exists: "이 이름의 태그가 이미 있습니다",
      not_found: "태그가 더 이상 존재하지 않습니다",
    },
    tools: {
      diff_tool: "외부 diff 도구 설정",
      external_editor: "외부 편집기 설정",
      not_configured: "이 작업에 구성된 외부 도구가 없습니다",
      role_missing: "외부 도구가 이 작업에 없는 파일을 요구합니다",
      staged_not_file: "이 경로는 일반 파일이 아니므로 외부 도구가 열 파일 내용이 없습니다.",
      staged_oversized: "이 파일이 이 애플리케이션이 읽는 크기({{context}})보다 커서 외부 도구를 열지 않았습니다.",
      template_invalid: "도구 명령 템플릿을 사용할 수 없습니다",
      name_unsupported: "도구 프로그램 이름을 안전하게 실행할 수 없습니다",
      merge_tool: "외부 병합 도구 설정",
      launch: "외부 도구를 준비할 수 없습니다",
      launch_failed: "외부 도구 명령을 시작할 수 없습니다",
      terminal: "외부 터미널 설정",
    },
    undo: {
      no_commit: "이 작업에는 돌아갈 커밋이 없습니다",
      root_commit: "최초 커밋은 이렇게 실행 취소할 수 없습니다",
    },
    unstage: {
      binary: "이 파일은 바이너리이거나 너무 커서 줄 단위로 비교할 수 없습니다. 파일 전체의 스테이징을 해제하십시오.",
      conflicts_blocked: "줄 스테이징 해제를 하기 전에 충돌을 해결하십시오",
      gitlink: "이 경로는 스테이징 해제할 파일 줄이 없는 서브모듈입니다. 서브모듈 전체의 스테이징을 해제하십시오.",
      new_file: "이 파일은 새 파일이라 모든 줄이 함께 추가되었습니다. 파일 전체의 스테이징을 해제하십시오.",
      nothing_selected: "스테이징을 해제할 변경된 줄을 하나 이상 선택하십시오",
      nothing_staged: "이 파일에는 더 이상 스테이징된 것이 없습니다. 변경 목록을 새로고침해 현재 상태를 확인하십시오.",
      rename: "이 파일은 이름이 변경되어 줄을 하나씩 스테이징 해제할 수 없습니다. 파일 전체의 스테이징을 해제하십시오.",
    },
    update: {
      busy: "업데이트가 이미 다운로드 중입니다. 끝나기를 기다리거나 앱을 다시 시작해 재시도하십시오.",
      check: {
        signature: "업데이트의 서명이 알린 버전과 일치하지 않아 설치하지 않았습니다",
        misconfigured: "이 앱 버전은 유효한 업데이트 주소 없이 게시되었습니다",
        endpoint_error: "이 버전이 게시될 때 사용한 업데이트 주소를 사용할 수 없습니다",
        network: "업데이트 서버에 연결할 수 없습니다. 연결을 확인하고 다시 시도하십시오.",
        target_missing: "업데이트 서버에 이 플랫폼용 릴리스가 아직 없습니다",
      },
      delivery: {
        system_package: "이 앱 사본은 시스템 패키지 관리자가 관리하므로 업데이트는 거기서 제공됩니다",
        platform_unsupported: "이 플랫폼에는 앱 내 업데이터가 없어 새 버전은 직접 설치하십시오",
        not_provisioned: "이 앱 빌드에는 자체 업데이트 채널이 없습니다",
      },
      hold: {
        policy_disabled: "설정의 자동 업데이트 확인이 꺼져 있습니다",
        manual_only: "자동 업데이트 확인이 꺼져 있어 앱은 지시할 때만 묻습니다",
        delivery_unavailable: "이 앱 사본은 스스로 업데이트를 설치할 수 없습니다",
        throttled: "앱이 최근에 업데이트를 이미 물었습니다",
      },
      install: {
        network: "업데이트를 다운로드할 수 없습니다. 다시 시도하십시오.",
        signature: "다운로드한 업데이트가 서명 검사를 통과하지 못해 설치하지 않았습니다",
        pending: "설치할 준비가 된 다운로드된 업데이트가 없습니다",
        stale: "해당 버전은 더 이상 다운로드된 버전이 아닙니다. 업데이트를 다시 확인하십시오.",
      },
      no_update: "업데이트 서버에 이 플랫폼용 게시물이 없습니다",
      suppressed: {
        unparsable: "게시된 버전 번호를 해석할 수 없습니다",
        not_newer: "이미 이 버전 또는 더 최신 버전을 사용 중입니다",
        prerelease_on_stable: "프리릴리스가 있지만 안정 채널은 프리릴리스를 받지 않습니다",
        skipped: "이 버전을 건너뛰도록 선택했습니다",
      },
      unavailable: "이 앱 빌드는 업데이트를 확인할 수 없습니다",
    },
    upstream: {
      invalid: "구성된 원격의 <remote>/<branch>를 사용하십시오",
    },
    watcher: {
      disabled: "자동 변경 감지를 사용할 수 없어 새로고침할 때만 파일을 확인합니다",
      overflow: "일부 파일 알림이 건너뛰어져 변경 목록이 잠시 뒤처질 수 있습니다",
      parked: "다른 저장소에서 작업하는 동안 이 저장소는 대기 상태라 변경 목록이 갱신되지 않습니다",
      polling: "자동 변경 감지가 제한되어 타이머로 파일을 확인합니다",
    },
    worktree: {
      already_locked: "이 작업 트리는 이미 잠겨 있습니다",
      already_registered: "이 브랜치는 다른 작업 트리에 체크아웃되어 있습니다",
      branch_exists: "그 이름의 브랜치가 이미 있습니다",
      branch_in_use: "그 브랜치는 다른 작업 트리에 체크아웃되어 있습니다",
      branch_name_required: "새 브랜치 이름을 입력하십시오",
      detach_conflict: "분리된 작업 트리에서 새 브랜치를 함께 만들 수 없습니다",
      dirty: "이 작업 트리에 미커밋 또는 미추적 파일이 있어 아무것도 제거하지 않았습니다",
      failed: "Git이 작업 트리 작업을 완료할 수 없습니다",
      is_main: "이것은 메인 작업 복사본으로 여기서 제거할 수 없습니다",
      locked: "이 작업 트리는 잠겨 있습니다. 제거 전에 잠금을 해제하십시오",
      not_a_worktree: "이 경로는 등록된 작업 트리가 아닙니다",
      not_locked: "이 작업 트리는 잠기지 않았습니다",
      origin_required: "체크아웃할 커밋이나 브랜치를 선택하십시오",
      path_empty: "작업 트리의 위치를 입력하십시오",
      path_exists: "그 위치에 파일 또는 폴더가 이미 있습니다",
      path_in_git_dir: ".git 폴더 안에는 작업 트리를 만들 수 없습니다",
      path_invalid: "위치에 경로에 쓸 수 없는 문자가 포함되어 있습니다",
      path_leading_dash: "위치는 \"-\"로 시작할 수 없습니다",
      path_rejected: "Git이 그 위치를 거부했습니다",
      request_invalid: "기존 브랜치 또는 새 브랜치 이름 중 하나를 선택하십시오. 둘 다는 안 됩니다",
      unavailable: "작업 트리 관리에는 커맨드라인 git 레인이 필요합니다",
    },
  },
  'de-DE': {
    blame: {
      failed: "Das Blame für diese Datei konnte nicht geladen werden",
    },
    blob: {
      too_large: "Die gespeicherte Version dieser Datei ist zu groß, um hier geöffnet zu werden.",
    },
    branch: {
      checked_out: "Dieser Branch ist bereits ausgecheckt",
      create_failed: "Der Branch konnte nicht erstellt werden",
      delete_failed: "Der Branch konnte nicht gelöscht werden",
      exists: "Ein Branch mit diesem Namen existiert bereits",
      lookup_failed: "Der Branch konnte nicht aus dem Repository gelesen werden",
      not_found: "Der Branch existiert nicht mehr",
      not_merged: "Der Branch ist nicht vollständig gemergt; verwenden Sie das erzwungene Löschen, um ihn zu entfernen",
      protected: "Dieser Vorgang ist blockiert, weil der Branch geschützt ist. Siehe „Geschützte Branches“ in den Einstellungen; eine Repository-Aushebung ersetzt die globale Liste, und „Details anzeigen“ nennt die Liste und die Regel, die griff.",
      rename_failed: "Der Branch konnte nicht umbenannt werden",
    },
    checkout: {
      block: {
        local_changes: "Diese Datei hat lokale Änderungen, die der Ziel-Branch überschreiben würde",
        staged_removal: "Eine von Ihnen hier vorgemerkte Löschung würde vom Ziel-Branch überschrieben werden",
        untracked: "Eine unverfolgte Datei hier würde vom Ziel-Branch überschrieben werden",
      },
      discard_failed: "Die lokalen Änderungen konnten nicht verworfen werden, daher wurde der Branch nicht gewechselt",
      failed: "Das Arbeitsverzeichnis konnte nicht gewechselt werden. Es wurde nichts geändert.",
      no_head: "Das Repository hat keinen Commit, von dem aus gewechselt werden könnte",
      rename_no_room: "Keine der im Weg stehenden Dateien konnte umbenannt werden: Jeder verfügbare Name ist bereits vergeben, daher wurde der Branch nicht gewechselt. Löschen oder benennen Sie eine davon in Ihrem Ordner um und versuchen Sie es erneut.",
      stash_failed: "Die lokalen Änderungen konnten nicht gestasht werden, daher wurde der Branch nicht gewechselt",
      stash_kept: "Gewechselt, aber die gestashten Änderungen stehen in Konflikt und liegen weiterhin in der Stash-Liste",
      unstage_failed: "Die vorgemerkte Löschung konnte nicht entstadgt werden, daher wurde der Branch nicht gewechselt",
    },
    cherry_pick: {
      failed: "Der Commit konnte nicht cherry-picked werden",
    },
    clipboard: {
      read_failed: "Die Zwischenablage konnte nicht gelesen werden",
      text_unavailable: "Die Zwischenablage enthält keinen einzufügenden Text mehr",
      too_large: "Der Text in der Zwischenablage ist zu groß zum Einfügen hier. Kopieren Sie eine kleinere Auswahl und versuchen Sie es erneut.",
    },
    clone: {
      auth_failed: "Die Authentifizierung ist fehlgeschlagen. Prüfen Sie Ihre Anmeldedaten und die Remote-URL.",
      failed: "Das Klonen ist fehlgeschlagen",
      network_failed: "Das Remote-Repository konnte nicht erreicht werden. Prüfen Sie Netzwerk und URL.",
      unavailable: "Das Klonen ist in diesem Build nicht verfügbar",
    },
    commit: {
      amend_no_head: "Es gibt keinen Commit, der amended werden könnte",
      amend_no_message: "Der amended Commit hätte eine leere Nachricht",
      conflicts_blocked: "Lösen Sie Konflikte, bevor Sie committen",
      empty_message: "Geben Sie eine Commit-Message ein",
      failed: "Der Commit konnte nicht erstellt werden",
      gpg_failed: "Der Commit konnte nicht mit GPG signiert werden. Prüfen Sie, ob ein Signierwerkzeug konfiguriert ist.",
      hook_failed: "Ein Git-Hook hat den Commit abgelehnt",
      hook_timeout: "Ein Git-Hook lief zu lange und wurde gestoppt, daher kam dieser Commit nicht zustande. Beheben Sie den Hook oder deaktivieren Sie „Git-Hooks ausführen“ für diesen Commit.",
      nothing_selected: "Wählen Sie mindestens eine Datei zum Committen aus",
      nothing_to_commit: "Es gibt nichts zu committen. Stagen Sie zuerst die Änderungen, die einbezogen werden sollen.",
    },
    compare: {
      unknown_revision: "Die Revision konnte nicht aufgelöst werden",
    },
    config: {
      failed: "Die Repository-Konfiguration konnte nicht gelesen werden",
      repair_refused: "Dieses Programm schreibt diese Git-Einstellung nicht, weil es nicht verifizieren kann, dass die Änderung sicher ist",
    },
    conflict: {
      malformed: "Die Konfliktmarkierungen in dieser Datei sind fehlerhaft",
      unmerged_files: "Einige Dateien sind noch nicht zusammengeführt; lösen Sie zuerst die Konflikte",
      removal_blocked: "Der Konflikt dieser Datei betrifft ihren Inhalt, daher ist ihr Löschen keine Lösung. Öffnen Sie die Datei und wählen Sie, welche Version behalten wird.",
      removal_nothing_selected: "Wählen Sie mindestens eine konfliktbehaftete Datei zum Entfernen aus",
      removal_not_unmerged: "Diese Datei ist nicht mehr im Konflikt, daher wurde nichts gelöscht. Aktualisieren Sie, um ihren aktuellen Zustand zu sehen.",
      mark_resolved_side_kept: "Diese Datei wurde auf der einen Seite gelöscht und auf der anderen geändert, daher würde „als gelöst markieren“ stillschweigend diejenige Version behalten, die auf der Platte liegt. Wählen Sie stattdessen eine Seite aus oder entfernen Sie die Datei.",
      save_resolution_not_unmerged: "Diese Datei ist nicht mehr im Konflikt, daher wurde nichts in sie geschrieben. Aktualisieren Sie, um ihren aktuellen Zustand zu sehen.",
      unterminated: "Ein Konfliktblock ist nicht beendet",
    },
    console: {
      invalid: "Geben Sie einen git-Befehl ein, der mit \"git\" und einem Unterkommando beginnt",
    },
    credential: {
      applied: "Der Anmeldedatensatz wird nur für diese Sitzung im Speicher behalten und verschwindet, wenn das Tab geschlossen wird",
      config_unreadable: "Die Konfiguration von Gits Credential Helper konnte nicht gelesen werden, daher ist unbekannt, in welche Credential-Helper-Kette gespeichert werden soll",
      erase_done: "Kein Credential Helper hält noch einen Anmeldedatensatz für diesen Host",
      erase_incomplete: "Ein Credential Helper hält weiterhin einen Anmeldedatensatz für diesen Host, daher könnte der nächste Push ihn noch verwenden",
      erase_unverified: "Git hat die Entfernung akzeptiert, aber es konnte nicht bestätigt werden, dass kein Helper noch einen Anmeldedatensatz hält",
      helper_failed: "Der Credential Helper wurde mit einem Fehler beendet",
      incomplete: "Geben Sie sowohl Benutzername als auch Passwort oder Token ein",
      not_stored: "Git hat den Anmeldedatensatz akzeptiert, aber kein Credential Helper hat ihn gespeichert",
      protocol_unsupported: "Nur http- und https-Remotes können einen hier eingegebenen Anmeldedatensatz halten",
      stored: "Der Credential Helper hat den Anmeldedatensatz für diesen Host gespeichert",
      unavailable: "Die Anmeldedatensatz-Speicherung ist für dieses Repository nicht verfügbar",
    },
    diff: {
      failed: "Die Änderungen konnten nicht verglichen werden",
      not_changed: "Diese Datei hat keine anzuzeigenden Änderungen",
    },
    drop: {
      no_paths_selected: "Wählen Sie mindestens eine Datei aus, die aus diesem Commit entfernt werden soll.",
      unborn: "Dieses Repository hat noch keine Commits, daher gibt es nichts zu entfernen",
      not_in_history: "Dieser Commit steht nicht mehr im aktuellen Verlauf. Aktualisieren Sie das Protokoll und versuchen Sie es erneut.",
      only_commit: "Dies ist der einzige Commit des Repositories, und ihn zu verwerfen würde ein leeres Repository hinterlassen. Löschen Sie stattdessen das Repository.",
      merge_in_history: "Zwischen diesem Commit und der Spitze liegt ein Merge, und ihn zu verwerfen würde diesen Merge plattbügeln. Kehren Sie den Commit stattdessen um.",
      index_dirty: "Committen oder stashen Sie die gestageden Änderungen, bevor Sie den Verlauf umschreiben.",
      worktree_dirty: "Committen oder stashen Sie Ihre Änderungen, bevor Sie den Verlauf umschreiben.",
      conflicts: "Es läuft noch eine Zusammenführung mit ungelösten Konflikten. Lösen oder brechen Sie sie ab, bevor Sie den Verlauf umschreiben.",
      failed: "Der Commit konnte nicht verworfen werden",
      partial_failed: "Die Änderungen konnten nicht aus diesem Commit entfernt werden. Ihr Verlauf und Ihre Dateien wurden unangetastet gelassen.",
    },
    edit: {
      refuse: {
        binary: "Diese Datei enthält Bytes, die kein Text sind, daher könnte eine Bearbeitung hier sie nicht unverändert speichern.",
        encoding: "Diese Datei ist kein UTF-8-Text, daher könnte eine Bearbeitung hier sie nicht unverändert speichern.",
        large: "Diese Datei ist größer als das Inline-Editor öffnet.",
        lone_break: "Der Text enthält einen Zeilenumbruch aus einem einzelnen Wagenrücklauf, den git nicht als Zeile zählt. Wählen Sie ein Zeilenendeformat zum Speichern.",
        lone_cr: "Diese Datei beendet ihre Zeilen mit einem einzelnen Wagenrücklauf, den git nicht als Zeilenumbruch zählt.",
        not_file: "Dieser Pfad ist keine reguläre Datei, daher gibt es hier keinen Inhalt zum Bearbeiten.",
        nothing_to_write: "Es gibt nichts zu schreiben: Eine leere Datei kann nicht zugleich mit einem Zeilenumbruch enden.",
        stale: "Diese Datei hat sich auf der Platte geändert, nachdem sie geöffnet wurde, daher wurde nichts überschrieben. Laden Sie sie neu, um weiterzuarbeiten.",
      },
      save: {
        not_file: "Dieser Pfad ist keine reguläre Datei mehr, daher wurde die Datei nicht gespeichert.",
        stale: "Diese Datei hat sich auf der Platte geändert, während sie gespeichert wurde, daher wurde nichts überschrieben.",
        too_large: "Die bearbeitete Datei ist größer als das, was diese Anwendung aus dem Editor schreibt.",
        unexpected_body: "Der gespeicherte Inhalt konnte nicht als Text zurückgelesen werden, daher sind seine Details unbekannt.",
      },
    },
    eol: {
      action: {
        commit_as_is: "Unverändert committen",
        fix_and_commit: "Korrigieren und committen",
      },
      autocrlf: {
        false: "Aus",
        input: "LF speichern, Dateien lassen, wie sie sind",
        true: "LF speichern, CRLF auschecken",
        unset: "Nicht konfiguriert",
      },
      config_unusable: "Dieses Repository hat eine Zeilenenden-Einstellung, die Git nicht lesen kann, daher konnte vor dem Committen nichts geprüft werden.",
      config_unreachable: "Die Zeilenenden-Korrektur konnte nicht ausgeführt werden.",
      nothing_selected: "Es wurden keine Dateien zum Prüfen ausgewählt.",
      write_failed: "Die Zeilenenden-Korrektur konnte in einige Dateien nicht geschrieben werden.",
      platform: {
        unix: "LF (Unix-Konvention)",
        windows: "CRLF (Windows-Konvention)",
      },
      profile: {
        crlf: "CRLF",
        empty: "Keine",
        lf: "LF",
        lone_cr: "Einzelner CR",
        mixed: "Gemischt",
      },
      refuse: {
        crlf_would_be_replaced_by_lf: "CRLF würde in dieser Datei durch LF ersetzt",
        lf_would_be_replaced_by_crlf: "LF würde in dieser Datei durch CRLF ersetzt",
      },
      safecrlf: {
        false: "Aus",
        true: "Verlustbehaftete Umwandlungen ablehnen",
        warn: "Warnen, aber trotzdem umwandeln",
      },
      target: {
        crlf: "CRLF",
        lf: "LF",
        platform: "Systemstandard",
      },
      unreadable: {
        attributes: "Git hat die Zeilenenden-Regeln für diese Datei nicht gemeldet, daher wurde sie nicht geprüft.",
        io: "Diese Datei konnte nicht geöffnet werden, daher wurde sie nicht geprüft.",
        missing: "Diese Datei ist nicht auf der Platte, daher wurde sie nicht geprüft.",
        too_large: "Diese Datei ist größer als die Pre-Commit-Prüfung liest, daher wurde sie nicht geprüft.",
      },
      warning: {
        crlf_to_lf: "Beim Committen entfallen die CR-Endungen dieser Datei, und sie kommen nicht zurück",
        lf_to_crlf: "Beim Auschecken werden die LF-Endungen dieser Datei in CRLF umgewandelt",
      },
    },
    error: {
      bare_repository: "Bare Repositories können in der Werkbank nicht geöffnet werden",
      crashed: "Git wurde beim Ausführen dieses Befehls unerwartet beendet; es wurde nichts geändert",
      credential_rejected: "Das Remote hat Ihre Anmeldung abgelehnt, oder Git konnte nicht nach einem Anmeldedatensatz fragen. Prüfen Sie den für diesen Host verwendeten Anmeldedatensatz.",
      credential_helper_failed: "Git konnte den Credential Helper nicht ausführen, daher wurde kein Anmeldedatensatz gesendet. Prüfen Sie die Einstellung credential.helper (git config --get-all credential.helper) und ob sich der Helper ausführen lässt.",
      destination_occupied: "Der Zielordner ist nicht leer, daher wird Git nicht hineinschreiben. Wählen Sie einen leeren Ordner.",
      disk_full: "Der Datenträger mit diesem Repository ist voll. Geben Sie Platz frei und versuchen Sie es erneut.",
      git_failed: "Der git-Befehl ist fehlgeschlagen",
      git_not_found: "Git wurde nicht auf dem PATH gefunden. Installieren Sie Git oder konfigurieren Sie seinen Speicherort.",
      git_version_unsupported: "Diese Git-Version ist zu alt, daher sind Kommandozeilenfunktionen deaktiviert. Aktualisieren Sie Git oder zeigen Sie auf eine neuere ausführbare Datei.",
      git_unparsable_version: "Die Git-Version konnte aus der konfigurierten ausführbaren Datei nicht gelesen werden.",
      host_key_unverified: "Git hat sich nicht verbunden, weil SSH die Identität dieses Servers nicht verifizieren konnte.",
      index_lock: "Ein anderer Git-Vorgang verwendet noch dieses Repository. Schließen Sie den anderen Git-Client und versuchen Sie es erneut.",
      internal: "Ein interner Fehler ist aufgetreten. Prüfen Sie das Protokoll auf Details.",
      invalid_oid: "Dieser Commit-Hash ist keine gültige Objekt-ID. Kopieren Sie ihn erneut aus dem Protokoll.",
      invalid_path: "Dieser Pfad kann nicht geöffnet werden. Wählen Sie einen Ordner, der existiert.",
      io: "Ein Dateivorgang ist fehlgeschlagen",
      lfs_unavailable: "Git konnte den Vorgang nicht abschließen, weil Git LFS nicht verfügbar ist",
      none: "Der Befehl wurde ohne Fehler ausgeführt",
      not_a_repository: "Dieser Ordner ist kein Git-Repository. Öffnen Sie den Ordner darüber, oder klonen Sie.",
      not_found: "Dieses Git-Objekt existiert nicht mehr. Aktualisieren Sie, um den aktuellen Zustand zu sehen.",
      not_implemented: "Die konfigurierte Git-Engine unterstützt diesen Vorgang nicht.",
      open_failed: "Das Repository konnte nicht geöffnet werden",
      object_corrupt: "Einige Repository-Objekte auf der Platte sind beschädigt, und Git konnte sie nicht lesen",
      operation_in_progress: "Es läuft noch ein Rebase, Cherry-Pick, Revert oder Merge. Schließen Sie ihn ab oder brechen Sie ihn ab.",
      porcelain_unsupported: "Diese Git-Version unterstützt das angeforderte Befehlsformat nicht. Aktualisieren Sie Git.",
      repo_not_found: "Dieses Repository ist hier nicht mehr geöffnet",
      read_lane_busy: "Diese App holt noch andere Repository-Lesungen nach. Versuchen Sie es gleich erneut.",
      write_lane_busy: "Andere Repository-Vorgänge laufen noch. Dieser wurde nicht gestartet; versuchen Sie es erneut.",
      source_not_a_repository: "Diese Adresse ist kein Git-Repository. Prüfen Sie die Adresse oder den eingegebenen Pfad.",
      ssh_key_rejected: "Das Remote hat den gegebenen SSH-Schlüssel abgelehnt. Prüfen Sie, welchen Schlüssel Sie für diesen Host verwenden.",
      too_many_repositories: "Es sind zu viele Repositories geöffnet. Schließen Sie eines, bevor Sie ein anderes öffnen.",
      transport_failed: "Die Verbindung zum Remote endete, bevor Git Daten austauschen konnte",
      unsafe_ownership: "Git öffnet dieses Repository nicht, weil sein Ordner zu einem anderen Benutzerkonto gehört.",
      window_limit: "Es sind zu viele Fenster geöffnet. Schließen Sie eines und versuchen Sie es erneut; das Limit ist {{context}}.",
      window_open_failed: "Ein neues Fenster konnte nicht geöffnet werden ({{context}}).",
      write_blocked: "Git konnte nicht in das Repository schreiben. Prüfen Sie, ob sein Ordner existiert und Schreiben erlaubt.",
    },
    fetch: {
      auth_failed: "Die Authentifizierung ist beim Fetchen fehlgeschlagen",
      cancelled: "Das Fetchen wurde hier gestoppt, die folgenden Remotes wurden nie kontaktiert",
      complete: "Alle Remotes wurden geholt",
      failed: "Das Fetchen ist fehlgeschlagen",
      one_cancelled: "Das Fetchen wurde gestoppt, bevor das Remote fertig war",
      one_complete: "Das Fetchen ist abgeschlossen",
      partial: "Einige Remotes wurden geholt, aber diese sind fehlgeschlagen:",
      unshallow_redundant: "Dieses Repository hat bereits seinen vollständigen Verlauf, daher gibt es nichts mehr tief zu holen",
    },
    frame: {
      checksum: "Eine Antwort kam auf dem Transportweg beschädigt an und wurde verworfen. Versuchen Sie es erneut.",
      count: "Eine Antwort fehlte ein Teil von ihr selbst, daher wurde sie nicht verwendet. Versuchen Sie es erneut.",
      expired: "Diese Antwort war zu groß, um länger offengehalten zu werden. Versuchen Sie es erneut.",
      not_a_frame: "Eine Antwort kam in einer Form zurück, die diese Version nicht lesen kann. Aktualisieren Sie die App.",
      over_cap: "Eine Antwort war größer als eine einzelne Nachricht sein darf. Versuchen Sie es erneut.",
      truncated: "Eine Antwort kam abgeschnitten zurück. Versuchen Sie es erneut.",
      version: "Eine Antwort verwendet ein neueres Nachrichtenformat, als diese Version versteht. Aktualisieren Sie die App.",
    },
    gitop: {
      idle: "Kein Vorgang läuft",
      merging: "Merge läuft",
      rebasing: "Rebase läuft",
      cherry_picking: "Cherry-Pick läuft",
      reverting: "Revert läuft",
      conflict_blocked: "Lösen Sie zuerst die verbleibenden Konflikte",
    },
    head: {
      detached: "Gerade ist kein Branch ausgecheckt. Wählen Sie einen Branch, um weiterzuarbeiten.",
      failed: "HEAD konnte nicht aufgelöst werden",
    },
    history_order: {
      too_far: "Diese Commits liegen im Verlauf weiter auseinander als das Limit von {{context}} Commits pro Vorgang. Wenden Sie sie einzeln paarweise an.",
      stale_selection: "{{context}} der ausgewählten Commits stehen nicht mehr in diesem Verlauf. Aktualisieren Sie das Protokoll und wählen Sie erneut.",
    },
    hostkey: {
      alias_unresolved: "Der Hostname in dieser Adresse stammt aus Ihrer SSH-Konfiguration und konnte nicht aufgelöst werden; prüfen Sie das Kürzel in ~/.ssh/config",
      line_body: "Die Schlüsseldaten in diesem Eintrag sind nicht als Schlüssel lesbar",
      line_control: "Dieser Eintrag enthält Zeichen, die in known_hosts nicht vorkommen dürfen",
      line_fields: "Dieser Eintrag hat nicht die Teile, die ein known_hosts-Eintrag braucht",
      line_pattern: "Der Hostteil dieses Eintrags kann so, wie geschrieben, nicht verwendet werden",
      line_shape: "Dieser Eintrag ist keine gültige known_hosts-Schlüsselzeile, daher wurde nichts geschrieben",
      line_type: "Dieser Eintrag nennt einen Schlüsseltyp, den dieses SSH nicht erkennt",
      no_home: "Ihr Benutzerordner konnte nicht gefunden werden, daher konnte known_hosts nicht verortet werden",
      not_ssh: "Dieses Remote ist keine SSH-Adresse mehr, daher gibt es keinen Host-Schlüssel zu bestätigen",
      not_ssh_url: "Diese Adresse ist keine SSH-Adresse, daher gibt es keinen Host-Schlüssel zu bestätigen",
      probe_failed: "Der Host konnte nicht erreicht werden, um den angebotenen Schlüssel zu lesen",
      tool_output: "Die SSH-Schlüsselwerkzeuge haben etwas Unlesbares zurückgegeben, daher konnte kein Fingerabdruck angezeigt werden",
      tool_unavailable: "Die zu git gehörenden SSH-Schlüsselwerkzeuge konnten nicht gestartet werden, daher konnte der Host-Schlüssel nicht verifiziert werden",
      write_failed: "Der Host-Schlüssel konnte nicht in known_hosts geschrieben werden",
    },
    identity: {
      email_invalid: "Geben Sie eine gültige E-Mail-Adresse ein",
      missing: "Legen Sie user.name und user.email fest, bevor Sie committen",
      name_required: "Geben Sie einen Autorennamen ein",
    },
    ignore: {
      address: {
        unsupported: "Diese Datei ist keine Ignore-Datei, die diese Anwendung bearbeiten kann.",
      },
      exclude: "Zu .git/info/exclude hinzufügen",
      gitignore: "Zu .gitignore hinzufügen",
      not_untracked: "Nur unverfolgte Dateien können ignoriert werden",
      nothing_selected: "Wählen Sie mindestens eine Datei zum Ignorieren aus",
      read: {
        too_large: "Diese Ignore-Datei ist zu groß, um sie hier zum Bearbeiten zu öffnen.",
      },
      save: {
        stale: "Diese Ignore-Datei hat sich auf der Platte geändert, seit sie geöffnet wurde. Laden Sie sie neu, bevor Sie speichern.",
        too_large: "Diese Ignore-Datei ist zu groß, um von hier gespeichert zu werden.",
      },
    },
    image: {
      file_too_large: "Die Datei auf der Platte ist zu groß, um hier gelesen zu werden.",
      file_unreadable: "Die Datei auf der Platte konnte nicht gelesen werden.",
      malformed_header: "Dieser Bild-Header behauptet Dimensionen, die nicht real sein können, daher wurde nichts dekodiert. Die Datei ist möglicherweise unvollständig.",
      missing_side: "Diese Datei existiert auf der anderen Seite des Vergleichs nicht.",
      too_many_bytes: "Diese Bilddatei ist zu groß für eine Vorschau hier.",
      too_many_pixels: "Dieses Bild hat mehr Pixel, als diese Vorschau rendern kann.",
      unsupported_format: "Für dieses Bildformat gibt es keine Vorschau.",
    },
    index: {
      failed: "Die Staged-Liste konnte nicht gelesen oder gespeichert werden. Prüfen Sie die Details auf den Grund.",
    },
    init: {
      unavailable: "Die Repository-Initialisierung ist in diesem Build nicht verfügbar",
    },
    job: {
      cancelled: "Der Vorgang wurde abgebrochen",
      auto_fetch: "Auto-Fetch",
      clone: "Klonen",
      commit: "Commit",
      fetch: "Fetch",
      fetch_all: "Alle Remotes fetchen",
      fetch_unshallow: "Die fehlende Geschichte wird heruntergeladen",
      fsck: "Repository-Prüfung",
      op: "Git-Vorgang",
      pull: "Aktualisieren (Pull)",
      update: "Projekt aktualisieren",
      push: "Push",
      pushTag: "Tag pushen",
      submodule_update: "Submodul-Inhalt wird geholt",
      probe_host_key: "Die Serveridentität wird geprüft",
      lfs_fetch: "LFS-Objekte werden heruntergeladen",
      lfs_pull: "LFS-Pointer in Ihren Dateien werden ersetzt",
      lfs_push: "LFS-Objekte werden hochgeladen",
      deleteRemoteBranch: "Remote-Branch löschen",
    },
    lfs: {
      unavailable: "Git-LFS-Funktionen sind in diesem Fenster nicht verfügbar, weil die Komponente, die Git LFS ausführt, nicht gestartet wurde.",
      available: "Git LFS ist verfügbar",
      binary_missing: "Git LFS ist nicht installiert, daher bleiben große Dateien als Pointer.",
      version_too_old: "Diese Version von Git LFS ist zu alt zum Übertragen von Objekten. Aktualisieren Sie Git LFS und versuchen Sie es erneut.",
      version_unreadable: "Diese Git-LFS-Version konnte nicht identifiziert werden, daher bleiben große Dateien als Pointer. Prüfen Sie Ihre Git-LFS-Installation.",
      not_initialised: "Dieses Repository ist nicht für Git LFS eingerichtet, daher werden seine Objekte nicht übertragen. Führen Sie git lfs install ein, um es einzurichten.",
      state_unknown: "Der Git-LFS-Setup-Zustand dieses Repositories konnte nicht gelesen werden, daher werden Objekte nicht übertragen. Dateien bleiben als Pointer.",
      paths_unreadable: "Der Inhalt einiger ausgewählten Dateien konnte nicht gelesen werden, daher wurden keine Objekte übertragen. Aktualisieren Sie den Status, bestätigen Sie Ihre Auswahl und starten Sie die Übertragung erneut.",
      initialised: {
        yes: "Git LFS ist in diesem Repository eingerichtet",
        no: "Git LFS ist in diesem Repository nicht eingerichtet",
        unknown: "Der Git-LFS-Einrichtungsstatus konnte nicht gelesen werden",
      },
      filters: {
        absent: "In diesem Repository ist kein Git-LFS-Inhaltsfilter konfiguriert.",
        partial: "Der Git-LFS-Inhaltsfilter ist nur teilweise konfiguriert, daher ist unvorhersehbar, was dieses Repository für eine große Datei speichert.",
        complete: "Der Git-LFS-Inhaltsfilter ist konfiguriert.",
      },
      hooks: {
        owned: "Die Git-LFS-Hooks sind hier bereits installiert.",
        none: "In diesem Repository sind keine Hooks installiert.",
        foreign: "Dieses Repository hat Hooks, die Git LFS nicht gehören, daher würde die Einrichtung sie ersetzen.",
      },
      hook_spawn_failed: "Der Git-LFS-Checkout-Hook konnte nicht gestartet werden.",
      remote_missing_object: "Dem Server fehlt ein Git-LFS-Objekt, daher kann diese Datei nicht heruntergeladen werden.",
      missing_local_object: "Ein Git-LFS-Objekt fehlt auf dieser Maschine; es kann nicht hochgeladen werden. Holen Sie es zuerst.",
      transport: "Git LFS konnte den Server nicht erreichen.",
      smudge_failed: "Git LFS konnte die Datei nicht durch ihren echten Inhalt ersetzen; sie fehlt möglicherweise im Arbeitsverzeichnis.",
      unknown_failure: "Der Git-LFS-Vorgang ist fehlgeschlagen.",
      plan: {
        ready: "Objekte sind bereit zur Übertragung",
        nothing_to_do: "Alles in dieser Auswahl ist bereits hier",
        empty_scope: "Es sind keine Dateien ausgewählt, daher gibt es nichts zu übertragen.",
        no_eligible_paths: "Keine der ausgewählten Dateien wird mit Git LFS gespeichert.",
        unaddressable_scope: "Git LFS kann die Datei {{context}} nicht nach Namen auswählen, weil ihr Name eines dieser Zeichen enthält ( , [ ? * ). Git LFS liest sie als Listentrennzeichen oder Platzhalter, nicht als Teil eines Dateinamens. Es wurde nichts übertragen. Das Übertragen aller Dateien funktioniert, dauert aber das gesamte Repository.",
        push_oids_unresolved: "Das Git-LFS-Objekt hinter einer der ausgewählten Dateien ist lokal nicht bekannt; nur ein Upload des gesamten Repositories könnte es senden. Es wurde nichts hochgeladen.",
        stale: "Die Dateien, für die diese Übertragung geplant wurde, stimmen nicht mehr mit dem überein, was das Repository meldet; die Übertragung unterblieb. Aktualisieren Sie den Repository-Status, bestätigen Sie Ihre Auswahl und starten Sie die Übertragung erneut.",
      },
      spawn: {
        no_dry_run: "Git LFS hat für diesen Vorgang keine Vorschau; es wurde nichts ausgeführt.",
        empty_oid_list: "Der Upload nannte keine zu sendenden Objekte; es wurde nichts hochgeladen.",
        missing_remote: "Der Upload hatte kein Remote, an das Objekte gesendet werden konnten; es wurde nichts hochgeladen.",
      },
      push: {
        no_remote: "Dieses Repository hat kein Remote, an das Git LFS Objekte pushen könnte; es wurde nichts hochgeladen. Fügen Sie zuerst ein Remote hinzu.",
      },
      install: {
        failed: "Git LFS konnte für dieses Repository nicht eingerichtet werden. Siehe die Details dafür, was es gemeldet hat.",
      },
      entry: {
        needs_transfer: "Muss übertragen werden",
        transfer_not_needed: "Objekt bereits auf dieser Maschine",
        content_present: "Echter Inhalt bereits im Arbeitsverzeichnis",
        not_lfs_tracked: "Nicht mit Git LFS gespeichert",
        malformed_pointer: "Pointer-Datei ist fehlerhaft und wird in Ruhe gelassen",
        missing_local_object: "Objekt lokal fehlend — Upload würde fehlschlagen",
      },
    },
    log: {
      commit_not_found: "Der Commit ist nicht mehr erreichbar",
      invalid_path: "Der Pfadfilter ist kein gültiger Repository-Pfad",
      invalid_regex: "Der Filter ist kein gültiger regulärer Ausdruck",
      no_start: "Wählen Sie einen Branch oder Commit, von dem aus das Protokoll beginnen soll",
    },
    longpaths: {
      blocked: "Ein Pfad ist länger als Windows erlaubt, daher konnte Git ihn nicht verarbeiten. Aktivieren Sie die Unterstützung langer Pfade und versuchen Sie es erneut.",
      warning: "Git konnte nicht alle Pfade lesen, weil einige länger sind als Windows erlaubt, daher kann diese Auflistung unvollständig sein. Aktivieren Sie die Unterstützung langer Pfade.",
    },
    merge: {
      failed: "Der Merge ist fehlgeschlagen",
      stopped_on_conflict: "Der Merge ist bei Konflikten stehen geblieben, die gelöst werden müssen",
    },
    merge_pick: {
      needs_choice: "Dieser Commit ist ein Merge, daher hat mehr als einen Eltern-Commit. Wählen Sie, gegen welchen Eltern-Commit die Änderungen behalten werden, bevor Sie ihn anwenden.",
      not_a_merge: "Dieser Commit hat einen einzelnen Eltern-Commit, daher gibt es keine Mainline zur Wahl. Führen Sie ihn erneut ohne eine aus.",
      mainline_out_of_range: "Die gewählte Mainline ist keiner der Eltern-Commits dieses Commits. Der Branch wurde möglicherweise erneut gemergt; wählen Sie erneut.",
      mainline_not_positive: "Die Mainline wird ab 1 gezählt, daher kann sie nicht null oder negativ sein. Wählen Sie einen Eltern-Commit aus der Liste.",
    },
    object: {
      invalid: "Dieser Name verweist auf kein gültiges Git-Objekt. Wählen Sie Branch, Tag oder Commit erneut.",
    },
    oplog: {
      io: "Der Vorgangsverlauf konnte nicht geschrieben werden",
      parse: "Der Vorgangsverlauf ist beschädigt",
    },
    pathspec: {
      no_match: "Keine Datei im Repository passt zu diesem Pfad",
    },
    pull: {
      auth_failed: "Die Authentifizierung ist beim Aktualisieren fehlgeschlagen",
      blocked: {
        local_changes: "Ihre nicht committeten Änderungen würden durch das Update überschrieben",
        untracked: "Eine unverfolgte Datei hier würde durch das Update überschrieben",
      },
      conflicting_flags: "Diese Update-Optionen lassen sich nicht kombinieren",
      failed: "Das Update ist fehlgeschlagen",
      flags_not_applicable: "Diese Optionen gelten nur für Merge-Updates",
      invalid_options: "Die Update-Optionen sind ungültig",
      no_current_branch: "Ein losgelöstes HEAD hat keinen Branch zum Aktualisieren",
    },
    push: {
      auth_failed: "Die Authentifizierung ist beim Pushen fehlgeschlagen",
      detached: "Ein losgelöstes HEAD kann nicht gepusht werden",
      failed: "Der Push ist fehlgeschlagen",
      hook_declined: "Das Remote hat den Push wegen einer serverseitigen Regel für diesen Branch abgelehnt",
      no_destination: "Dieser Branch hat kein Remote-Repository zum Pushen. Fügen Sie zuerst ein Remote hinzu.",
      no_head: "Es gibt keinen Commit zum Pushen",
      remote_checked_out: "Das Repository, in das Sie pushen, hat diesen Branch in seiner eigenen Arbeitskopie ausgecheckt und nimmt das Update daher nicht an. Pushen Sie einen anderen Branch oder verwenden Sie ein Bare-Repository als Remote.",
      rejected: "Der Push wurde abgelehnt, weil das Remote neuere Commits hat",
      shallow_rejected: "Dies ist ein flaches Klon: Ein Teil seiner Geschichte wurde nie heruntergeladen, und das Remote akzeptiert keine Commits nicht, die auf dem fehlenden Teil aufbauen.",
      unsupported_combo: "Diese Push-Optionen lassen sich nicht kombinieren",
    },
    rebase: {
      failed: "Der Rebase ist vor dem Abschluss stehengeblieben. Lösen oder brechen Sie ihn ab und versuchen Sie es erneut.",
      pause: {
        applying: "Der Rebase wendet seine Patches einzeln an.",
        awaiting: "Der Rebase ist bei diesem Commit pausiert und wartet auf das Fortsetzen.",
        conflicts: "Der Rebase ist bei Konflikten pausiert.",
        editing: "Der Rebase ist pausiert, damit Sie diesen Commit amendieren können.",
      },
      stopped_on_conflict: "Der Rebase ist stehengeblieben, weil ein Commit auf Konflikte traf. Lösen Sie sie, um fortzufahren.",
      skip_drops_unrelated_work: "Das Überspringen dieses Commits wirft {{context}} Ihrer nicht committeten Änderungen weg, die keine Konfliktlösungen sind, und git meldet Erfolg, während es das tut. Nichts stellt sie wieder her. Erledigen oder stashen Sie diese Änderungen zuerst, oder verwenden Sie „Skip“ im Banner, das sie benennt und vorher fragt.",
      abort_drops_unrelated_work: "Das Abbrechen dieses Rebases wirft {{context}} Ihrer nicht committeten Änderungen weg, die keine Konfliktlösungen sind, und git meldet Erfolg, während es das tut. Nichts stellt sie wieder her. Erledigen oder stashen Sie diese Änderungen zuerst, oder verwenden Sie „Abort“ im Banner, das sie benennt und vorher fragt.",
    },
    recovery: {
      applied: {
        longpaths: "Die Unterstützung langer Pfade ist jetzt für dieses Repository aktiviert",
        trusted: "Git vertraut jetzt diesem Repository",
      },
      clone_from_origin: "Eine frische Kopie vom Remote klonen",
      fsck: {
        clean: "Die Repository-Prüfung hat keinen Schaden gefunden",
        corrupt: "Git kann einige Objekte dieses Repositories nicht lesen, daher dessen Geschichte unvollständig sein kann",
        unclassified: "Die Repository-Prüfung endete mit einer Antwort, die dieses Programm nicht deuten kann",
        unreachable: "Einige Objekte sind von keinem Branch mehr erreichbar, was normal ist und keine Reparatur braucht",
      },
      discard_untracked_and_retry: "Unverfolgte Dateien löschen und erneut versuchen",
      fetch_unshallow: "Die fehlende Geschichte herunterladen",
      install_lfs: "Git LFS installieren",
      none: "Es gibt keine sichere automatische Reparatur für diesen Fehler",
      open_conflict_resolution: "Konflikte lösen",
      open_operation_status: "Vorgangsstatus öffnen",
      open_remote_setup: "Remotes verwalten",
      open_signing_settings: "Signatureinstellungen öffnen",
      pull_then_retry: "Pullen und dann erneut pushen",
      retry_same_command: "Erneut versuchen",
      retry_with_auth: "Mit neuen Anmeldedaten erneut versuchen",
      review_host_key: "Den Host-Schlüssel prüfen",
      run_fsck: "Das Repository auf Schaden prüfen",
      set_config_and_retry: "Die vorgeschlagene Einstellung anwenden und erneut versuchen",
      set_identity: "Identität einrichten",
      stash_then_retry: "Änderungen stashen und erneut versuchen",
      trust_repository: "Diesem Repository vertrauen",
    },
    ref: {
      locked: "Git konnte einen Ref nicht aktualisieren, weil eine Sperrdatei im Weg ist. Schließen Sie den anderen Git-Prozess und versuchen Sie es erneut.",
    },
    refname: {
      at_brace: "Ein Ref-Name darf nicht \"@{\" enthalten",
      component_lock: "Eine Ref-Namen-Komponente darf nicht mit \".lock\" beginnen",
      component_start_dot: "Eine Ref-Namen-Komponente darf nicht mit \".\" beginnen",
      consecutive_slashes: "Ein Ref-Name darf keine aufeinanderfolgenden Schrägstriche enthalten",
      control_or_space: "Ein Ref-Name darf keine Leerzeichen oder Steuerzeichen enthalten",
      double_dot: "Ein Ref-Name darf nicht \"..\" enthalten",
      empty: "Ein Ref-Name darf nicht leer sein",
      forbidden_char: "Der Name enthält ein Zeichen, das in Refs nicht erlaubt ist",
      invalid: "Geben Sie einen gültigen Git-Ref-Namen ein",
      leading_dash: "Ein Ref-Name darf nicht mit \"-\" beginnen",
      leading_dot: "Ein Ref-Name darf nicht mit \".\" beginnen",
      lone_at: "Ein Ref-Name darf nicht einfach \"@\" sein",
      trailing_dot: "Ein Ref-Name darf nicht mit \".\" enden",
      trailing_slash: "Ein Ref-Name darf nicht mit \"/\" enden",
    },
    remote: {
      empty_url: "Geben Sie eine Remote-URL ein",
      invalid_name: "Geben Sie einen gültigen Remote-Namen ein",
      invalid_url: "Geben Sie eine gültige Remote-URL oder einen gültigen Pfad ein",
      name: "Geben Sie einen Remote-Namen ein",
      not_found: "In diesem Repository existiert kein Remote mit diesem Namen",
    },
    repair: {
      unavailable: "Dieses Programm kann dieses Repository nicht prüfen oder reparieren, weil seine Git-Operationen von einer Komponente ohne diese Fähigkeiten bereitgestellt werden",
    },
    repo: {
      unborn: "Das Repository hat noch keine Commits",
      audit_unavailable: "Dieses Programm konnte dieses Repository nicht auf ausführbare Git-Konfiguration prüfen, daher hat es diesen Vorgang nicht ausgeführt",
    },
    reset: {
      failed: "Der Reset wurde nicht abgeschlossen. Aktualisieren Sie, um den aktuellen Zustand zu sehen.",
      hard_drops_work: "Ein Hard-Reset hier wirft {{context}} Ihrer nicht committeten Änderungen an verfolgten Dateien weg, und git meldet Erfolg, während es das tut. Nichts stellt sie wieder her. Stashen oder committen Sie diese Änderungen zuerst, oder führen Sie den Reset aus der Committliste oder dem Reflog aus, die sie benennen und vorher fragen.",
    },
    restore: {
      nothing_selected: "Wählen Sie mindestens eine Datei aus, die aus diesem Commit übernommen werden soll",
      missing_in_commit: "Dieser Commit enthält diese Datei nicht",
      not_a_file: "Dieser Name ist ein Ordner oder Submodul in diesem Commit, keine Datei mit einer einzelnen übernehmbaren Version",
      blocked_unmerged: "Diese Datei hat noch einen ungelösten Konflikt. Sie wiederherzustellen würde Ihre Lösung verwerfen.",
      blocked_untracked: "Eine Datei hier wird von Git nicht verfolgt, daher, sie wiederherzustellen würde sie überschreiben, ohne dass etwas rückgängig gemacht werden könnte.",
      blocked_occupied_directory: "Eine Datei steht da, wo ein Ordner dieses Namens hin soll. Die Wiederherstellung würde diese Datei löschen.",
      incomplete: "Die Wiederherstellung wurde nicht abgeschlossen, und einige Dateien sind möglicherweise bereits ersetzt. Das kann nicht rückgängig gemacht werden — aktualisieren Sie, um den aktuellen Zustand zu sehen.",
    },
    revert: {
      no_file_changes: "Dieser Commit ändert keine der ausgewählten Dateien",
      no_commit_with_paths: "Ein Datei-für-Datei-Revert lässt seine Änderungen immer im Staging-Bereich. Heben Sie die Dateiauswahl auf, um ohne Commit umzukehren.",
      mainline_with_paths: "Ein Datei-für-Datei-Revert vergleicht immer gegen den ersten Eltern-Commit des Commits. Löschen Sie die Dateiauswahl, um einen anderen Eltern-Commit zu wählen.",
      failed: "Der Commit konnte nicht umgekehrt werden",
      stopped_on_conflict: "Das Umkehren ist stehengeblieben, weil ein Commit auf Konflikte traf. Lösen Sie sie, um fortzufahren.",
      rename: "Diese Datei wurde umbenannt, daher gehören die Zeilen, die dieser Diff entfernt, zu ihrem alten Namen und können nicht änderungsweise zurückgesetzt werden. Bearbeiten Sie diese Zeilen selbst.",
      gitlink: "Dieser Pfad ist ein Submodul, das einen Commit aufzeichnet statt Dateizeilen, daher gibt es hier keine Änderungsblöcke zum Umkehren.",
      new_file: "Diese Datei hat noch keine committete Version, daher kam keine ihrer Zeilen von irgendwoher, wohin man sie zurückkehren könnte. Editieren Sie die Zeilen weg, die Sie loswerden wollen.",
      binary: "Diese Datei ist binär oder zu groß für einen zeilenweisen Vergleich, daher gibt es hier keine Änderungsblöcke zum Umkehren.",
      worktree_missing: "Diese Datei ist von der Platte gelöscht, daher gibt es hier keine Zeilen zum Umkehren. Rollen Sie die Datei zurück, um sie zurückzuholen.",
      lossy_bytes: "Diese Datei hat Zeilenenden oder Bytes, die ein zeilenweises Schreiben nicht exakt wiederherstellen kann, daher der Änderungsblock in Ruhe gelassen wurde. Rollen Sie die gesamte Datei zurück — das verwirft auch ihre anderen Änderungen — oder bearbeiten Sie diese Zeilen selbst.",
      whitespace_display_mismatch: "Durch das Ignorieren von Leerzeichen werden Teile der Änderungen in dieser Datei ausgeblendet, daher sind die Änderungsblöcke auf dem Bildschirm nicht die Blöcke, die dieser Schreibvorgang verwenden würde, und die Datei wurde unangetastet gelassen. Deaktivieren Sie das Ignorieren von Leerzeichen und wählen Sie erneut aus.",
      empty_selection: "Es ist kein Änderungsblock ausgewählt. Markieren Sie zuerst die umzukehrenden Zeilen.",
      stale_hunk: "Die Änderungsblöcke dieser Datei stimmen nicht mehr mit den Bildschirmblöcken überein, daher wurde nichts umgekehrt. Aktualisieren Sie den Diff und kehren Sie dann erneut um.",
      stale_view: "Die Datei hat sich nach der Berechnung dieses Diffs auf der Platte geändert. Aktualisieren Sie den Diff und kehren Sie dann erneut um.",
      changed_nothing: "Das Umkehren dieses Änderungsblocks würde die Datei genau so lassen, wie sie jetzt ist.",
    },
    revision: {
      unknown: "Git konnte diese Revision oder diesen Pfad in diesem Repository nicht finden",
    },
    reword: {
      failed: "Die Commit-Message konnte nicht geändert werden",
    },
    rollback: {
      conflicts_blocked: "Lösen Sie Konflikte, bevor Sie zurückrollen",
      nothing_selected: "Wählen Sie mindestens eine Datei zum Zurückrollen aus",
    },
    session: {
      path_not_changed: "Die Datei hat sich auf der Platte nicht geändert",
    },
    settings: {
      future_schema: "Die Einstellungsdatei wurde von einer neueren Version geschrieben und kann nicht gelesen werden",
      io: "Die Einstellungsdatei konnte nicht gelesen oder geschrieben werden",
      parse: "Die Einstellungsdatei ist kein gültiges JSON",
      context_range: "Diese Kontextgröße liegt außerhalb des Bereichs, den die Diff-Einstellungen erlauben.",
      zoom_range: "Diese Zoomstufe liegt außerhalb des Bereichs, den die appearance-Einstellungen erlauben.",
      config_dir: "Einstellungen und Vorgangsprotokoll",
      logs_dir: "Anwendungsprotokolle",
      cache_dir: "Cache",
      dir_unwritable: "Dieser Ordner konnte nicht erstellt werden, daher kann er nicht geöffnet werden.",
      launch_failed: "Der Datei-Manager konnte nicht geöffnet werden",
      over_cap: "Die Einstellungsdatei ist größer als diese Version liest ({{context}}). Ihre Datei wurde nicht geändert.",
    },
    stage: {
      failed: "Die gestagede Menge konnte nicht geändert werden. Es wurde nichts gestaged.",
    },
    staging: {
      threeway: {
        gitlink: "Dieser Pfad ist ein Submodul, das einen Commit aufzeichnet statt Dateiinhalt. Stagen Sie stattdessen das gesamte Submodul.",
        binary: "Diese Datei ist binär, daher kann sie keine Zeilen von einer Version zur nächsten übergeben. Stagen Sie stattdessen die gesamte Datei.",
        oversized: "Diese Datei ist zu groß, um sie Version für Version anzuzeigen. Prüfen Sie sie im Diff-Betrachter oder stagen Sie die gesamte Datei.",
        no_head: "Dieses Repository hat noch keine Commits, daher gibt es keine Repository-Version zum Vergleichen. Stagen Sie stattdessen die gesamte Datei.",
        unmerged: "Diese Datei hat noch Konflikte zu lösen, daher stehen ihre Versionen noch nicht fest. Lösen Sie zuerst die Konflikte.",
        too_large: "Diese Versionen unterscheiden sich um zu viele Zeilen, um zuverlässig ausgerichtet zu werden, daher wurde nichts gestaged. Stagen Sie stattdessen die gesamte Datei.",
        stale: "Diese Datei hat sich seit dem Lesen der Versionen geändert, daher passen die Auswahlmöglichkeiten auf dem Bildschirm nicht mehr zu ihr. Es wurde nichts gestaged — aktualisieren Sie den Vergleich und wählen Sie erneut.",
      },
    },
    stash: {
      empty_scope: "Keine der ausgewählten Dateien hat lokale Änderungen, daher würde nichts gestashed",
      failed: "Der Stash-Vorgang ist fehlgeschlagen",
      in_progress: "Schließen Sie den laufenden Merge, Rebase, Cherry-Pick oder Revert ab oder brechen Sie ihn ab, bevor Sie stashen",
      invalid_selector: "Geben Sie einen Stash-Eintrag wie stash@{0} ein",
      keep_index_conflict: "„Gestagede Änderungen behalten“ lässt sich nicht mit dem Stashen ausgewählter Dateien kombinieren",
      not_found: "Der Stash-Eintrag existiert nicht mehr",
      nothing_to_stash: "Es gibt keine lokalen Änderungen zum Stashen",
      rename_conflict: "Die im Weg stehenden Dateien haben sich geändert, bevor sie umbenannt werden konnten, daher wurde nichts umbenannt, und der Stash-Eintrag weiterhin in der Liste steht",
      rename_failed: "Die Dateien konnten nicht umbenannt werden, daher wurde der Stash-Eintrag nicht angewendet. Möglicherweise hält ein Programm eine von ihnen offen, oder sie ist schreibgeschützt.",
      rename_no_room: "Keine der im Weg stehenden Dateien konnte umbenannt werden: Jeder verfügbare Name ist bereits vergeben. Löschen oder benennen Sie eine davon in Ihrem Ordner um und versuchen Sie es erneut.",
      restore_partial_file: "Der Eintrag ist weiterhin in Ihrer Stash-Liste. Seine Änderungen an verfolgten Dateien wurden angewendet, aber seine unverfolgte Datei konnte nicht wiederhergestellt werden, weil dieser Name in Ihrem Ordner bereits vergeben ist. Um fertig zu werden, committen oder widerrufen Sie entweder die gerade angewendeten Änderungen und räumen die im Weg stehende Datei beiseite, und wenden Sie dann den Eintrag erneut an — ein bloßes erneutes Versuchen schlägt fehl, weil die gerade gelandeten Änderungen nun ebenfalls im Weg stehen.",
      restore_partial_dir: "Der Eintrag ist weiterhin in Ihrer Stash-Liste. Seine Änderungen an verfolgten Dateien wurden angewendet, aber seine unverfolgten Dateien konnten nicht wiederhergestellt werden, weil eine Datei da steht, wo ein Ordner angelegt werden muss. Um fertig zu werden, committen oder widerrufen Sie entweder die gerade angewendeten Änderungen und räumen diese Datei beiseite, und wenden Sie dann den Eintrag erneut an — ein bloßes erneutes Versuchen schlägt fehl, weil die gerade gelandeten Änderungen nun ebenfalls im Weg stehen.",
      restore_partial_unnamed: "Der Eintrag ist weiterhin in Ihrer Stash-Liste, und ein Teil wurde angewendet, aber der Rest konnte nicht wiederhergestellt werden, und git hat nicht gesagt, was im Weg steht. Sehen Sie die gerade angewendeten Änderungen durch, schaffen Sie Platz für alles, was der Eintrag noch schreiben will, und wenden Sie ihn dann erneut an.",
    },
    status: {
      failed: "Das Arbeitsverzeichnis konnte nicht auf Änderungen geprüft werden",
    },
    submodule: {
      parse_key_without_section: "Die Datei .gitmodules hat eine Einstellung über ihrem ersten [submodule]-Abschnitt",
      parse_unterminated_section: "Die Datei .gitmodules hat einen Abschnittskopf ohne schließendes \"]\"",
      parse_unterminated_quote: "Die Datei .gitmodules hat einen zitierwerten Wert ohne schließendes Anführungszeichen",
      parse_invalid_key: "Die Datei .gitmodules hat einen Wert ohne Einstellungsname vor dem \"=\"",
      parse_invalid_escape: "Die Datei .gitmodules verwendet eine Backslash-Escape-Sequenz, die Git config nicht erlaubt",
      parse_missing_name: "Ein [submodule]-Abschnitt in der Datei .gitmodules hat keinen Namen",
      parse_missing_field: "Ein Submodul in der Datei .gitmodules hat keinen gesetzten Pfad",
      parse_invalid_path: "Ein Submodul-Pfad in der Datei .gitmodules ist kein Pfad innerhalb des Repositories",
      parse_duplicate_path: "Zwei Submodule in der Datei .gitmodules zeigen auf denselben Pfad",
      parse_record: "Git meldete einen Submodul-Status, den diese Version nicht lesen kann",
      unconfigured: "Dieses Submodul hat keinen Eintrag in der Datei .gitmodules, daher gibt es keine URL zum Klonen. Fügen Sie die Zuordnung hinzu oder entfernen Sie den aufgezeichneten Ordner.",
      missing_url: "Die Datei .gitmodules hat einen Eintrag für dieses Submodul ohne url-Einstellung. Fügen Sie die URL hinzu und versuchen Sie es erneut.",
      commit_missing: "Der Commit, den dieses Submodul aufzeichnet, existiert in seinem Remote nicht mehr und kann daher nicht geholt werden. Aktualisieren Sie den aufgezeichneten Commit im Eltern-Repository.",
      transport_blocked: "Git lehnt es ab, ein Submodul von einem lokalen Ordnerpfad zu klonen. Stellen Sie das Kind-Repository über http:// oder ssh:// bereit oder klonen Sie es selbst.",
      path_not_found: "Unter diesem Pfad ist kein Submodul mehr aufgezeichnet. Aktualisieren Sie die Liste, um den aktuellen Zustand zu sehen.",
      not_initialized: "Dieses Submodul ist nicht initialisiert, daher wurde sein Inhalt nicht geklont. Initialisieren Sie es und versuchen Sie es erneut.",
      already_registered: "Dieser Pfad enthält bereits ein Submodul und kann nicht zweimal hinzugefügt werden. Wählen Sie einen anderen Pfad.",
      child_dirty: "Git hat sich geweigert, dieses Submodul zu bewegen, weil es nicht committete Änderungen hat, und sie sind weiterhin da. Aktualisieren Sie es nur mit „Force“, wenn Sie diese verwerfen wollen.",
      child_untracked: "Git hat sich geweigert, dieses Submodul auszuchecken, weil eine unverfolgte Datei hier überschrieben würde, und diese Datei ist weiterhin auf der Platte. Sie existiert in keinem Commit, daher würde „Force“ sie für immer löschen — öffnen Sie das Submodul und kümmern Sie sich zuerst darum.",
      child_blocked: "Dieser Ordner enthält bereits Dateien, daher wollte Git das Submodul nicht hineinklonen. Git hat diese Dateien in Ruhe gelassen; leeren Sie den Ordner oder verschieben Sie ihn und versuchen Sie es erneut.",
      clone_failed: "Das Submodul konnte nicht geklont werden, daher wurde sein Inhalt nicht geholt. Die Gründe stehen unten: ein umbenanntes Repository, fehlender Zugriff oder kein Netzwerk. Sonst nichts in diesem Repository wurde geändert.",
      path_empty: "Geben Sie den Pfad des Submodul-Ordners innerhalb des Repositories ein.",
      path_option_like: "Ein Submodul-Pfad darf nicht mit einem Gedankenstrich beginnen. Wählen Sie einen Ordnernamen, der es nicht tut.",
      path_absolute: "Ein Submodul-Pfad ist relativ zum Repository-Stamm. Entfernen Sie den führenden Schrägstrich oder Laufwerksbuchstaben.",
      unavailable: "Submodul-Aktionen brauchen die Git-Kommandozeile, die diesem Build nicht gegeben wurde. Die obige Liste spiegelt weiterhin das Repository.",
      selection_empty: "Wählen Sie zuerst mindestens ein Submodul aus. Diese App führt bei leerer Auswahl kein Update über alle Submodule des Repositories aus.",
      config_framing: "Git meldete seine Submodul-Einstellungen in einer Form, die diese Version nicht lesen kann, daher sind die Marker „nicht mehr aktuell“ nicht verfügbar. Kein Submodul wurde geändert.",
    },
    sync: {
      update: {
        park_failed: "Die lokalen Änderungen konnten nicht beiseitegelegt werden, daher startete das Update nicht. Es wurde nichts geholt, gemergt, rebasiert oder gelöscht.",
        protected_refused: "Das Update „auf das Remote zurücksetzen“ wurde abgelehnt, weil der eingehende Ziel-Branch geschützt ist. Das Update lief nicht, und bereits beiseitegelegte Änderungen liegen weiterhin im Stash-Eintrag.",
        pull_failed: "Das Update wurde abgelehnt, und die geparkten Änderungen konnten auch nicht zurückgesetzt werden. Sie liegen weiterhin im Stash-Eintrag; das Repository ist unverändert.",
        prune_unavailable: "Git konnte nicht gefragt werden, welche Remote-Tracking-Refs veraltet sind, daher ist der Teil dieses Berichts über gelöschte Branches möglicherweise unvollständig.",
        skip_current: "Der Branch wurde behalten, weil er der aktuell ausgecheckte Branch ist",
        skip_delete_failed: "Git lehnte das Löschen des Branches ab, daher wurde er behalten; die Ablehnung meldet ihren eigenen Grund in den Details",
        skip_protected: "Der Branch wurde behalten, weil er auf der Liste geschützter Branches steht",
        stash_kept: "Aktualisiert, aber die gestashen Änderungen konnten nicht wiederhergestellt werden und liegen weiterhin in der Stash-Liste",
      },
    },
    tag: {
      create_failed: "Das Tag konnte nicht erstellt werden",
      delete_failed: "Das Tag konnte nicht gelöscht werden",
      exists: "Ein Tag mit diesem Namen existiert bereits",
      not_found: "Das Tag existiert nicht mehr",
    },
    tools: {
      diff_tool: "Einstellung für externes Diff-Werkzeug",
      external_editor: "Einstellung für externen Editor",
      not_configured: "Für diese Aktion ist kein externes Werkzeug konfiguriert",
      role_missing: "Das externe Werkzeug verlangt eine Datei, die diese Aktion nicht hat",
      staged_not_file: "Dieser Pfad ist keine reguläre Datei, daher hat das externe Werkzeug keinen Dateiinhalt zu öffnen.",
      staged_oversized: "Diese Datei ist größer als diese Anwendung liest ({{context}}), daher wurde das externe Werkzeug nicht geöffnet.",
      template_invalid: "Die Befehlsvorlage des Werkzeugs ist nicht verwendbar",
      name_unsupported: "Der Programmname des Werkzeugs kann nicht sicher gestartet werden",
      merge_tool: "Einstellung für externes Merge-Werkzeug",
      launch: "Das externe Werkzeug konnte nicht vorbereitet werden",
      launch_failed: "Der Befehl des externen Werkzeugs konnte nicht gestartet werden",
      terminal: "Einstellung für externes Terminal",
    },
    undo: {
      no_commit: "Dieser Vorgang hat keinen Commit, zu dem zurückgekehrt werden könnte",
      root_commit: "Der Anfangs-Commit kann auf diesem Weg nicht rückgängig gemacht werden",
    },
    unstage: {
      binary: "Diese Datei ist binär oder zu groß für einen zeilenweisen Vergleich. Entstagen Sie stattdessen die gesamte Datei.",
      conflicts_blocked: "Lösen Sie Konflikte, bevor Sie Zeilen entstagen",
      gitlink: "Dieser Pfad ist ein Submodul, das keine Dateizeilen zum Entstagen hat. Entstagen Sie stattdessen das gesamte Submodul.",
      new_file: "Diese Datei ist neu, daher wurden alle ihre Zeilen zusammen hinzugefügt wurden. Entstagen Sie stattdessen die gesamte Datei.",
      nothing_selected: "Wählen Sie mindestens eine geänderte Zeile zum Entstagen aus",
      nothing_staged: "Diese Datei hat nichts mehr im Staging-Bereich. Aktualisieren Sie die Änderungsliste, um den aktuellen Zustand zu sehen.",
      rename: "Diese Datei wurde umbenannt, daher kann man ihre Zeilen nicht einzeln entstagen. Entstagen Sie stattdessen die gesamte Datei.",
    },
    update: {
      busy: "Ein Update wird bereits heruntergeladen. Warten Sie, bis es fertig ist, oder starten Sie die App neu, um es erneut zu versuchen.",
      check: {
        signature: "Die Signatur des Updates passt nicht zu der Version, die es angekündigt hat, daher wurde es nicht installiert",
        misconfigured: "Diese Version der App wurde ohne gültige Update-Adresse veröffentlicht",
        endpoint_error: "Die Update-Adresse, mit der diese Version veröffentlicht wurde, kann nicht verwendet werden",
        network: "Der Update-Server konnte nicht erreicht werden. Prüfen Sie Ihre Verbindung und versuchen Sie es erneut.",
        target_missing: "Der Update-Server hat noch keine Veröffentlichung für diese Plattform",
      },
      delivery: {
        system_package: "Diese Kopie der App wird von Ihrem System-Paketmanager verwaltet, daher kommen Updates von dort",
        platform_unsupported: "Diese Plattform hat keinen In-App-Updater, daher erfolgt die Installation neuer Versionen von Hand",
        not_provisioned: "Dieser Build der App hat keinen eigenen Update-Kanal",
      },
      hold: {
        policy_disabled: "Automatische Update-Prüfungen sind in den Einstellungen deaktiviert",
        manual_only: "Automatische Update-Prüfungen sind aus, daher fragt die App nur, wenn Sie es ihr sagen",
        delivery_unavailable: "Diese Kopie der App kann ein Update nicht selbst installieren",
        throttled: "Die App hat in letzter Zeit bereits nach Updates gefragt",
      },
      install: {
        network: "Das Update konnte nicht heruntergeladen werden. Versuchen Sie es erneut.",
        signature: "Das heruntergeladene Update hat seine Signaturprüfung nicht bestanden und wurde nicht installiert",
        pending: "Es gibt noch kein heruntergeladenes Update, das bereit zur Installation wäre",
        stale: "Diese Version ist nicht mehr die heruntergeladene. Prüfen Sie erneut auf Updates.",
      },
      no_update: "Der Update-Server hat für diese Plattform nichts veröffentlicht",
      suppressed: {
        unparsable: "Die veröffentlichte Versionsnummer konnte nicht verstanden werden",
        not_newer: "Sie sind bereits auf dieser Version oder einer neueren",
        prerelease_on_stable: "Eine Vorabverfügbarversion ist verfügbar, und der stable-Kanal erhält keine Vorabverfügbarversionen",
        skipped: "Sie haben gewählt, diese Version zu überspringen",
      },
      unavailable: "Dieser Build der App kann nicht nach Updates suchen",
    },
    upstream: {
      invalid: "Verwenden Sie <remote>/<branch> eines konfigurierten Remotes",
    },
    watcher: {
      disabled: "Die automatische Änderungserkennung ist nicht verfügbar, daher werden die Dateien nur beim Aktualisieren geprüft",
      overflow: "Einige Dateibenachrichtigungen wurden übersprungen, daher könnte die Änderungsliste einen Moment nachhinken",
      parked: "Dieses Repository ist geparkt, während Sie in einem anderen arbeiten, daher wird die Änderungsliste nicht aktualisiert",
      polling: "Die automatische Änderungserkennung ist eingeschränkt, daher werden die Dateien nach Zeitplan geprüft",
    },
    worktree: {
      already_locked: "Dieses Worktree ist bereits gesperrt",
      already_registered: "Dieser Branch ist in einem anderen Worktree ausgecheckt",
      branch_exists: "Ein Branch mit diesem Namen existiert bereits",
      branch_in_use: "Dieser Branch ist in einem anderen Worktree ausgecheckt",
      branch_name_required: "Geben Sie einen Namen für den neuen Branch ein",
      detach_conflict: "Ein losgelöstes Worktree kann nicht zugleich einen neuen Branch erstellen",
      dirty: "Dieses Worktree hat nicht committete oder unverfolgte Dateien; es wurde nichts entfernt",
      failed: "Git konnte den Worktree-Vorgang nicht abschließen",
      is_main: "Dies ist die Haupt-Arbeitskopie und kann von hier nicht entfernt werden",
      locked: "Dieses Worktree ist gesperrt; entsperren Sie es, bevor Sie es entfernen",
      not_a_worktree: "Dieser Pfad ist kein registriertes Worktree",
      not_locked: "Dieses Worktree ist nicht gesperrt",
      origin_required: "Wählen Sie den Commit oder Branch zum Auschecken",
      path_empty: "Geben Sie einen Speicherort für das Worktree ein",
      path_exists: "An diesem Speicherort existiert bereits eine Datei oder ein Ordner",
      path_in_git_dir: "Ein Worktree kann nicht innerhalb des .git-Ordners erstellt werden",
      path_invalid: "Der Speicherort enthält Zeichen, die in einem Pfad nicht verwendet werden können",
      path_leading_dash: "Der Speicherort darf nicht mit \"-\" beginnen",
      path_rejected: "Git hat diesen Speicherort abgelehnt",
      request_invalid: "Wählen Sie einen existierenden Branch oder einen neuen Branch-Namen, nicht beides",
      unavailable: "Die Worktree-Verwaltung braucht die Kommandozeilen-git-Lane",
    },
  },
  'fr-FR': {
    blame: {
      failed: "Impossible de charger le blame de ce fichier",
    },
    blob: {
      too_large: "La version stockée de ce fichier est trop volumineuse pour être ouverte ici.",
    },
    branch: {
      checked_out: "Cette branche est déjà checkoutée",
      create_failed: "La branche n'a pas pu être créée",
      delete_failed: "La branche n'a pas pu être supprimée",
      exists: "Une branche portant ce nom existe déjà",
      lookup_failed: "La branche n'a pas pu être lue depuis le dépôt",
      not_found: "La branche n'existe plus",
      not_merged: "La branche n'est pas entièrement fusionnée ; utilisez la suppression forcée pour la retirer",
      protected: "Cette opération est bloquée parce que la branche est protégée. Voir Branches protégées dans les paramètres ; une substitution propre au dépôt remplace la liste globale, et « afficher les détails » nomme la liste et la règle qui s'est appliquée.",
      rename_failed: "La branche n'a pas pu être renommée",
    },
    checkout: {
      block: {
        local_changes: "Ce fichier a des modifications locales que la branche cible écraserait",
        staged_removal: "Une suppression que vous avez préparée ici serait écrasée par la branche cible",
        untracked: "Un fichier non suivi ici serait écrasé par la branche cible",
      },
      discard_failed: "Les modifications locales n'ont pas pu être écartées, la branche n'a donc pas été changée",
      failed: "L'arborescence de travail n'a pas pu être changée. Rien n'a été modifié.",
      no_head: "Le dépôt n'a aucun commit depuis lequel changer",
      rename_no_room: "Aucun des fichiers bloquants n'a pu être renommé : tous les noms disponibles sont déjà pris, la branche n'a donc pas été changée. Supprimez ou renommez l'un d'eux dans votre dossier, puis réessayez.",
      stash_failed: "Les modifications locales n'ont pas pu être mises en stash, la branche n'a donc pas été changée",
      stash_kept: "Branche changée, mais les modifications en stash sont en conflit et restent dans la liste des stash",
      unstage_failed: "La suppression préparée n'a pas pu être dépréparée, la branche n'a donc pas été changée",
    },
    cherry_pick: {
      failed: "Le commit n'a pas pu être cherry-pické",
    },
    clipboard: {
      read_failed: "Le presse-papiers n'a pas pu être lu",
      text_unavailable: "Le presse-papiers n'a plus de texte à coller",
      too_large: "Le texte du presse-papiers est trop volumineux pour être collé ici. Copiez une sélection plus petite et réessayez.",
    },
    clone: {
      auth_failed: "Échec de l'authentification. Vérifiez vos identifiants et l'URL du remote.",
      failed: "Le clone a échoué",
      network_failed: "Impossible de joindre le dépôt remote. Vérifiez le réseau et l'URL.",
      unavailable: "Le clonage est indisponible dans cette version",
    },
    commit: {
      amend_no_head: "Il n'y a aucun commit à amender",
      amend_no_message: "Le commit amendé aurait un message vide",
      conflicts_blocked: "Résolvez les conflits avant de valider",
      empty_message: "Saisissez un message de commit",
      failed: "Le commit n'a pas pu être créé",
      gpg_failed: "Le commit n'a pas pu être signé avec GPG. Vérifiez qu'un outil de signature est configuré.",
      hook_failed: "Un hook Git a rejeté le commit",
      hook_timeout: "Un hook Git a duré trop longtemps et a été arrêté ; ce commit n'a donc pas eu lieu. Corrigez le hook, ou désactivez Exécuter les hooks Git pour ce commit.",
      nothing_selected: "Sélectionnez au moins un fichier à valider",
      nothing_to_commit: "Il n'y a rien à valider. Préparez d'abord les modifications à inclure.",
    },
    compare: {
      unknown_revision: "La révision n'a pas pu être résolue",
    },
    config: {
      failed: "Impossible de lire la configuration du dépôt",
      repair_refused: "Ce programme n'écrira pas ce réglage Git, car il ne peut pas vérifier que le changement est sûr",
    },
    conflict: {
      malformed: "Les marqueurs de conflit de ce fichier sont mal formés",
      unmerged_files: "Certains fichiers ne sont toujours pas fusionnés ; résolvez d'abord les conflits",
      removal_blocked: "Le conflit de ce fichier porte sur son contenu ; le supprimer n'est donc pas une résolution. Ouvrez le fichier pour choisir quelle version garder.",
      removal_nothing_selected: "Sélectionnez au moins un fichier en conflit à retirer",
      removal_not_unmerged: "Ce fichier n'est plus en conflit, rien n'a donc été supprimé. Actualisez pour voir son état actuel.",
      mark_resolved_side_kept: "Ce fichier a été supprimé d'un côté et modifié de l'autre ; « marquer résolu » garderait donc silencieusement la version présente sur disque. Choisissez plutôt un côté, ou retirez le fichier.",
      save_resolution_not_unmerged: "Ce fichier n'est plus en conflit, rien ne lui a donc été écrit. Actualisez pour voir son état actuel.",
      unterminated: "Un bloc de conflit n'est pas terminé",
    },
    console: {
      invalid: "Saisissez une commande git commençant par « git » et une sous-commande",
    },
    credential: {
      applied: "L'identifiant est gardé en mémoire pour cette session uniquement et disparaîtra à la fermeture de l'onglet",
      config_unreadable: "Impossible de lire la configuration du gestionnaire d'identifiants de Git ; on ne sait donc pas dans quelle chaîne de gestionnaires d'identifiants enregistrer",
      erase_done: "Aucun gestionnaire d'identifiants ne détient plus d'identifiant pour cet hôte",
      erase_incomplete: "Un gestionnaire d'identifiants détient encore un identifiant pour cet hôte ; la prochaine poussée pourrait donc encore l'utiliser",
      erase_unverified: "Git a accepté la suppression, mais il n'a pas pu être confirmé qu'aucun gestionnaire ne détient encore d'identifiant",
      helper_failed: "Le gestionnaire d'identifiants s'est terminé avec une erreur",
      incomplete: "Saisissez à la fois un nom d'utilisateur et un mot de passe ou jeton",
      not_stored: "Git a accepté l'identifiant, mais aucun gestionnaire d'identifiants ne l'a enregistré",
      protocol_unsupported: "Seuls les remotes http et https peuvent détenir un identifiant saisi ici",
      stored: "Le gestionnaire d'identifiants a enregistré l'identifiant pour cet hôte",
      unavailable: "Le stockage d'identifiants est indisponible pour ce dépôt",
    },
    diff: {
      failed: "Les modifications n'ont pas pu être comparées",
      not_changed: "Ce fichier n'a aucune modification à montrer",
    },
    drop: {
      no_paths_selected: "Sélectionnez au moins un fichier à retirer de ce commit.",
      unborn: "Il n'y a encore aucun commit dans ce dépôt, il n'y a donc rien à retirer",
      not_in_history: "Ce commit n'est plus dans l'historique actuel. Actualisez le log et réessayez.",
      only_commit: "C'est le seul commit du dépôt, et le retirer laisserait un dépôt vide. Supprimez plutôt le dépôt.",
      merge_in_history: "Une fusion se trouve entre ce commit et le sommet, et le retirer aplatirait cette fusion. Faites plutôt le revert de ce commit.",
      index_dirty: "Validez ou mettez en stash les modifications préparées avant de réécrire l'historique.",
      worktree_dirty: "Validez ou mettez en stash vos modifications avant de réécrire l'historique.",
      conflicts: "Une fusion est encore en cours avec des conflits non résolus. Résolvez-la ou abandonnez-la avant de réécrire l'historique.",
      failed: "Le commit n'a pas pu être retiré",
      partial_failed: "Les modifications n'ont pas pu être retirées de ce commit. Votre historique et vos fichiers sont restés intacts.",
    },
    edit: {
      refuse: {
        binary: "Ce fichier contient des octets qui ne sont pas du texte ; une modification ici n'aurait donc pas pu les enregistrer tels quels.",
        encoding: "Ce fichier n'est pas du texte UTF-8 ; une modification ici n'aurait donc pas pu l'enregistrer tel quel.",
        large: "Ce fichier est plus volumineux que ce que l'éditeur en ligne ouvre.",
        lone_break: "Le texte contient un saut de ligne fait d'un seul retour chariot, que git ne compte pas comme une ligne. Choisissez un style de fin de ligne pour enregistrer.",
        lone_cr: "Ce fichier termine ses lignes par un seul retour chariot, que git ne compte pas comme un saut de ligne.",
        not_file: "Ce chemin n'est pas un fichier ordinaire ; il n'y a donc pas de contenu à modifier ici.",
        nothing_to_write: "Il n'y a rien à écrire : un fichier vide ne peut pas aussi finir par un saut de ligne.",
        stale: "Ce fichier a changé sur disque après son ouverture ; rien n'a donc été écrasé. Rechargez-le pour continuer la modification.",
      },
      save: {
        not_file: "Ce chemin a cessé d'être un fichier ordinaire ; le fichier n'a donc pas été enregistré.",
        stale: "Ce fichier a changé sur disque pendant son enregistrement ; rien n'a donc été écrasé.",
        too_large: "Le fichier modifié est plus volumineux que ce que cette application écrit depuis l'éditeur.",
        unexpected_body: "Le contenu enregistré n'a pas pu être relu comme du texte ; ses détails sont donc inconnus.",
      },
    },
    eol: {
      action: {
        commit_as_is: "Valider tel quel",
        fix_and_commit: "Corriger et valider",
      },
      autocrlf: {
        false: "Désactivé",
        input: "Stocker LF, laisser les fichiers tels quels",
        true: "Stocker LF, checker CRLF",
        unset: "Non configuré",
      },
      config_unusable: "Ce dépôt a un réglage de fins de ligne que Git ne peut pas lire ; rien n'a donc pu être vérifié avant la validation.",
      config_unreachable: "La correction des fins de ligne n'a pas pu s'exécuter.",
      nothing_selected: "Aucun fichier n'a été sélectionné pour la vérification.",
      write_failed: "La correction des fins de ligne n'a pas pu être écrite dans certains fichiers.",
      platform: {
        unix: "LF (convention Unix)",
        windows: "CRLF (convention Windows)",
      },
      profile: {
        crlf: "CRLF",
        empty: "Aucun",
        lf: "LF",
        lone_cr: "CR isolé",
        mixed: "Mixte",
      },
      refuse: {
        crlf_would_be_replaced_by_lf: "CRLF serait remplacé par LF dans ce fichier",
        lf_would_be_replaced_by_crlf: "LF serait remplacé par CRLF dans ce fichier",
      },
      safecrlf: {
        false: "Désactivé",
        true: "Refuser les conversions avec perte",
        warn: "Avertir mais convertir quand même",
      },
      target: {
        crlf: "CRLF",
        lf: "LF",
        platform: "Valeur par défaut de la plateforme",
      },
      unreadable: {
        attributes: "Git n'a pas signalé les règles de fins de ligne de ce fichier ; il n'a donc pas été vérifié.",
        io: "Ce fichier n'a pas pu être ouvert ; il n'a donc pas été vérifié.",
        missing: "Ce fichier n'est pas sur disque ; il n'a donc pas été vérifié.",
        too_large: "Ce fichier est plus volumineux que ce que la vérification pré-commit lit ; il n'a donc pas été vérifié.",
      },
      warning: {
        crlf_to_lf: "Valider supprimera les fins CR de ce fichier, et elles ne reviendront pas",
        lf_to_crlf: "Le checkout transformera les fins LF de ce fichier en CRLF",
      },
    },
    error: {
      bare_repository: "Les dépôts nus ne peuvent pas être ouverts dans le workbench",
      crashed: "Git s'est arrêté inopinément pendant l'exécution de cette commande ; rien n'a été modifié",
      credential_rejected: "Le remote a refusé votre connexion, ou Git n'a pas pu demander d'identifiant. Vérifiez l'identifiant utilisé pour cet hôte.",
      credential_helper_failed: "Git n'a pas pu exécuter le gestionnaire d'identifiants ; aucun identifiant n'a donc été envoyé. Vérifiez le réglage credential.helper (git config --get-all credential.helper) et que le gestionnaire peut s'exécuter.",
      destination_occupied: "Le dossier de destination n'est pas vide ; Git n'y écrira donc pas. Choisissez un dossier vide.",
      disk_full: "Le disque qui héberge ce dépôt est plein. Libérez de l'espace et réessayez.",
      git_failed: "La commande git a échoué",
      git_not_found: "Git est introuvable dans le PATH. Installez Git ou configurez son emplacement.",
      git_version_unsupported: "Cette version de Git est trop ancienne, les fonctionnalités en ligne de commande sont donc désactivées. Mettez Git à niveau ou pointez vers un exécutable plus récent.",
      git_unparsable_version: "Impossible de lire la version de Git depuis l'exécutable configuré.",
      host_key_unverified: "Git ne s'est pas connecté car SSH n'a pas pu vérifier l'identité de ce serveur.",
      index_lock: "Une autre opération Git utilise encore ce dépôt. Fermez l'autre client Git et réessayez.",
      internal: "Une erreur interne s'est produite. Consultez le journal pour plus de détails.",
      invalid_oid: "Ce hash de commit n'est pas un identifiant d'objet valide. Recopiez-le depuis le log.",
      invalid_path: "Ce chemin ne peut pas être ouvert. Choisissez un dossier existant.",
      io: "Une opération sur fichier a échoué",
      lfs_unavailable: "Git n'a pas pu terminer l'opération car Git LFS est indisponible",
      none: "La commande s'est terminée sans erreur",
      not_a_repository: "Ce dossier n'est pas un dépôt Git. Ouvrez le dossier parent, ou clonez.",
      not_found: "Cet objet Git n'existe plus. Actualisez pour voir l'état actuel.",
      not_implemented: "Le moteur Git configuré ne prend pas en charge cette opération.",
      open_failed: "Le dépôt n'a pas pu être ouvert",
      object_corrupt: "Certains objets du dépôt sur disque sont endommagés et Git n'a pas pu les lire",
      operation_in_progress: "Un rebase, cherry-pick, revert ou fusion est encore en cours. Terminez-le ou abandonnez-le d'abord.",
      porcelain_unsupported: "Cette version de Git ne prend pas en charge le format de commande demandé. Mettez Git à niveau.",
      repo_not_found: "Ce dépôt n'est plus ouvert ici",
      read_lane_busy: "Cette application rattrape encore d'autres lectures de dépôt. Réessayez dans un instant.",
      write_lane_busy: "D'autres opérations du dépôt sont encore en cours. Celle-ci n'a pas démarré ; réessayez.",
      source_not_a_repository: "Cette adresse n'est pas un dépôt Git. Vérifiez l'adresse ou le chemin saisi.",
      ssh_key_rejected: "Le remote a refusé la clé SSH qu'on lui a donnée. Vérifiez quelle clé vous utilisez pour cet hôte.",
      too_many_repositories: "Trop de dépôts sont ouverts. Ferdez-en un avant d'en ouvrir un autre.",
      transport_failed: "La connexion au remote s'est terminée avant que Git puisse échanger des données",
      unsafe_ownership: "Git n'ouvrira pas ce dépôt parce que son dossier appartient à un autre compte utilisateur.",
      window_limit: "Trop de fenêtres sont ouvertes. Fermez-en une et réessayez ; la limite est {{context}}.",
      window_open_failed: "Une nouvelle fenêtre n'a pas pu être ouverte ({{context}}).",
      write_blocked: "Git n'a pas pu écrire dans le dépôt. Vérifiez que son dossier existe et autorise l'écriture.",
    },
    fetch: {
      auth_failed: "Échec de l'authentification pendant la récupération",
      cancelled: "La récupération s'est arrêtée ici, les remotes ci-dessous n'ont jamais été contactés",
      complete: "Tous les remotes ont été récupérés",
      failed: "La récupération a échoué",
      one_cancelled: "La récupération s'est arrêtée avant la fin du remote",
      one_complete: "La récupération est terminée",
      partial: "Certains remotes ont été récupérés, mais ceux-ci ont échoué :",
      unshallow_redundant: "Ce dépôt a déjà son historique complet, il n'y a donc plus rien à récupérer en profondeur",
    },
    frame: {
      checksum: "Une réponse est arrivée endommagée et a été écartée. Réessayez.",
      count: "Il manquait une partie d'une réponse ; elle n'a donc pas été utilisée. Réessayez.",
      expired: "Cette réponse était trop volumineuse pour rester ouverte plus longtemps. Réessayez.",
      not_a_frame: "Une réponse est revenue dans une forme que cette version ne peut pas lire. Mettez l'application à jour.",
      over_cap: "Une réponse était plus volumineuse que ce qu'un seul message peut faire. Réessayez.",
      truncated: "Une réponse est revenue tronquée. Réessayez.",
      version: "Une réponse utilise un format de message plus récent que ce que cette version comprend. Mettez l'application à jour.",
    },
    gitop: {
      idle: "Aucune opération en cours",
      merging: "Fusion en cours",
      rebasing: "Rebase en cours",
      cherry_picking: "Cherry-pick en cours",
      reverting: "Revert en cours",
      conflict_blocked: "Résolvez d'abord les conflits restants",
    },
    head: {
      detached: "Aucune branche n'est checkoutée pour l'instant. Choisissez une branche pour continuer à travailler.",
      failed: "Impossible de résoudre HEAD",
    },
    history_order: {
      too_far: "Ces commits sont plus éloignés dans l'historique que la limite de {{context}} commits par opération. Appliquez-les quelques-uns à la fois.",
      stale_selection: "{{context}} des commits sélectionnés ne sont plus dans cet historique. Actualisez le log et choisissez de nouveau.",
    },
    hostkey: {
      alias_unresolved: "Le nom d'hôte de cette adresse vient de votre configuration SSH et n'a pas pu être résolu ; vérifiez l'alias dans ~/.ssh/config",
      line_body: "Les données de clé de cette entrée ne sont pas lisibles comme une clé",
      line_control: "Cette entrée contient des caractères qui ne peuvent pas apparaître dans known_hosts",
      line_fields: "Cette entrée n'a pas les parties qu'il faut à une entrée known_hosts",
      line_pattern: "La partie hôte de cette entrée ne peut pas être utilisée telle qu'écrite",
      line_shape: "Cette entrée n'est pas une ligne de clé known_hosts valide ; rien n'a donc été écrit",
      line_type: "Cette entrée nomme un type de clé que ce SSH ne reconnaît pas",
      no_home: "Votre dossier d'utilisateur n'a pas pu être trouvé ; known_hosts n'a donc pas pu être localisé",
      not_ssh: "Ce remote n'est plus une adresse SSH ; il n'y a donc pas de clé d'hôte à confirmer",
      not_ssh_url: "Cette adresse n'est pas une adresse SSH ; il n'y a donc pas de clé d'hôte à confirmer",
      probe_failed: "L'hôte n'a pas pu être joint pour lire la clé qu'il propose",
      tool_output: "Les outils de clés SSH ont renvoyé quelque chose d'illisible ; aucune empreinte n'a donc pu être affichée",
      tool_unavailable: "Les outils de clés SSH fournis avec git n'ont pas pu être démarrés ; la clé d'hôte n'a donc pas pu être vérifiée",
      write_failed: "La clé d'hôte n'a pas pu être écrite dans known_hosts",
    },
    identity: {
      email_invalid: "Saisissez une adresse e-mail valide",
      missing: "Définissez user.name et user.email avant de valider",
      name_required: "Saisissez un nom d'auteur",
    },
    ignore: {
      address: {
        unsupported: "Ce fichier n'est pas un fichier d'ignorables que cette application peut modifier.",
      },
      exclude: "Ajouter à .git/info/exclude",
      gitignore: "Ajouter à .gitignore",
      not_untracked: "Seuls les fichiers non suivis peuvent être ignorés",
      nothing_selected: "Sélectionnez au moins un fichier à ignorer",
      read: {
        too_large: "Ce fichier d'ignorables est trop volumineux pour être ouvert en modification ici.",
      },
      save: {
        stale: "Ce fichier d'ignorables a changé sur disque depuis son ouverture. Rechargez-le avant d'enregistrer.",
        too_large: "Ce fichier d'ignorables est trop volumineux pour être enregistré depuis ici.",
      },
    },
    image: {
      file_too_large: "Le fichier sur disque est trop volumineux pour être lu ici.",
      file_unreadable: "Le fichier sur disque n'a pas pu être lu.",
      malformed_header: "L'en-tête de cette image revendique des dimensions qui ne peuvent pas être réelles ; rien n'a donc été décodé. Le fichier est peut-être incomplet.",
      missing_side: "Ce fichier n'existe pas de ce côté de la comparaison.",
      too_many_bytes: "Ce fichier image est trop volumineux pour un aperçu ici.",
      too_many_pixels: "Cette image a plus de pixels que ce que cet aperçu peut afficher.",
      unsupported_format: "Ce format d'image n'a pas d'aperçu.",
    },
    index: {
      failed: "La liste préparée n'a pas pu être lue ou enregistrée. Consultez les détails pour connaître la raison.",
    },
    init: {
      unavailable: "L'initialisation de dépôt est indisponible dans cette version",
    },
    job: {
      cancelled: "L'opération a été annulée",
      auto_fetch: "Récupération automatique",
      clone: "Clone",
      commit: "Commit",
      fetch: "Récupérer",
      fetch_all: "Récupérer tous les remotes",
      fetch_unshallow: "Téléchargement de l'historique manquant",
      fsck: "Vérification du dépôt",
      op: "Opération Git",
      pull: "Mettre à jour (pull)",
      update: "Mettre à jour le projet",
      push: "Pousser",
      pushTag: "Pousser le tag",
      submodule_update: "Récupération du contenu des sous-modules",
      probe_host_key: "Vérification de l'identité du serveur",
      lfs_fetch: "Téléchargement des objets LFS",
      lfs_pull: "Remplacement des pointeurs LFS dans vos fichiers",
      lfs_push: "Téléversement des objets LFS",
      deleteRemoteBranch: "Supprimer la branche remote",
    },
    lfs: {
      unavailable: "Les fonctionnalités Git LFS sont indisponibles dans cette fenêtre, car le composant qui exécute Git LFS n'a pas été démarré.",
      available: "Git LFS est disponible",
      binary_missing: "Git LFS n'est pas installé ; les fichiers volumineux restent donc des pointeurs.",
      version_too_old: "Cette version de Git LFS est trop ancienne pour transférer des objets. Mettez Git LFS à jour et réessayez.",
      version_unreadable: "Cette version de Git LFS n'a pas pu être identifiée ; les fichiers volumineux restent donc des pointeurs. Vérifiez votre installation de Git LFS.",
      not_initialised: "Ce dépôt n'est pas configuré pour Git LFS ; ses objets ne sont donc pas transférés. Exécutez git lfs install pour le configurer.",
      state_unknown: "La configuration Git LFS de ce dépôt n'a pas pu être lue ; les objets ne sont donc pas transférés. Les fichiers restent des pointeurs.",
      paths_unreadable: "Le contenu de certains fichiers sélectionnés n'a pas pu être lu ; aucun objet n'a donc été transféré. Actualisez l'état, confirmez votre sélection et relancez le transfert.",
      initialised: {
        yes: "Git LFS est configuré dans ce dépôt",
        no: "Git LFS n'est pas configuré dans ce dépôt",
        unknown: "L'état de configuration de Git LFS n'a pas pu être lu",
      },
      filters: {
        absent: "Aucun filtre de contenu Git LFS n'est configuré dans ce dépôt.",
        partial: "Le filtre de contenu Git LFS n'est que partiellement configuré ; ce que ce dépôt stocke pour un fichier volumineux est donc imprévisible.",
        complete: "Le filtre de contenu Git LFS est configuré.",
      },
      hooks: {
        owned: "Les hooks Git LFS sont déjà installés ici.",
        none: "Aucun hook n'est installé dans ce dépôt.",
        foreign: "Ce dépôt a des hooks que Git LFS ne possède pas ; sa configuration les remplacerait donc.",
      },
      hook_spawn_failed: "Le hook de checkout Git LFS n'a pas pu être démarré.",
      remote_missing_object: "Le serveur n'a pas un objet Git LFS ; ce fichier ne peut donc pas être téléchargé.",
      missing_local_object: "Un objet Git LFS manque sur cette machine ; il ne peut donc pas être téléversé. Récupérez-le d'abord.",
      transport: "Git LFS n'a pas pu joindre le serveur.",
      smudge_failed: "Git LFS n'a pas pu remplacer le fichier par son contenu réel ; il peut donc manquer dans l'arborescence de travail.",
      unknown_failure: "L'opération Git LFS a échoué.",
      plan: {
        ready: "Les objets sont prêts à transférer",
        nothing_to_do: "Tout dans cette sélection est déjà ici",
        empty_scope: "Aucun fichier n'est sélectionné ; il n'y a donc rien à transférer.",
        no_eligible_paths: "Aucun des fichiers sélectionnés n'est stocké avec Git LFS.",
        unaddressable_scope: "Git LFS ne peut pas sélectionner le fichier {{context}} par son nom, car son nom contient un de ces caractères ( , [ ? * ). Git LFS les lit comme un séparateur de liste ou un joker, pas comme partie d'un nom de fichier. Rien n'a été transféré. Transférer tous les fichiers fonctionne, mais prend tout le dépôt.",
        push_oids_unresolved: "L'objet Git LFS derrière un des fichiers sélectionnés est inconnu localement ; seule un téléversement du dépôt entier pourrait l'envoyer. Rien n'a été téléversé.",
        stale: "Les fichiers sur lesquels ce transfert était planifié ne correspondent plus à ce que le dépôt signale ; rien n'a donc été transféré. Actualisez l'état du dépôt, confirmez votre sélection et relancez le transfert.",
      },
      spawn: {
        no_dry_run: "Git LFS n'a pas d'aperçu pour cette opération ; rien n'a donc été exécuté.",
        empty_oid_list: "Le téléversement ne nommait aucun objet à envoyer ; rien n'a donc été téléversé.",
        missing_remote: "Le téléversement n'avait pas de remote où envoyer les objets ; rien n'a donc été téléversé.",
      },
      push: {
        no_remote: "Ce dépôt n'a pas de remote où Git LFS pourrait pousser des objets ; rien n'a donc été téléversé. Ajoutez d'abord un remote.",
      },
      install: {
        failed: "Git LFS n'a pas pu être configuré pour ce dépôt. Consultez les détails pour ce qu'il a signalé.",
      },
      entry: {
        needs_transfer: "Doit être transféré",
        transfer_not_needed: "Objet déjà sur cette machine",
        content_present: "Contenu réel déjà dans l'arborescence de travail",
        not_lfs_tracked: "Non stocké avec Git LFS",
        malformed_pointer: "Le fichier pointeur est malformé et sera laissé en paix",
        missing_local_object: "Objet manquant localement — le téléversement échouerait",
      },
    },
    log: {
      commit_not_found: "Le commit n'est plus atteignable",
      invalid_path: "Le filtre de chemin n'est pas un chemin de dépôt valide",
      invalid_regex: "Le filtre n'est pas une expression régulière valide",
      no_start: "Sélectionnez une branche ou un commit depuis lequel démarrer le log",
    },
    longpaths: {
      blocked: "Un chemin est plus long que ce que Windows autorise ; Git n'a donc pas pu le traiter. Activez la prise en charge des chemins longs et réessayez.",
      warning: "Git n'a pas pu lire tous les chemins car certains sont plus longs que ce que Windows autorise ; cette liste peut donc être incomplète. Activez la prise en charge des chemins longs.",
    },
    merge: {
      failed: "La fusion a échoué",
      stopped_on_conflict: "La fusion s'est arrêtée sur des conflits à résoudre",
    },
    merge_pick: {
      needs_choice: "Ce commit est une fusion ; il a donc plus d'un parent. Choisissez contre quel parent garder les modifications avant de l'appliquer.",
      not_a_merge: "Ce commit a un seul parent ; il n'y a donc pas de mainline à choisir. Relancez sans en choisir une.",
      mainline_out_of_range: "La mainline choisie n'est pas un des parents de ce commit. La branche a peut-être été fusionnée à nouveau ; choisissez de nouveau.",
      mainline_not_positive: "La mainline se compte à partir de 1 ; elle ne peut donc pas être zéro ou négative. Choisissez un parent dans la liste.",
    },
    object: {
      invalid: "Ce nom ne désigne pas un objet Git valide. Choisissez de nouveau la branche, le tag ou le commit.",
    },
    oplog: {
      io: "Impossible d'écrire l'historique des opérations",
      parse: "L'historique des opérations est corrompu",
    },
    pathspec: {
      no_match: "Aucun fichier du dépôt ne correspond à ce chemin",
    },
    pull: {
      auth_failed: "Échec de l'authentification pendant la mise à jour",
      blocked: {
        local_changes: "Vos modifications non validées seraient écrasées par la mise à jour",
        untracked: "Un fichier non suivi ici serait écrasé par la mise à jour",
      },
      conflicting_flags: "Ces options de mise à jour ne peuvent pas être combinées",
      failed: "La mise à jour a échoué",
      flags_not_applicable: "Ces options ne s'appliquent qu'aux mises à jour par fusion",
      invalid_options: "Les options de mise à jour sont invalides",
      no_current_branch: "Un HEAD détaché n'a pas de branche à mettre à jour",
    },
    push: {
      auth_failed: "Échec de l'authentification pendant la poussée",
      detached: "Un HEAD détaché ne peut pas être poussé",
      failed: "La poussée a échoué",
      hook_declined: "Le remote a refusé la poussée à cause d'une règle côté serveur sur cette branche",
      no_destination: "Cette branche n'a pas de dépôt remote où pousser. Ajoutez d'abord un remote.",
      no_head: "Il n'y a aucun commit à pousser",
      remote_checked_out: "Le dépôt que vous poussez a cette branche checkoutée dans sa propre copie de travail ; il n'acceptera donc pas la mise à jour. Poussez une autre branche, ou utilisez un dépôt nu comme remote.",
      rejected: "La poussée a été rejetée car le remote a des commits plus récents",
      shallow_rejected: "C'est un clone superficiel : une partie de son historique n'a jamais été téléchargée, et le remote n'acceptera pas de commits bâtis sur la partie manquante.",
      unsupported_combo: "Ces options de poussée ne peuvent pas être combinées",
    },
    rebase: {
      failed: "Le rebase s'est arrêté avant la fin. Résolvez-le ou abandonnez-le et réessayez.",
      pause: {
        applying: "Le rebase applique ses patches un à un.",
        awaiting: "Le rebase est en pause sur ce commit, en attente de continuation.",
        conflicts: "Le rebase est en pause sur des conflits.",
        editing: "Le rebase est en pause pour que vous puissiez amender ce commit.",
      },
      stopped_on_conflict: "Le rebase s'est arrêté parce qu'un commit a rencontré des conflits. Résolvez-les pour continuer.",
      skip_drops_unrelated_work: "Passer ce commit jette {{context}} de vos modifications non validées qui ne sont pas des résolutions de conflit, et git affiche un succès pendant qu'il le fait. Rien ne les restaure. Terminez ou mettez en stash ces modifications d'abord, ou utilisez Passer dans la bannière, qui les nomme et demande d'abord.",
      abort_drops_unrelated_work: "Abandonner ce rebase jette {{context}} de vos modifications non validées qui ne sont pas des résolutions de conflit, et git affiche un succès pendant qu'il le fait. Rien ne les restaure. Terminez ou mettez en stash ces modifications d'abord, ou utilisez Abandonner dans la bannière, qui les nomme et demande d'abord.",
    },
    recovery: {
      applied: {
        longpaths: "La prise en charge des chemins longs est maintenant activée pour ce dépôt",
        trusted: "Git fait maintenant confiance à ce dépôt",
      },
      clone_from_origin: "Cloner une copie neuve depuis le remote",
      fsck: {
        clean: "La vérification du dépôt n'a trouvé aucun dommage",
        corrupt: "Git ne peut pas lire certains objets de ce dépôt ; son historique peut donc être incomplet",
        unclassified: "La vérification du dépôt s'est terminée sur une réponse que ce programme ne peut pas interpréter",
        unreachable: "Certains objets ne sont plus atteignables depuis une branche ; c'est normal et ne nécessite aucune réparation",
      },
      discard_untracked_and_retry: "Supprimer les fichiers non suivis et réessayer",
      fetch_unshallow: "Télécharger l'historique manquant",
      install_lfs: "Installer Git LFS",
      none: "Il n'y a pas de réparation automatique sûre pour cet échec",
      open_conflict_resolution: "Résoudre les conflits",
      open_operation_status: "Ouvrir l'état de l'opération",
      open_remote_setup: "Gérer les remotes",
      open_signing_settings: "Ouvrir les paramètres de signature",
      pull_then_retry: "Tirer, puis pousser de nouveau",
      retry_same_command: "Réessayer",
      retry_with_auth: "Réessayer avec de nouveaux identifiants",
      review_host_key: "Examiner la clé d'hôte",
      run_fsck: "Vérifier le dépôt à la recherche de dommages",
      set_config_and_retry: "Appliquer le réglage suggéré et réessayer",
      set_identity: "Configurer l'identité",
      stash_then_retry: "Mettre les modifications en stash et réessayer",
      trust_repository: "Accorder sa confiance à ce dépôt",
    },
    ref: {
      locked: "Git n'a pas pu mettre à jour une ref car un fichier de verrouillage est en travers. Fermez l'autre processus Git et réessayez.",
    },
    refname: {
      at_brace: "Un nom de ref ne peut pas contenir « @{ »",
      component_lock: "Un composant de nom de ref ne peut pas commencer par « .lock »",
      component_start_dot: "Un composant de nom de ref ne peut pas commencer par « . »",
      consecutive_slashes: "Un nom de ref ne peut pas contenir de barres obliques consécutives",
      control_or_space: "Un nom de ref ne peut pas contenir d'espaces ni de caractères de contrôle",
      double_dot: "Un nom de ref ne peut pas contenir « .. »",
      empty: "Un nom de ref ne peut pas être vide",
      forbidden_char: "Le nom contient un caractère non autorisé dans les refs",
      invalid: "Saisissez un nom de ref Git valide",
      leading_dash: "Un nom de ref ne peut pas commencer par « - »",
      leading_dot: "Un nom de ref ne peut pas commencer par « . »",
      lone_at: "Un nom de ref ne peut pas être juste « @ »",
      trailing_dot: "Un nom de ref ne peut pas finir par « . »",
      trailing_slash: "Un nom de ref ne peut pas finir par « / »",
    },
    remote: {
      empty_url: "Saisissez une URL de remote",
      invalid_name: "Saisissez un nom de remote valide",
      invalid_url: "Saisissez une URL ou un chemin de remote valide",
      name: "Saisissez un nom de remote",
      not_found: "Aucun remote portant ce nom n'existe dans ce dépôt",
    },
    repair: {
      unavailable: "Ce programme ne peut pas vérifier ni réparer ce dépôt, car ses opérations Git sont fournies par un composant sans ces capacités",
    },
    repo: {
      unborn: "Le dépôt n'a pas encore de commits",
      audit_unavailable: "Ce programme n'a pas pu vérifier si ce dépôt porte une configuration Git exécutable ; il n'a donc pas exécuté cette opération",
    },
    reset: {
      failed: "La réinitialisation ne s'est pas terminée. Actualisez pour voir l'état actuel.",
      hard_drops_work: "Une réinitialisation hard ici jette {{context}} de vos modifications non validées de fichiers suivis, et git signale un succès pendant qu'il le fait. Rien ne les restaure. Mettez ces modifications en stash ou validez-les d'abord, ou lancez la réinitialisation depuis la liste des commits ou le reflog, qui les nomment et demandent d'abord.",
    },
    restore: {
      nothing_selected: "Sélectionnez au moins un fichier à prendre de ce commit",
      missing_in_commit: "Ce commit ne contient pas ce fichier",
      not_a_file: "Ce nom est un dossier ou un sous-module dans ce commit, pas un fichier avec une seule version à prendre",
      blocked_unmerged: "Ce fichier a encore un conflit non résolu. Le restaurer écarterait votre résolution.",
      blocked_untracked: "Un fichier ici n'est pas suivi par Git ; le restaurer l'écraserait sans moyen d'annuler.",
      blocked_occupied_directory: "Un fichier se tient là où un dossier de ce nom devrait être. La restauration supprimerait ce fichier.",
      incomplete: "La restauration ne s'est pas terminée, et certains fichiers ont peut-être déjà été remplacés. Cela ne peut pas être annulé — actualisez pour voir l'état actuel.",
    },
    revert: {
      no_file_changes: "Ce commit ne modifie aucun des fichiers sélectionnés",
      no_commit_with_paths: "Un revert fichier par fichier laisse toujours ses modifications préparées. Désactivez la sélection de fichiers pour faire un revert sans validation.",
      mainline_with_paths: "Un revert fichier par fichier compare toujours au premier parent du commit. Effacez la sélection de fichiers pour choisir un autre parent.",
      failed: "Le commit n'a pas pu être rétabli",
      stopped_on_conflict: "Le revert s'est arrêté parce qu'un commit a rencontré des conflits. Résolvez-les pour continuer.",
      rename: "Ce fichier a été renommé ; les lignes que ce Diff retire appartiennent donc à son ancien nom et ne peuvent pas être remises un bloc de modification à la fois. Modifiez ces lignes vous-même.",
      gitlink: "Ce chemin est un sous-module, qui enregistre un commit plutôt que des lignes de fichier ; il n'y a donc pas de blocs de modification à rétablir ici.",
      new_file: "Ce fichier n'a pas encore de version validée ; aucune de ses lignes ne vient d'ailleurs où la rétablir. Éditez pour retirer les lignes voulues.",
      binary: "Ce fichier est binaire ou trop volumineux pour une comparaison ligne à ligne ; il n'y a donc pas de blocs de modification à rétablir ici.",
      worktree_missing: "Ce fichier est supprimé sur disque ; il n'y a donc pas de lignes à rétablir ici. Faites un retour en arrière sur le fichier pour le ramener.",
      lossy_bytes: "Ce fichier a des fins de ligne ou des octets qu'une écriture ligne à ligne ne peut pas restaurer exactement ; le bloc de modification a donc été laissé en paix. Faites un retour en arrière sur tout le fichier — cela écarte aussi ses autres modifications — ou modifiez ces lignes vous-même.",
      whitespace_display_mismatch: "Ignorer les espaces masque une partie des modifications de ce fichier ; les blocs de modification affichés à l'écran ne sont donc pas ceux qu'utiliserait cette écriture, et le fichier est resté intact. Désactivez l'ignorance des espaces et sélectionnez de nouveau.",
      empty_selection: "Aucun bloc de modification n'est sélectionné. Sélectionnez d'abord les lignes à rétablir.",
      stale_hunk: "Les blocs de modification de ce fichier ne correspondent plus à ceux de l'écran ; rien n'a donc été rétabli. Actualisez le Diff, puis rétablissez de nouveau.",
      stale_view: "Le fichier a changé sur disque après le calcul de ce Diff. Actualisez le Diff, puis rétablissez de nouveau.",
      changed_nothing: "Rétablir ce bloc de modification laisserait le fichier exactement tel qu'il est maintenant.",
    },
    revision: {
      unknown: "Git n'a pas trouvé cette révision ni ce chemin dans ce dépôt",
    },
    reword: {
      failed: "Le message du commit n'a pas pu être changé",
    },
    rollback: {
      conflicts_blocked: "Résolvez les conflits avant le retour en arrière",
      nothing_selected: "Sélectionnez au moins un fichier pour le retour en arrière",
    },
    session: {
      path_not_changed: "Le fichier n'a pas changé sur disque",
    },
    settings: {
      future_schema: "Le fichier de paramètres a été écrit par une version plus récente et ne peut pas être lu",
      io: "Le fichier de paramètres n'a pas pu être lu ou écrit",
      parse: "Le fichier de paramètres n'est pas du JSON valide",
      context_range: "Cette taille de contexte est hors de la plage que les paramètres de diff autorisent.",
      zoom_range: "Ce niveau de zoom est hors de la plage que les paramètres d'apparence autorisent.",
      config_dir: "Paramètres et journal des opérations",
      logs_dir: "Journaux de l'application",
      cache_dir: "Cache",
      dir_unwritable: "Ce dossier n'a pas pu être créé ; il ne peut donc pas être ouvert.",
      launch_failed: "Le gestionnaire de fichiers n'a pas pu être ouvert",
      over_cap: "Le fichier de paramètres est plus volumineux que ce que cette version lit ({{context}}). Votre fichier n'a pas été modifié.",
    },
    stage: {
      failed: "Le jeu préparé n'a pas pu être changé. Rien n'a été préparé.",
    },
    staging: {
      threeway: {
        gitlink: "Ce chemin est un sous-module, qui enregistre un commit plutôt que du contenu de fichier. Préparez plutôt le sous-module entier.",
        binary: "Ce fichier est binaire ; il n'a donc pas de lignes à transmettre d'une version à l'autre. Préparez plutôt le fichier entier.",
        oversized: "Ce fichier est trop volumineux pour être montré version par version. Inspectez-le dans l'outil de diff, ou préparez le fichier entier.",
        no_head: "Ce dépôt n'a pas encore de commits ; il n'y a donc pas de version du dépôt à comparer. Préparez plutôt le fichier entier.",
        unmerged: "Ce fichier a encore des conflits à résoudre ; ses versions ne sont donc pas fixées. Résolvez d'abord les conflits.",
        too_large: "Ces versions diffèrent par trop de lignes pour s'aligner de façon fiable ; rien n'a donc été préparé. Préparez plutôt le fichier entier.",
        stale: "Ce fichier a changé depuis la lecture des versions ; les choix à l'écran ne correspondent donc plus. Rien n'a été préparé — actualisez la comparaison et choisissez de nouveau.",
      },
    },
    stash: {
      empty_scope: "Aucun des fichiers sélectionnés n'a de modifications locales ; rien ne serait mis en stash",
      failed: "L'opération de stash a échoué",
      in_progress: "Terminez ou abandonnez la fusion, le rebase, le cherry-pick ou le revert en cours avant de mettre en stash",
      invalid_selector: "Saisissez une entrée de stash comme stash@{0}",
      keep_index_conflict: "Garder les modifications préparées ne peut pas être combiné avec mettre en stash des fichiers sélectionnés",
      not_found: "L'entrée de stash n'existe plus",
      nothing_to_stash: "Il n'y a aucune modification locale à mettre en stash",
      rename_conflict: "Les fichiers en travers ont changé avant de pouvoir être renommés ; rien n'a donc été renommé et l'entrée de stash est toujours dans la liste",
      rename_failed: "Les fichiers n'ont pas pu être renommés ; l'entrée de stash n'a donc pas été appliquée. Un programme en garde peut-être un ouvert, ou il est en lecture seule.",
      rename_no_room: "Aucun des fichiers en travers n'a pu être renommé : tous les noms disponibles sont déjà pris. Supprimez ou renommez l'un d'eux dans votre dossier, puis réessayez.",
      restore_partial_file: "L'entrée est toujours dans votre liste de stash. Ses modifications de fichiers suivis ont été appliquées, mais son fichier non suivi n'a pas pu être restauré car ce nom est déjà pris dans votre dossier. Pour finir, validez ou annulez les modifications qui viennent d'être appliquées et déplacez le fichier en travers, puis appliquez de nouveau l'entrée — réessayer seul échoue, car les modifications qui viennent d'arriver sont désormais aussi en travers.",
      restore_partial_dir: "L'entrée est toujours dans votre liste de stash. Ses modifications de fichiers suivis ont été appliquées, mais ses fichiers non suivis n'ont pas pu être restaurés car un fichier se tient là où un dossier doit être créé. Pour finir, validez ou annulez les modifications qui viennent d'être appliquées et déplacez ce fichier, puis appliquez de nouveau l'entrée — réessayer seul échoue, car les modifications qui viennent d'arriver sont désormais aussi en travers.",
      restore_partial_unnamed: "L'entrée est toujours dans votre liste de stash et une partie a été appliquée, mais le reste n'a pas pu être restauré et git n'a pas dit ce qui est en travers. Parcourez les modifications qui viennent d'être appliquées, faites de la place pour ce que l'entrée veut encore écrire, puis appliquez de nouveau l'entrée.",
    },
    status: {
      failed: "L'arborescence de travail n'a pas pu être vérifiée à la recherche de modifications",
    },
    submodule: {
      parse_key_without_section: "Le fichier .gitmodules a un réglage au-dessus de sa première section [submodule]",
      parse_unterminated_section: "Le fichier .gitmodules a un en-tête de section sans « ] » fermant",
      parse_unterminated_quote: "Le fichier .gitmodules a une valeur entre guillemets sans guillemet fermant",
      parse_invalid_key: "Le fichier .gitmodules a une valeur sans nom de réglage avant le « = »",
      parse_invalid_escape: "Le fichier .gitmodules utilise une séquence d'échappement avec barre oblique inverse que la configuration Git n'autorise pas",
      parse_missing_name: "Une section [submodule] du fichier .gitmodules n'a pas de nom",
      parse_missing_field: "Un sous-module du fichier .gitmodules n'a pas de path défini",
      parse_invalid_path: "Un chemin de sous-module du fichier .gitmodules n'est pas un chemin à l'intérieur du dépôt",
      parse_duplicate_path: "Deux sous-modules du fichier .gitmodules pointent sur le même chemin",
      parse_record: "Git a signalé un état de sous-module que cette version ne peut pas lire",
      unconfigured: "Ce sous-module n'a pas d'entrée dans le fichier .gitmodules ; il n'y a donc pas d'URL depuis laquelle cloner. Ajoutez le mappage ou retirez le dossier enregistré.",
      missing_url: "Le fichier .gitmodules a une entrée pour ce sous-module sans réglage url. Ajoutez l'URL et réessayez.",
      commit_missing: "Le commit qu'enregistre ce sous-module n'existe plus dans son remote ; il ne peut donc pas être récupéré. Mettez à jour le commit enregistré dans le dépôt parent.",
      transport_blocked: "Git refuse de cloner un sous-module depuis un chemin de dossier local. Servez le dépôt enfant en http:// ou ssh://, ou clonez-le vous-même.",
      path_not_found: "Aucun sous-module n'est plus enregistré à ce chemin. Actualisez la liste pour voir l'état actuel.",
      not_initialized: "Ce sous-module n'est pas initialisé ; son contenu n'a donc pas été cloné. Initialisez-le et réessayez.",
      already_registered: "Ce chemin contient déjà un sous-module ; il ne peut donc pas être ajouté deux fois. Choisissez un autre chemin.",
      child_dirty: "Git a refusé de déplacer ce sous-module car il a des modifications non validées, et elles sont toujours là. Ne le mettez à jour de nouveau avec « Forcer » que si les écarter est ce que vous voulez.",
      child_untracked: "Git a refusé de checker ce sous-module car un fichier non suivi ici serait écrasé, et ce fichier est toujours sur disque. Il n'existe dans aucun commit ; « Forcer » le supprimerait donc définitivement — ouvrez le sous-module et traitez-le d'abord.",
      child_blocked: "Ce dossier a déjà des fichiers dedans ; Git n'a donc pas cloné le sous-module dedans. Git a laissé ces fichiers en paix ; videz le dossier ou déplacez-le, puis réessayez.",
      clone_failed: "Le sous-module n'a pas pu être cloné ; son contenu n'a donc pas été récupéré. Les raisons sont ci-dessous : un dépôt renommé, un accès manquant, ou pas de réseau. Rien d'autre dans ce dépôt n'a été modifié.",
      path_empty: "Saisissez le chemin du dossier du sous-module dans le dépôt.",
      path_option_like: "Un chemin de sous-module ne peut pas commencer par un tiret. Choisissez un nom de dossier qui ne le fait pas.",
      path_absolute: "Un chemin de sous-module est relatif à la racine du dépôt. Retirez la barre oblique initiale ou la lettre de lecteur.",
      unavailable: "Les actions de sous-module ont besoin de la ligne de commande Git, qui n'a pas été fournie à cette version. La liste ci-dessus reflète toujours le dépôt.",
      selection_empty: "Sélectionnez d'abord au moins un sous-module. Cette application ne lancera pas une mise à jour de tous les sous-modules du dépôt sur une sélection vide.",
      config_framing: "Git a renvoyé ses réglages de sous-module dans une forme que cette version ne peut pas lire ; les marqueurs de désynchronisation sont donc indisponibles. Aucun sous-module n'a été modifié.",
    },
    sync: {
      update: {
        park_failed: "Les modifications locales n'ont pas pu être mises de côté ; la mise à jour n'a donc pas démarré. Rien n'a été récupéré, fusionné, rebasé ni supprimé.",
        protected_refused: "La mise à jour par réinitialisation au remote a été refusée car la branche cible entrante est protégée. La mise à jour ne s'est pas exécutée, et les modifications déjà mises de côté sont toujours dans l'entrée de stash.",
        pull_failed: "La mise à jour a été refusée, et les modifications mises de côté n'ont pas pu être remises non plus. Elles sont toujours dans l'entrée de stash ; le dépôt est inchangé.",
        prune_unavailable: "Git n'a pas pu être interrogé sur les refs remote-tracking périmées ; la partie branches supprimées de ce rapport peut donc être incomplète.",
        skip_current: "La branche a été conservée car c'est la branche actuellement checkoutée",
        skip_delete_failed: "Git a refusé de supprimer la branche ; elle a donc été conservée. Le refus signale sa propre raison dans les détails",
        skip_protected: "La branche a été conservée car elle figure sur la liste des branches protégées",
        stash_kept: "Mis à jour, mais les modifications en stash n'ont pas pu être restaurées et sont toujours dans la liste des stash",
      },
    },
    tag: {
      create_failed: "Le tag n'a pas pu être créé",
      delete_failed: "Le tag n'a pas pu être supprimé",
      exists: "Un tag portant ce nom existe déjà",
      not_found: "Le tag n'existe plus",
    },
    tools: {
      diff_tool: "Réglage de l'outil de diff externe",
      external_editor: "Réglage de l'éditeur externe",
      not_configured: "Aucun outil externe n'est configuré pour cette action",
      role_missing: "L'outil externe demande un fichier que cette action n'a pas",
      staged_not_file: "Ce chemin n'est pas un fichier ordinaire ; l'outil externe n'a donc pas de contenu de fichier à ouvrir.",
      staged_oversized: "Ce fichier est plus volumineux que ce que cette application lit ({{context}}) ; l'outil externe n'a donc pas été ouvert.",
      template_invalid: "Le modèle de commande de l'outil n'est pas utilisable",
      name_unsupported: "Le nom du programme de l'outil ne peut pas être lancé sûrement",
      merge_tool: "Réglage de l'outil de fusion externe",
      launch: "L'outil externe n'a pas pu être préparé",
      launch_failed: "La commande de l'outil externe n'a pas pu être démarrée",
      terminal: "Réglage du terminal externe",
    },
    undo: {
      no_commit: "Cette opération n'a pas de commit où revenir",
      root_commit: "Le commit initial ne peut pas être annulé ainsi",
    },
    unstage: {
      binary: "Ce fichier est binaire ou trop volumineux pour une comparaison ligne à ligne. Dépréparez plutôt le fichier entier.",
      conflicts_blocked: "Résolvez les conflits avant de dépréparer des lignes",
      gitlink: "Ce chemin est un sous-module, qui n'a pas de lignes de fichier à dépréparer. Dépréparez plutôt le sous-module entier.",
      new_file: "Ce fichier est nouveau ; toutes ses lignes ont donc été ajoutées ensemble. Dépréparez plutôt le fichier entier.",
      nothing_selected: "Sélectionnez au moins une ligne modifiée à dépréparer",
      nothing_staged: "Ce fichier n'a plus rien de préparé. Actualisez la liste des modifications pour voir l'état actuel.",
      rename: "Ce fichier a été renommé ; ses lignes ne peuvent donc pas être dépréparées une à une. Dépréparez plutôt le fichier entier.",
    },
    update: {
      busy: "Une mise à jour est déjà en cours de téléchargement. Attendez sa fin ou relancez l'application pour réessayer.",
      check: {
        signature: "La signature de la mise à jour ne correspond pas à la version qu'elle a annoncée ; elle n'a donc pas été installée",
        misconfigured: "Cette version de l'application a été publiée sans adresse de mise à jour valide",
        endpoint_error: "L'adresse de mise à jour avec laquelle cette version a été publiée ne peut pas être utilisée",
        network: "Impossible de joindre le serveur de mise à jour. Vérifiez votre connexion et réessayez.",
        target_missing: "Le serveur de mise à jour n'a pas encore de publication pour cette plateforme",
      },
      delivery: {
        system_package: "Cette copie de l'application est gérée par le gestionnaire de paquets de votre système ; les mises à jour viennent donc de là",
        platform_unsupported: "Cette plateforme n'a pas de mise à jour en application ; installez donc les nouvelles versions à la main",
        not_provisioned: "Cette version de l'application n'a pas de canal de mise à jour propre",
      },
      hold: {
        policy_disabled: "Les vérifications automatiques de mise à jour sont désactivées dans les paramètres",
        manual_only: "Les vérifications automatiques de mise à jour sont désactivées ; l'application ne demande donc que quand vous le lui dites",
        delivery_unavailable: "Cette copie de l'application ne peut pas installer une mise à jour seule",
        throttled: "L'application a déjà interrogé les mises à jour récemment",
      },
      install: {
        network: "La mise à jour n'a pas pu être téléchargée. Réessayez.",
        signature: "La mise à jour téléchargée a échoué à son contrôle de signature ; elle n'a donc pas été installée",
        pending: "Aucune mise à jour téléchargée n'est encore prête à installer",
        stale: "Cette version n'est plus celle qui a été téléchargée. Recherchez les mises à jour de nouveau.",
      },
      no_update: "Le serveur de mise à jour n'a rien de publié pour cette plateforme",
      suppressed: {
        unparsable: "Le numéro de version publié n'a pas pu être compris",
        not_newer: "Vous êtes déjà sur cette version ou une plus récente",
        prerelease_on_stable: "Une préversion est disponible, et le canal stable ne reçoit pas de préversions",
        skipped: "Vous avez choisi de sauter cette version",
      },
      unavailable: "Cette version de l'application ne peut pas vérifier les mises à jour",
    },
    upstream: {
      invalid: "Utilisez <remote>/<branch> issu d'un remote configuré",
    },
    watcher: {
      disabled: "La détection automatique des modifications est indisponible ; les fichiers ne sont donc vérifiés que quand vous actualisez",
      overflow: "Certaines notifications de fichiers ont été sautées ; la liste des modifications peut donc avoir un instant de retard",
      parked: "Ce dépôt est mis de côté pendant que vous travaillez dans un autre ; sa liste des modifications n'est donc pas mise à jour",
      polling: "La détection automatique des modifications est limitée ; les fichiers sont donc vérifiés à intervalle régulier",
    },
    worktree: {
      already_locked: "Ce worktree est déjà verrouillé",
      already_registered: "Cette branche est checkoutée dans un autre worktree",
      branch_exists: "Une branche portant ce nom existe déjà",
      branch_in_use: "Cette branche est checkoutée dans un autre worktree",
      branch_name_required: "Saisissez un nom pour la nouvelle branche",
      detach_conflict: "Un worktree détaché ne peut pas aussi créer une nouvelle branche",
      dirty: "Ce worktree a des fichiers non validés ou non suivis ; rien n'a été retiré",
      failed: "Git n'a pas pu terminer l'opération de worktree",
      is_main: "C'est la copie de travail principale ; elle ne peut pas être retirée d'ici",
      locked: "Ce worktree est verrouillé ; déverrouillez-le avant de le retirer",
      not_a_worktree: "Ce chemin n'est pas un worktree enregistré",
      not_locked: "Ce worktree n'est pas verrouillé",
      origin_required: "Choisissez le commit ou la branche à checker",
      path_empty: "Saisissez un emplacement pour le worktree",
      path_exists: "Un fichier ou dossier existe déjà à cet emplacement",
      path_in_git_dir: "Un worktree ne peut pas être créé dans le dossier .git",
      path_invalid: "L'emplacement contient des caractères qui ne peuvent pas être utilisés dans un chemin",
      path_leading_dash: "L'emplacement ne peut pas commencer par « - »",
      path_rejected: "Git a rejeté cet emplacement",
      request_invalid: "Choisissez une branche existante ou un nom de nouvelle branche, pas les deux",
      unavailable: "La gestion des worktrees a besoin de la voie git en ligne de commande",
    },
  },
  'es-ES': {
    blame: {
      failed: "No se pudo cargar la autoría de este archivo",
    },
    blob: {
      too_large: "La versión almacenada de este archivo es demasiado grande para abrirse aquí.",
    },
    branch: {
      checked_out: "Esa rama ya está activada",
      create_failed: "No se pudo crear la rama",
      delete_failed: "No se pudo eliminar la rama",
      exists: "Ya existe una rama con este nombre",
      lookup_failed: "No se pudo leer la rama del repositorio",
      not_found: "La rama ya no existe",
      not_merged: "La rama no está totalmente fusionada; use el borrado forzado para eliminarla",
      protected: "Esta operación está bloqueada porque la rama está protegida. Consulte Ramas protegidas en los ajustes; una omisión del repositorio sustituye a la lista global, y «mostrar detalles» indica la lista y la regla que se aplicó.",
      rename_failed: "No se pudo renombrar la rama",
    },
    checkout: {
      block: {
        local_changes: "Este archivo tiene cambios locales que la rama de destino sobrescribiría",
        staged_removal: "Una eliminación que preparó aquí sería sobrescrita por la rama de destino",
        untracked: "Un archivo sin seguimiento aquí sería sobrescrito por la rama de destino",
      },
      discard_failed: "No se pudieron descartar los cambios locales, por lo que no se cambió de rama",
      failed: "No se pudo cambiar el árbol de trabajo. No se modificó nada.",
      no_head: "El repositorio no tiene ningún commit desde el que cambiar",
      rename_no_room: "No se pudo renombrar ninguno de los archivos que bloqueaban el paso: todos los nombres disponibles ya están en uso, por lo que no se cambió de rama. Elimine o renombre uno de ellos en su carpeta y vuelva a intentarlo.",
      stash_failed: "No se pudieron guardar los cambios locales en el stash, por lo que no se cambió de rama",
      stash_kept: "Se cambió de rama, pero los cambios del stash están en conflicto y siguen en la lista de stash",
      unstage_failed: "No se pudo quitar la eliminación preparada del área de preparación, por lo que no se cambió de rama",
    },
    cherry_pick: {
      failed: "No se pudo aplicar el cherry-pick del commit",
    },
    clipboard: {
      read_failed: "No se pudo leer el portapapeles",
      text_unavailable: "El portapapeles ya no contiene texto que pegar",
      too_large: "El texto del portapapeles es demasiado grande para pegarse aquí. Copie una selección más pequeña y vuelva a intentarlo.",
    },
    clone: {
      auth_failed: "La autenticación falló. Revise sus credenciales y la URL del remoto.",
      failed: "La clonación falló",
      network_failed: "No se pudo contactar con el repositorio remoto. Revise la red y la URL.",
      unavailable: "La clonación no está disponible en esta compilación",
    },
    commit: {
      amend_no_head: "No hay ningún commit que enmendar",
      amend_no_message: "El commit enmendado tendría un mensaje vacío",
      conflicts_blocked: "Resuelva los conflictos antes de confirmar los cambios",
      empty_message: "Escriba un mensaje de commit",
      failed: "No se pudo crear el commit",
      gpg_failed: "No se pudo firmar el commit con GPG. Compruebe que hay una herramienta de firma configurada.",
      hook_failed: "Un hook de Git rechazó el commit",
      hook_timeout: "Un hook de Git tardó demasiado y se detuvo, por lo que este commit no se realizó. Corrija el hook o desactive Ejecutar hooks de Git para este commit.",
      nothing_selected: "Seleccione al menos un archivo para confirmar",
      nothing_to_commit: "No hay nada que confirmar. Antes, lleve al área de preparación los cambios que quiera incluir.",
    },
    compare: {
      unknown_revision: "No se pudo resolver la revisión",
    },
    config: {
      failed: "No se pudo leer la configuración del repositorio",
      repair_refused: "Este programa no escribirá ese ajuste de Git porque no puede verificar que el cambio sea seguro",
    },
    conflict: {
      malformed: "Los marcadores de conflicto de este archivo no tienen un formato válido",
      unmerged_files: "Todavía hay archivos sin fusionar; resuelva primero los conflictos",
      removal_blocked: "El conflicto de este archivo afecta a su contenido, por lo que eliminarlo no es una resolución. Abra el archivo para elegir qué versión conservar.",
      removal_nothing_selected: "Seleccione al menos un archivo en conflicto para eliminarlo",
      removal_not_unmerged: "Este archivo ya no está en conflicto, por lo que no se eliminó nada. Actualice para ver su estado actual.",
      mark_resolved_side_kept: "Este archivo se eliminó en un lado y se modificó en el otro, por lo que «marcar como resuelto» conservaría en silencio la versión que esté en el disco. Elija un lado en su lugar, o elimine el archivo.",
      save_resolution_not_unmerged: "Este archivo ya no está en conflicto, por lo que no se escribió nada en él. Actualice para ver su estado actual.",
      unterminated: "Un bloque de conflicto no está terminado",
    },
    console: {
      invalid: "Escriba un comando de git que empiece por «git» y un subcomando",
    },
    credential: {
      applied: "La credencial se guarda solo en memoria para esta sesión y desaparecerá al cerrar la pestaña",
      config_unreadable: "No se pudo leer la configuración del asistente de credenciales de Git, por lo que no se sabe a qué cadena de asistentes de credenciales guardar",
      erase_done: "Ningún asistente de credenciales guarda ya una credencial para este host",
      erase_incomplete: "Un asistente de credenciales todavía guarda una credencial para este host, por lo que el próximo envío podría usarla",
      erase_unverified: "Git aceptó la eliminación, pero no se pudo confirmar que ningún asistente conserve todavía una credencial",
      helper_failed: "El asistente de credenciales terminó con un error",
      incomplete: "Escriba un nombre de usuario y una contraseña o token",
      not_stored: "Git aceptó la credencial, pero ningún asistente de credenciales la guardó",
      protocol_unsupported: "Solo los remotos http y https pueden almacenar una credencial escrita aquí",
      stored: "El asistente de credenciales guardó la credencial para este host",
      unavailable: "El almacenamiento de credenciales no está disponible para este repositorio",
    },
    diff: {
      failed: "No se pudieron comparar los cambios",
      not_changed: "Este archivo no tiene cambios que mostrar",
    },
    drop: {
      no_paths_selected: "Seleccione al menos un archivo que quitar de este commit.",
      unborn: "Todavía no hay commits en este repositorio, por lo que no hay nada que quitar",
      not_in_history: "Este commit ya no está en el historial actual. Actualice el registro y vuelva a intentarlo.",
      only_commit: "Este es el único commit del repositorio, y eliminarlo dejaría un repositorio vacío. Elimine el repositorio en su lugar.",
      merge_in_history: "Hay una fusión entre este commit y la cabecera, y eliminarlo aplanaría esa fusión. Revierta el commit en su lugar.",
      index_dirty: "Confirme o guarde en el stash los cambios preparados antes de reescribir el historial.",
      worktree_dirty: "Confirme o guarde en el stash sus cambios antes de reescribir el historial.",
      conflicts: "Todavía hay una fusión en curso con conflictos sin resolver. Resuélvala o abróquela antes de reescribir el historial.",
      failed: "No se pudo eliminar el commit",
      partial_failed: "No se pudieron quitar los cambios de este commit. Su historial y sus archivos quedaron intactos.",
    },
    edit: {
      refuse: {
        binary: "Este archivo contiene bytes que no son texto, por lo que una edición aquí no podría guardarlos sin cambios.",
        encoding: "Este archivo no es texto UTF-8, por lo que una edición aquí no podría guardarlo sin cambios.",
        large: "Este archivo es más grande de lo que abre el editor en línea.",
        lone_break: "El texto contiene un salto de línea formado por un solo retorno de carro, que git no cuenta como línea. Elija un estilo de fin de línea para guardar.",
        lone_cr: "Este archivo termina sus líneas con un solo retorno de carro, que git no cuenta como salto de línea.",
        not_file: "Esta ruta no es un archivo normal, por lo que no hay contenido que editar aquí.",
        nothing_to_write: "No hay nada que escribir: un archivo vacío no puede terminar además con un salto de línea.",
        stale: "Este archivo cambió en el disco después de abrirse, por lo que no se sobrescribió nada. Vuelva a cargarlo para seguir editando.",
      },
      save: {
        not_file: "Esta ruta dejó de ser un archivo normal, por lo que no se guardó el archivo.",
        stale: "Este archivo cambió en el disco mientras se guardaba, por lo que no se sobrescribió nada.",
        too_large: "El archivo editado es más grande de lo que esta aplicación escribe desde el editor.",
        unexpected_body: "El contenido guardado no pudo leerse de nuevo como texto, por lo que se desconocen sus detalles.",
      },
    },
    eol: {
      action: {
        commit_as_is: "Confirmar tal cual",
        fix_and_commit: "Corregir y confirmar",
      },
      autocrlf: {
        false: "Desactivado",
        input: "Almacenar LF y dejar los archivos como están",
        true: "Almacenar LF y activar con CRLF",
        unset: "Sin configurar",
      },
      config_unusable: "Este repositorio tiene un ajuste de finales de línea que Git no puede leer, por lo que no se pudo comprobar nada antes de confirmar.",
      config_unreachable: "No se pudo ejecutar la corrección de finales de línea.",
      nothing_selected: "No se seleccionaron archivos para comprobar.",
      write_failed: "No se pudo escribir la corrección de finales de línea en algunos archivos.",
      platform: {
        unix: "LF (convención de Unix)",
        windows: "CRLF (convención de Windows)",
      },
      profile: {
        crlf: "CRLF",
        empty: "Ninguno",
        lf: "LF",
        lone_cr: "CR suelto",
        mixed: "Mixto",
      },
      refuse: {
        crlf_would_be_replaced_by_lf: "CRLF se reemplazaría por LF en este archivo",
        lf_would_be_replaced_by_crlf: "LF se reemplazaría por CRLF en este archivo",
      },
      safecrlf: {
        false: "Desactivado",
        true: "Rechazar conversiones con pérdida",
        warn: "Advertir y convertir de todos modos",
      },
      target: {
        crlf: "CRLF",
        lf: "LF",
        platform: "Predeterminado de la plataforma",
      },
      unreadable: {
        attributes: "Git no informó de las reglas de finales de línea de este archivo, por lo que no se comprobó.",
        io: "No se pudo abrir este archivo, por lo que no se comprobó.",
        missing: "Este archivo no está en el disco, por lo que no se comprobó.",
        too_large: "Este archivo es más grande de lo que lee la comprobación previa al commit, por lo que no se comprobó.",
      },
      warning: {
        crlf_to_lf: "Al confirmar se eliminarán los finales CR de este archivo y no volverán",
        lf_to_crlf: "Al cambiar de rama, los finales LF de este archivo se convertirán en CRLF",
      },
    },
    error: {
      bare_repository: "Los repositorios bare no pueden abrirse en el entorno de trabajo",
      crashed: "Git dejó de funcionar inesperadamente al ejecutar este comando; no se modificó nada",
      credential_rejected: "El remoto rechazó su inicio de sesión, o Git no pudo solicitar una credencial. Revise la credencial usada para este host.",
      credential_helper_failed: "Git no pudo ejecutar el asistente de credenciales, por lo que no se envió ninguna credencial. Revise la configuración credential.helper (git config --get-all credential.helper) y que el asistente pueda ejecutarse.",
      destination_occupied: "La carpeta de destino no está vacía, por lo que Git no escribirá en ella. Elija una carpeta vacía.",
      disk_full: "El disco que contiene este repositorio está lleno. Libere espacio y vuelva a intentarlo.",
      git_failed: "El comando de git falló",
      git_not_found: "No se encontró Git en el PATH. Instale Git o configure su ubicación.",
      git_version_unsupported: "Esta versión de Git es demasiado antigua, por lo que las funciones de línea de comandos están desactivadas. Actualice Git o apunte a un ejecutable más reciente.",
      git_unparsable_version: "No se pudo leer la versión de Git del ejecutable configurado.",
      host_key_unverified: "Git no se conectó porque SSH no pudo verificar la identidad de este servidor.",
      index_lock: "Otra operación de Git sigue usando este repositorio. Cierre el otro cliente de Git y vuelva a intentarlo.",
      internal: "Se produjo un error interno. Consulte el registro para más detalles.",
      invalid_oid: "Ese hash de commit no es un ID de objeto válido. Cópielo de nuevo desde el registro.",
      invalid_path: "Esta ruta no se puede abrir. Elija una carpeta que exista.",
      io: "Error en una operación de archivo",
      lfs_unavailable: "Git no pudo completar la operación porque Git LFS no está disponible",
      none: "El comando se completó sin errores",
      not_a_repository: "Esta carpeta no es un repositorio de Git. Abra la carpeta superior, o clone.",
      not_found: "Ese objeto de Git ya no existe. Actualice para ver el estado actual.",
      not_implemented: "El motor de Git configurado no admite esta operación.",
      open_failed: "No se pudo abrir el repositorio",
      object_corrupt: "Algunos objetos del repositorio en el disco están dañados y Git no pudo leerlos",
      operation_in_progress: "Aún hay un rebase, cherry-pick, revert o fusión en curso. Termínelo o abróquelo primero.",
      porcelain_unsupported: "Esta versión de Git no admite el formato de comando solicitado. Actualice Git.",
      repo_not_found: "Ese repositorio ya no está abierto aquí",
      read_lane_busy: "Esta aplicación aún está poniéndose al día con otras lecturas del repositorio. Vuelva a intentarlo en un momento.",
      write_lane_busy: "Todavía se están ejecutando otras operaciones del repositorio. Esta no se inició; vuelva a intentarlo.",
      source_not_a_repository: "Esa dirección no es un repositorio de Git. Revise la dirección o la ruta que escribió.",
      ssh_key_rejected: "El remoto rechazó la clave SSH que se le proporcionó. Revise qué clave usa para este host.",
      too_many_repositories: "Hay demasiados repositorios abiertos. Cierre uno antes de abrir otro.",
      transport_failed: "La conexión con el remoto terminó antes de que Git pudiera intercambiar datos",
      unsafe_ownership: "Git no abrirá este repositorio porque su carpeta pertenece a otra cuenta de usuario.",
      window_limit: "Hay demasiadas ventanas abiertas. Cierre una y vuelva a intentarlo; el límite es {{context}}.",
      window_open_failed: "No se pudo abrir una ventana nueva ({{context}}).",
      write_blocked: "Git no pudo escribir en el repositorio. Compruebe que su carpeta existe y permite escritura.",
    },
    fetch: {
      auth_failed: "La autenticación falló durante la extracción",
      cancelled: "La extracción se detuvo aquí; los remotos indicados abajo nunca se contactaron",
      complete: "Se extrajeron todos los remotos",
      failed: "La extracción falló",
      one_cancelled: "La extracción se detuvo antes de que el remoto terminara",
      one_complete: "La extracción se ha completado",
      partial: "Se extrajeron algunos remotos, pero estos fallaron:",
      unshallow_redundant: "Este repositorio ya tiene su historial completo, por lo que no queda historial que descargar en profundidad",
    },
    frame: {
      checksum: "Una respuesta llegó dañada durante la transmisión y se descartó. Inténtelo de nuevo.",
      count: "A una respuesta le faltaba una parte, por lo que no se usó. Inténtelo de nuevo.",
      expired: "Esta respuesta era demasiado grande para mantenerse abierta más tiempo. Inténtelo de nuevo.",
      not_a_frame: "Una respuesta llegó en un formato que esta versión no puede leer. Actualice la aplicación.",
      over_cap: "Una respuesta era más grande de lo que puede ser un solo mensaje. Inténtelo de nuevo.",
      truncated: "Una respuesta llegó recortada. Inténtelo de nuevo.",
      version: "Una respuesta usa un formato de mensaje más reciente del que entiende esta versión. Actualice la aplicación.",
    },
    gitop: {
      idle: "No hay ninguna operación en curso",
      merging: "Fusión en curso",
      rebasing: "Rebase en curso",
      cherry_picking: "Cherry-pick en curso",
      reverting: "Revert en curso",
      conflict_blocked: "Resuelva primero los conflictos restantes",
    },
    head: {
      detached: "No hay ninguna rama activada ahora mismo. Elija una rama para seguir trabajando.",
      failed: "No se pudo resolver HEAD",
    },
    history_order: {
      too_far: "Estos commits están más separados en el historial del límite de {{context}} commits por operación. Aplique unos pocos a la vez.",
      stale_selection: "{{context}} de los commits seleccionados ya no están en este historial. Actualice el registro y vuelva a elegir.",
    },
    hostkey: {
      alias_unresolved: "El nombre de host de esta dirección procede de su configuración SSH y no se pudo resolver; revise el alias en ~/.ssh/config",
      line_body: "Los datos de clave de esa entrada no se pueden leer como una clave",
      line_control: "Esa entrada contiene caracteres que no pueden aparecer en known_hosts",
      line_fields: "Esa entrada no tiene las partes que necesita una entrada de known_hosts",
      line_pattern: "La parte de host de esa entrada no puede usarse tal como está escrita",
      line_shape: "Esa entrada no es una línea de clave válida de known_hosts, por lo que no se escribió nada",
      line_type: "Esa entrada nombra un tipo de clave que este SSH no reconoce",
      no_home: "No se pudo encontrar su carpeta de usuario, por lo que no se pudo localizar known_hosts",
      not_ssh: "Este remoto ya no es una dirección SSH, por lo que no hay ninguna clave de host que confirmar",
      not_ssh_url: "Esta dirección no es una dirección SSH, por lo que no hay ninguna clave de host que confirmar",
      probe_failed: "No se pudo contactar con el host para leer la clave que está ofreciendo",
      tool_output: "Las herramientas de claves SSH devolvieron algo ilegible, por lo que no se pudo mostrar ninguna huella digital",
      tool_unavailable: "No se pudieron iniciar las herramientas de claves SSH que incluye git, por lo que no se pudo verificar la clave del host",
      write_failed: "No se pudo escribir la clave de host en known_hosts",
    },
    identity: {
      email_invalid: "Escriba una dirección de correo electrónico válida",
      missing: "Defina user.name y user.email antes de confirmar",
      name_required: "Escriba un nombre de autor",
    },
    ignore: {
      address: {
        unsupported: "Ese archivo no es un archivo de ignorados que esta aplicación pueda editar.",
      },
      exclude: "Añadir a .git/info/exclude",
      gitignore: "Añadir a .gitignore",
      not_untracked: "Solo se pueden ignorar archivos sin seguimiento",
      nothing_selected: "Seleccione al menos un archivo para ignorar",
      read: {
        too_large: "Este archivo de ignorados es demasiado grande para abrirlo aquí con fines de edición.",
      },
      save: {
        stale: "Este archivo de ignorados cambió en el disco desde que se abrió. Vuelva a cargarlo antes de guardar.",
        too_large: "Este archivo de ignorados es demasiado grande para guardarlo desde aquí.",
      },
    },
    image: {
      file_too_large: "El archivo en el disco es demasiado grande para leerlo aquí.",
      file_unreadable: "No se pudo leer el archivo en el disco.",
      malformed_header: "La cabecera de esta imagen declara dimensiones que no pueden ser reales, por lo que no se decodificó nada. Es posible que el archivo esté incompleto.",
      missing_side: "Este archivo no existe en ese lado de la comparación.",
      too_many_bytes: "Este archivo de imagen es demasiado grande para previsualizarlo aquí.",
      too_many_pixels: "Esta imagen tiene más píxeles de los que esta vista previa puede representar.",
      unsupported_format: "Este formato de imagen no tiene vista previa.",
    },
    index: {
      failed: "No se pudo leer ni guardar la lista del área de preparación. Consulte los detalles para conocer el motivo.",
    },
    init: {
      unavailable: "La inicialización de repositorios no está disponible en esta compilación",
    },
    job: {
      cancelled: "La operación se canceló",
      auto_fetch: "Extracción automática",
      clone: "Clonar",
      commit: "Commit",
      fetch: "Extraer",
      fetch_all: "Extraer todos los remotos",
      fetch_unshallow: "Descargando el historial que falta",
      fsck: "Comprobación del repositorio",
      op: "Operación de Git",
      pull: "Actualizar (pull)",
      update: "Actualizar proyecto",
      push: "Enviar",
      pushTag: "Enviar etiqueta",
      submodule_update: "Extrayendo el contenido de los submódulos",
      probe_host_key: "Comprobando la identidad del servidor",
      lfs_fetch: "Descargando objetos de LFS",
      lfs_pull: "Sustituyendo los punteros de LFS en sus archivos",
      lfs_push: "Subiendo objetos de LFS",
      deleteRemoteBranch: "Eliminar rama remota",
    },
    lfs: {
      unavailable: "Las funciones de Git LFS no están disponibles en esta ventana porque no se inició el componente que ejecuta Git LFS.",
      available: "Git LFS está disponible",
      binary_missing: "Git LFS no está instalado, por lo que los archivos grandes quedan como punteros.",
      version_too_old: "Esta versión de Git LFS es demasiado antigua para transferir objetos. Actualice Git LFS y vuelva a intentarlo.",
      version_unreadable: "No se pudo identificar esta versión de Git LFS, por lo que los archivos grandes quedan como punteros. Revise su instalación de Git LFS.",
      not_initialised: "Este repositorio no está configurado para Git LFS, por lo que sus objetos no se transfieren. Ejecute git lfs install para configurarlo.",
      state_unknown: "No se pudo leer la configuración de Git LFS de este repositorio, por lo que no se transfieren objetos. Los archivos quedan como punteros.",
      paths_unreadable: "No se pudo leer el contenido de algunos archivos seleccionados, por lo que no se transfirieron objetos. Actualice el estado, confirme su selección e inicie de nuevo la transferencia.",
      initialised: {
        yes: "Git LFS está configurado en este repositorio",
        no: "Git LFS no está configurado en este repositorio",
        unknown: "No se pudo leer el estado de configuración de Git LFS",
      },
      filters: {
        absent: "No hay ningún filtro de contenido de Git LFS configurado en este repositorio.",
        partial: "El filtro de contenido de Git LFS solo está configurado parcialmente, por lo que es imprevisible lo que este repositorio almacena de un archivo grande.",
        complete: "El filtro de contenido de Git LFS está configurado.",
      },
      hooks: {
        owned: "Los hooks de Git LFS ya están instalados aquí.",
        none: "No hay hooks instalados en este repositorio.",
        foreign: "Este repositorio tiene hooks que Git LFS no posee, por lo que configurarlo los sustituiría.",
      },
      hook_spawn_failed: "No se pudo iniciar el hook de activación de Git LFS.",
      remote_missing_object: "Al servidor le falta un objeto de Git LFS, por lo que no se puede descargar este archivo.",
      missing_local_object: "Falta un objeto de Git LFS en esta máquina, por lo que no se puede subir. Extraígalo primero.",
      transport: "Git LFS no pudo contactar con el servidor.",
      smudge_failed: "Git LFS no pudo sustituir el archivo por su contenido real, por lo que puede faltar en el árbol de trabajo.",
      unknown_failure: "La operación de Git LFS falló.",
      plan: {
        ready: "Los objetos están listos para transferirse",
        nothing_to_do: "Todo lo seleccionado ya está aquí",
        empty_scope: "No hay archivos seleccionados, por lo que no hay nada que transferir.",
        no_eligible_paths: "Ninguno de los archivos seleccionados se almacena con Git LFS.",
        unaddressable_scope: "Git LFS no puede seleccionar el archivo {{context}} por nombre porque su nombre contiene uno de estos caracteres ( , [ ? * ). Git LFS los interpreta como separador de lista o comodín, no como parte de un nombre de archivo. No se transfirió nada. Transferir todos los archivos funciona, pero incluye todo el contenido del repositorio.",
        push_oids_unresolved: "El objeto de Git LFS detrás de uno de los archivos seleccionados no se conoce localmente, por lo que solo una subida de todo el repositorio podría enviarlo. No se subió nada.",
        stale: "Los archivos con los que se planificó esta transferencia ya no coinciden con lo que informa el repositorio, por lo que no se transfirió nada. Actualice el estado del repositorio, confirme su selección e inicie de nuevo la transferencia.",
      },
      spawn: {
        no_dry_run: "Git LFS no ofrece una simulación para esta operación, por lo que no se ejecutó nada.",
        empty_oid_list: "La subida no nombró ningún objeto que enviar, por lo que no se subió nada.",
        missing_remote: "La subida no tenía ningún remoto al que enviar objetos, por lo que no se subió nada.",
      },
      push: {
        no_remote: "Este repositorio no tiene ningún remoto al que Git LFS pueda enviar objetos, por lo que no se subió nada. Añada primero un remoto.",
      },
      install: {
        failed: "No se pudo configurar Git LFS para este repositorio. Consulte los detalles para ver lo que informó.",
      },
      entry: {
        needs_transfer: "Debe transferirse",
        transfer_not_needed: "Objeto ya presente en esta máquina",
        content_present: "Contenido real ya presente en el árbol de trabajo",
        not_lfs_tracked: "No almacenado con Git LFS",
        malformed_pointer: "El archivo de puntero no es válido y se dejará intacto",
        missing_local_object: "Falta el objeto localmente: la subida fallaría",
      },
    },
    log: {
      commit_not_found: "El commit ya no es alcanzable",
      invalid_path: "El filtro de rutas no es una ruta válida del repositorio",
      invalid_regex: "El filtro no es una expresión regular válida",
      no_start: "Seleccione una rama o un commit desde el que empezar el registro",
    },
    longpaths: {
      blocked: "Una ruta es más larga de lo que permite Windows, por lo que Git no pudo procesarla. Active la compatibilidad con rutas largas y vuelva a intentarlo.",
      warning: "Git no pudo leer todas las rutas porque algunas son más largas de lo que permite Windows, por lo que esta lista puede estar incompleta. Active la compatibilidad con rutas largas.",
    },
    merge: {
      failed: "La fusión falló",
      stopped_on_conflict: "La fusión se detuvo en conflictos que hay que resolver",
    },
    merge_pick: {
      needs_choice: "Este commit es una fusión, por lo que tiene más de un padre. Elija contra qué padre conservar los cambios antes de aplicarlo.",
      not_a_merge: "Este commit tiene un solo padre, por lo que no hay línea principal que elegir. Ejecútelo de nuevo sin ninguna.",
      mainline_out_of_range: "La línea principal elegida no es uno de los padres de este commit. Es posible que la rama se haya fusionado otra vez; elija de nuevo.",
      mainline_not_positive: "La línea principal se cuenta desde 1, por lo que no puede ser cero ni negativa. Elija un padre de la lista.",
    },
    object: {
      invalid: "Ese nombre no se refiere a un objeto de Git válido. Vuelva a elegir la rama, la etiqueta o el commit.",
    },
    oplog: {
      io: "No se pudo escribir el historial de operaciones",
      parse: "El historial de operaciones está corrupto",
    },
    pathspec: {
      no_match: "Ningún archivo del repositorio coincide con esa ruta",
    },
    pull: {
      auth_failed: "La autenticación falló durante la actualización",
      blocked: {
        local_changes: "Sus cambios sin confirmar serían sobrescritos por la actualización",
        untracked: "Un archivo sin seguimiento aquí sería sobrescrito por la actualización",
      },
      conflicting_flags: "Estas opciones de actualización no se pueden combinar",
      failed: "La actualización falló",
      flags_not_applicable: "Estas opciones se aplican solo a actualizaciones por fusión",
      invalid_options: "Las opciones de actualización no son válidas",
      no_current_branch: "Un HEAD detached no tiene ninguna rama que actualizar",
    },
    push: {
      auth_failed: "La autenticación falló durante el envío",
      detached: "Un HEAD detached no se puede enviar",
      failed: "El envío falló",
      hook_declined: "El remoto rechazó el envío por una regla del lado del servidor sobre esta rama",
      no_destination: "Esta rama no tiene un repositorio remoto al que enviar. Añada primero un remoto.",
      no_head: "No hay ningún commit que enviar",
      remote_checked_out: "El repositorio al que envía tiene esta rama activada en su propia copia de trabajo, por lo que no aceptará la actualización. Envíe otra rama, o use un repositorio bare como remoto.",
      rejected: "El envío se rechazó porque el remoto tiene commits más recientes",
      shallow_rejected: "Esto es un clone superficial: parte de su historial nunca se descargó, y el remoto no aceptará commits construidos sobre la parte que falta.",
      unsupported_combo: "Estas opciones de envío no se pueden combinar",
    },
    rebase: {
      failed: "El rebase se detuvo antes de terminar. Resuélvalo o abróquelo y vuelva a intentarlo.",
      pause: {
        applying: "El rebase está aplicando sus parches de uno en uno.",
        awaiting: "El rebase está pausado en este commit, esperando continuar.",
        conflicts: "El rebase está pausado por conflictos.",
        editing: "El rebase está pausado para que pueda enmendar este commit.",
      },
      stopped_on_conflict: "El rebase se detuvo porque un commit encontró conflictos. Resuélvalos para continuar.",
      skip_drops_unrelated_work: "Omitir este commit descarta {{context}} de sus cambios sin confirmar que no son resoluciones de conflicto, y git muestra éxito mientras lo hace. Nada los recupera. Termine o guarde en el stash esos cambios primero, o use Omitir en el banner, que los nombra y pregunta antes.",
      abort_drops_unrelated_work: "Abortar este rebase descarta {{context}} de sus cambios sin confirmar que no son resoluciones de conflicto, y git muestra éxito mientras lo hace. Nada los recupera. Termine o guarde en el stash esos cambios primero, o use Abortar en el banner, que los nombra y pregunta antes.",
    },
    recovery: {
      applied: {
        longpaths: "La compatibilidad con rutas largas ahora está activada para este repositorio",
        trusted: "Git ahora confía en este repositorio",
      },
      clone_from_origin: "Clonar una copia nueva desde el remoto",
      fsck: {
        clean: "La comprobación del repositorio no encontró daños",
        corrupt: "Git no puede leer algunos objetos de este repositorio, por lo que su historial puede estar incompleto",
        unclassified: "La comprobación del repositorio terminó con una respuesta que este programa no puede interpretar",
        unreachable: "Algunos objetos ya no son alcanzables desde ninguna rama, lo cual es normal y no necesita reparación",
      },
      discard_untracked_and_retry: "Eliminar archivos sin seguimiento y reintentar",
      fetch_unshallow: "Descargar el historial que falta",
      install_lfs: "Instalar Git LFS",
      none: "No hay una corrección automática segura para este fallo",
      open_conflict_resolution: "Resolver conflictos",
      open_operation_status: "Abrir el estado de la operación",
      open_remote_setup: "Gestionar remotos",
      open_signing_settings: "Abrir los ajustes de firma",
      pull_then_retry: "Actualizar (pull) y volver a enviar",
      retry_same_command: "Intentarlo de nuevo",
      retry_with_auth: "Reintentar con credenciales nuevas",
      review_host_key: "Revisar la clave de host",
      run_fsck: "Comprobar el repositorio en busca de daños",
      set_config_and_retry: "Aplicar el ajuste sugerido y reintentar",
      set_identity: "Definir la identidad",
      stash_then_retry: "Guardar en el stash y reintentar",
      trust_repository: "Confiar en este repositorio",
    },
    ref: {
      locked: "Git no pudo actualizar una referencia porque un archivo de bloqueo lo impide. Cierre el otro proceso de Git y vuelva a intentarlo.",
    },
    refname: {
      at_brace: "Un nombre de referencia no puede contener «@{\"",
      component_lock: "Un componente de un nombre de referencia no puede empezar por «.lock\"",
      component_start_dot: "Un componente de un nombre de referencia no puede empezar por «.\"",
      consecutive_slashes: "Un nombre de referencia no puede contener barras consecutivas",
      control_or_space: "Un nombre de referencia no puede contener espacios ni caracteres de control",
      double_dot: "Un nombre de referencia no puede contener «..\"",
      empty: "Un nombre de referencia no puede estar vacío",
      forbidden_char: "El nombre contiene un carácter no permitido en las referencias",
      invalid: "Escriba un nombre de referencia de Git válido",
      leading_dash: "Un nombre de referencia no puede empezar por «-\"",
      leading_dot: "Un nombre de referencia no puede empezar por «.\"",
      lone_at: "Un nombre de referencia no puede ser solo «@\"",
      trailing_dot: "Un nombre de referencia no puede terminar en «.\"",
      trailing_slash: "Un nombre de referencia no puede terminar en «/\"",
    },
    remote: {
      empty_url: "Escriba una URL de remoto",
      invalid_name: "Escriba un nombre de remoto válido",
      invalid_url: "Escriba una URL o ruta de remoto válida",
      name: "Escriba un nombre de remoto",
      not_found: "No existe ningún remoto con ese nombre en este repositorio",
    },
    repair: {
      unavailable: "Este programa no puede comprobar ni reparar este repositorio porque sus operaciones de Git las proporciona un componente sin esas capacidades",
    },
    repo: {
      unborn: "El repositorio todavía no tiene commits",
      audit_unavailable: "Este programa no pudo comprobar si este repositorio tiene configuración de Git ejecutable, por lo que no ejecutó esta operación",
    },
    reset: {
      failed: "El reset no se completó. Actualice para ver el estado actual.",
      hard_drops_work: "Un reset duro aquí descarta {{context}} de sus cambios sin confirmar en archivos con seguimiento, y git informa de éxito mientras lo hace. Nada los recupera. Guarde en el stash o confirme esos cambios primero, o ejecute el reset desde la lista de commits o el reflog, que los nombra y pregunta antes.",
    },
    restore: {
      nothing_selected: "Seleccione al menos un archivo que tomar de este commit",
      missing_in_commit: "Este commit no contiene ese archivo",
      not_a_file: "Ese nombre es una carpeta o un submódulo en este commit, no un archivo con una sola versión que tomar",
      blocked_unmerged: "Este archivo todavía tiene un conflicto sin resolver. Restaurarlo descartaría su resolución.",
      blocked_untracked: "Un archivo aquí no está controlado por Git, por lo que restaurarlo lo sobrescribiría sin nada que pueda deshacerlo.",
      blocked_occupied_directory: "Un archivo ocupa el sitio donde debería haber una carpeta con ese nombre. Restaurarlo eliminaría ese archivo.",
      incomplete: "La restauración no se completó, y algunos de los archivos pueden ya haberse sustituido. Esto no se puede deshacer; actualice para ver el estado actual.",
    },
    revert: {
      no_file_changes: "Ese commit no cambia ninguno de los archivos seleccionados",
      no_commit_with_paths: "Un revert archivo por archivo siempre deja sus cambios preparados. Desactive la selección de archivos para revertir sin confirmar.",
      mainline_with_paths: "Un revert archivo por archivo siempre compara contra el primer padre del commit. Desactive la selección de archivos para elegir un padre distinto.",
      failed: "No se pudo revertir el commit",
      stopped_on_conflict: "El revert se detuvo porque un commit encontró conflictos. Resuélvalos para continuar.",
      rename: "Este archivo se renombró, por lo que las líneas que este Diff elimina pertenecen a su nombre antiguo y no se pueden devolver bloque de cambio a bloque de cambio. Edite usted mismo estas líneas.",
      gitlink: "Esta ruta es un submódulo, que registra un commit en lugar de líneas de archivo, por lo que no hay aquí bloques de cambio que revertir.",
      new_file: "Este archivo todavía no tiene una versión confirmada, por lo que ninguna de sus líneas vino de algún sitio al que revertir. Elimine editando las líneas que quiera quitar.",
      binary: "Este archivo es binario o demasiado grande para compararlo línea a línea, por lo que no hay aquí bloques de cambio que revertir.",
      worktree_missing: "Este archivo está eliminado en el disco, por lo que no hay aquí líneas que revertir. Revuelva el archivo para recuperarlo.",
      lossy_bytes: "Este archivo tiene finales de línea o bytes que una escritura línea a línea no puede restaurar exactamente, por lo que se dejó el bloque de cambio intacto. Revuelva el archivo completo —eso descarta también sus otros cambios— o edite usted mismo estas líneas.",
      whitespace_display_mismatch: "Ignorar los espacios en blanco oculta parte de los cambios de este archivo, por lo que los bloques de cambio de la pantalla no son los bloques que usaría esta escritura, y el archivo quedó intacto. Desactive ignorar los espacios en blanco y vuelva a seleccionar.",
      empty_selection: "No hay ningún bloque de cambio seleccionado. Seleccione primero las líneas que revertir.",
      stale_hunk: "Los bloques de cambio de este archivo ya no coinciden con los de la pantalla, por lo que no se revirtió nada. Actualice el Diff y vuelva a revertir.",
      stale_view: "El archivo cambió en el disco después de calcular este Diff. Actualice el Diff y vuelva a revertir.",
      changed_nothing: "Revertir este bloque de cambio dejaría el archivo exactamente como está ahora.",
    },
    revision: {
      unknown: "Git no pudo encontrar esa revisión o ruta en este repositorio",
    },
    reword: {
      failed: "No se pudo cambiar el mensaje del commit",
    },
    rollback: {
      conflicts_blocked: "Resuelva los conflictos antes de revolver",
      nothing_selected: "Seleccione al menos un archivo que revolver",
    },
    session: {
      path_not_changed: "El archivo no cambió en el disco",
    },
    settings: {
      future_schema: "El archivo de ajustes lo escribió una versión más nueva y no se puede leer",
      io: "No se pudo leer ni escribir el archivo de ajustes",
      parse: "El archivo de ajustes no es un JSON válido",
      context_range: "Ese tamaño de contexto está fuera del rango que permiten los ajustes de diff.",
      zoom_range: "Ese nivel de zoom está fuera del rango que permiten los ajustes de apariencia.",
      config_dir: "Ajustes y registro de operaciones",
      logs_dir: "Registros de la aplicación",
      cache_dir: "Caché",
      dir_unwritable: "No se pudo crear esta carpeta, por lo que no se puede abrir.",
      launch_failed: "No se pudo abrir el explorador de archivos",
      over_cap: "El archivo de ajustes es más grande de lo que lee esta versión ({{context}}). Su archivo no se ha modificado.",
    },
    stage: {
      failed: "No se pudo cambiar el conjunto preparado. No se preparó nada.",
    },
    staging: {
      threeway: {
        gitlink: "Esta ruta es un submódulo, que registra un commit en lugar de contenido de archivo. Lleve el submódulo completo al área de preparación.",
        binary: "Este archivo es binario, por lo que no tiene líneas que pasar de una versión a otra. Lleve el archivo completo al área de preparación.",
        oversized: "Este archivo es demasiado grande para mostrarlo versión por versión. Inspecciónelo en el visor de diffs o lleve el archivo completo al área de preparación.",
        no_head: "Este repositorio todavía no tiene commits, por lo que no hay una versión del repositorio con la que comparar. Lleve el archivo completo al área de preparación.",
        unmerged: "Este archivo todavía tiene conflictos que resolver, por lo que sus versiones no están decididas. Resuelva primero los conflictos.",
        too_large: "Estas versiones difieren en demasiadas líneas para alinearlas con fiabilidad, por lo que no se preparó nada. Lleve el archivo completo al área de preparación.",
        stale: "Este archivo cambió desde que se leyeron las versiones, por lo que las elecciones de la pantalla ya no coinciden con él. No se preparó nada: actualice la comparación y vuelva a elegir.",
      },
    },
    stash: {
      empty_scope: "Ninguno de los archivos seleccionados tiene cambios locales, por lo que no se guardaría nada en el stash",
      failed: "La operación de stash falló",
      in_progress: "Termine o aborte la fusión, rebase, cherry-pick o revert en curso antes de guardar en el stash",
      invalid_selector: "Escriba una entrada de stash como stash@{0}",
      keep_index_conflict: "«Conservar los cambios preparados» no se puede combinar con guardar en el stash archivos seleccionados",
      not_found: "La entrada de stash ya no existe",
      nothing_to_stash: "No hay cambios locales que guardar en el stash",
      rename_conflict: "Los archivos que bloqueaban el paso cambiaron antes de poder renombrarlos, por lo que no se renombró nada y la entrada de stash sigue en la lista",
      rename_failed: "No se pudieron renombrar los archivos, por lo que la entrada de stash no se aplicó. Puede que un programa tenga alguno abierto o que sea de solo lectura.",
      rename_no_room: "No se pudo renombrar ninguno de los archivos que bloqueaban el paso: todos los nombres disponibles ya están en uso. Elimine o renombre uno de ellos en su carpeta y vuelva a intentarlo.",
      restore_partial_file: "La entrada sigue en su lista de stash. Sus cambios en archivos con seguimiento se aplicaron, pero su archivo sin seguimiento no pudo restaurarse porque ese nombre ya está en uso en su carpeta. Para terminar, confirme o deshaga los cambios que acaban de aplicarse y aparte el archivo que bloquea el paso, y vuelva a aplicar la entrada: reintentarlo a secas fallará porque los cambios que acaban de aplicarse estorban también.",
      restore_partial_dir: "La entrada sigue en su lista de stash. Sus cambios en archivos con seguimiento se aplicaron, pero sus archivos sin seguimiento no pudieron restaurarse porque un archivo ocupa el sitio donde hay que crear una carpeta. Para terminar, confirme o deshaga los cambios que acaban de aplicarse y aparte ese archivo, y vuelva a aplicar la entrada: reintentarlo a secas fallará porque los cambios que acaban de aplicarse estorban también.",
      restore_partial_unnamed: "La entrada sigue en su lista de stash y parte de ella se aplicó, pero el resto no pudo restaurarse y git no dijo qué estorba. Revise los cambios que acaban de aplicarse, haga sitio a lo que la entrada todavía quiera escribir y vuelva a aplicarla.",
    },
    status: {
      failed: "No se pudo comprobar el árbol de trabajo en busca de cambios",
    },
    submodule: {
      parse_key_without_section: "El archivo .gitmodules tiene un ajuste antes de su primera sección [submodule]",
      parse_unterminated_section: "El archivo .gitmodules tiene una cabecera de sección sin «]» de cierre",
      parse_unterminated_quote: "El archivo .gitmodules tiene un valor entrecomillado sin comilla de cierre",
      parse_invalid_key: "El archivo .gitmodules tiene un valor sin nombre de ajuste antes del «=\"",
      parse_invalid_escape: "El archivo .gitmodules usa una secuencia de escape con barra invertida que la configuración de Git no permite",
      parse_missing_name: "Una sección [submodule] del archivo .gitmodules no tiene nombre",
      parse_missing_field: "Un submódulo del archivo .gitmodules no tiene path definido",
      parse_invalid_path: "Una ruta de submódulo del archivo .gitmodules no es una ruta dentro del repositorio",
      parse_duplicate_path: "Dos submódulos del archivo .gitmodules apuntan a la misma ruta",
      parse_record: "Git informó de un estado de submódulo que esta versión no puede leer",
      unconfigured: "Este submódulo no tiene entrada en el archivo .gitmodules, por lo que no hay URL de la que clonar. Añada la asignación o quite la carpeta registrada.",
      missing_url: "El archivo .gitmodules tiene una entrada para este submódulo sin ajuste url. Añada la URL y vuelva a intentarlo.",
      commit_missing: "El commit que este submódulo registra ya no existe en su remoto, por lo que no se puede extraer. Actualice el commit registrado en el repositorio padre.",
      transport_blocked: "Git se niega a clonar un submódulo desde una ruta de carpeta local. Sirva el repositorio hijo por http:// o ssh://, o clónelo usted.",
      path_not_found: "Ya no se registra ningún submódulo en esa ruta. Actualice la lista para ver el estado actual.",
      not_initialized: "Este submódulo no está inicializado, por lo que su contenido no se ha clonado. Inicialíceselo y vuelva a intentarlo.",
      already_registered: "Esa ruta ya contiene un submódulo, por lo que no se puede añadir dos veces. Elija otra ruta.",
      child_dirty: "Git se negó a mover este submódulo porque tiene cambios sin confirmar, y siguen ahí. Vuelva a actualizarlo con «Forzar» solo si lo que quiere es descartarlos.",
      child_untracked: "Git se negó a activar este submódulo porque un archivo sin seguimiento aquí sería sobrescrito, y ese archivo sigue en el disco. No está en ningún commit, por lo que «Forzar» lo eliminaría definitivamente: abra el submódulo y ocúpese de él primero.",
      child_blocked: "Esa carpeta ya tiene archivos, por lo que Git no clonaró el submódulo en ella. Git dejó esos archivos intactos; vacíe la carpeta o muévala y vuelva a intentarlo.",
      clone_failed: "El submódulo no pudo clonarse, por lo que no se extrajo su contenido. Los motivos están abajo: un repositorio renombrado, acceso que falta o falta de red. No se modificó nada más en este repositorio.",
      path_empty: "Escriba la ruta de la carpeta del submódulo dentro del repositorio.",
      path_option_like: "Una ruta de submódulo no puede empezar por guion. Elija un nombre de carpeta que no lo haga.",
      path_absolute: "Una ruta de submódulo es relativa a la raíz del repositorio. Quite la barra inicial o la letra de unidad.",
      unavailable: "Las acciones de submódulo necesitan la línea de comandos de Git, que esta compilación no tiene. La lista de arriba sigue reflejando el repositorio.",
      selection_empty: "Seleccione primero al menos un submódulo. Esta aplicación no ejecutará una actualización sobre todos los submódulos del repositorio con la selección vacía.",
      config_framing: "Git informó de su configuración de submódulos en un formato que esta versión no puede leer, por lo que los marcadores de desactualización no están disponibles. No se modificó ningún submódulo.",
    },
    sync: {
      update: {
        park_failed: "Los cambios locales no se pudieron aparcar, por lo que la actualización no empezó. No se extrajo, fusionó, rebasó ni eliminó nada.",
        protected_refused: "La actualización de restablecimiento al remoto se rechazó porque la rama de destino entrante está protegida. La actualización no se ejecutó, y los cambios ya aparcados siguen en la entrada de stash.",
        pull_failed: "La actualización se rechazó, y los cambios aparcados tampoco se pudieron devolver. Siguen en la entrada de stash; el repositorio quedó sin cambios.",
        prune_unavailable: "No se pudo preguntar a Git qué referencias de seguimiento remoto están obsoletas, por lo que la parte de ramas eliminadas de este informe puede estar incompleta.",
        skip_current: "La rama se conservó porque es la rama actualmente activada",
        skip_delete_failed: "Git se negó a eliminar la rama, por lo que se conservó; el rechazo informa de su propio motivo en los detalles",
        skip_protected: "La rama se conservó porque está en la lista de ramas protegidas",
        stash_kept: "Se actualizó, pero los cambios del stash no pudieron devolverse y siguen en la lista de stash",
      },
    },
    tag: {
      create_failed: "No se pudo crear la etiqueta",
      delete_failed: "No se pudo eliminar la etiqueta",
      exists: "Ya existe una etiqueta con este nombre",
      not_found: "La etiqueta ya no existe",
    },
    tools: {
      diff_tool: "Ajuste de herramienta de diff externa",
      external_editor: "Ajuste de editor externo",
      not_configured: "No hay ninguna herramienta externa configurada para esta acción",
      role_missing: "La herramienta externa pide un archivo que esta acción no tiene",
      staged_not_file: "Esta ruta no es un archivo normal, por lo que la herramienta externa no tiene contenido de archivo que abrir.",
      staged_oversized: "Este archivo es más grande de lo que lee esta aplicación ({{context}}), por lo que no se abrió la herramienta externa.",
      template_invalid: "La plantilla de comando de la herramienta no es utilizable",
      name_unsupported: "El nombre del programa de la herramienta no se puede iniciar de forma segura",
      merge_tool: "Ajuste de herramienta de fusión externa",
      launch: "No se pudo preparar la herramienta externa",
      launch_failed: "No se pudo iniciar el comando de la herramienta externa",
      terminal: "Ajuste de terminal externo",
    },
    undo: {
      no_commit: "Esta operación no tiene un commit al que volver",
      root_commit: "El commit inicial no se puede deshacer de esta forma",
    },
    unstage: {
      binary: "Este archivo es binario o demasiado grande para compararlo línea a línea. Saque el archivo completo del área de preparación.",
      conflicts_blocked: "Resuelva los conflictos antes de quitar líneas del área de preparación",
      gitlink: "Esta ruta es un submódulo, que no tiene líneas de archivo que sacar del área de preparación. Saque el submódulo completo.",
      new_file: "Este archivo es nuevo, por lo que todas sus líneas se añadieron juntas. Saque el archivo completo del área de preparación.",
      nothing_selected: "Seleccione al menos una línea modificada para sacarla del área de preparación",
      nothing_staged: "Este archivo ya no tiene nada preparado. Actualice la lista de cambios para ver el estado actual.",
      rename: "Este archivo se renombró, por lo que sus líneas no se pueden sacar del área de preparación de una en una. Saque el archivo completo.",
    },
    update: {
      busy: "Ya se está descargando una actualización. Espere a que termine o reinicie la aplicación para reintentarlo.",
      check: {
        signature: "La firma de la actualización no coincide con la versión que anunció, por lo que no se instaló",
        misconfigured: "Esta versión de la aplicación se publicó sin una dirección de actualización válida",
        endpoint_error: "La dirección de actualización con la que se publicó esta versión no se puede usar",
        network: "No se pudo contactar con el servidor de actualizaciones. Revise su conexión y vuelva a intentarlo.",
        target_missing: "El servidor de actualizaciones todavía no tiene una publicación para esta plataforma",
      },
      delivery: {
        system_package: "Esta copia de la aplicación la gestiona el gestor de paquetes de su sistema, por lo que las actualizaciones vienen de ahí",
        platform_unsupported: "Esta plataforma no tiene actualizador dentro de la aplicación, por lo que las versiones nuevas se instalan manualmente",
        not_provisioned: "Esta compilación de la aplicación no tiene su propio canal de actualización",
      },
      hold: {
        policy_disabled: "Las comprobaciones automáticas de actualizaciones están desactivadas en los ajustes",
        manual_only: "Las comprobaciones automáticas de actualizaciones están desactivadas, por lo que la aplicación solo comprueba cuando usted se lo pide",
        delivery_unavailable: "Esta copia de la aplicación no puede instalar una actualización por sí sola",
        throttled: "La aplicación ya preguntó por actualizaciones recientemente",
      },
      install: {
        network: "La actualización no pudo descargarse. Inténtelo de nuevo.",
        signature: "La actualización descargada no superó la comprobación de firma, por lo que no se instaló",
        pending: "Todavía no hay ninguna actualización descargada lista para instalarse",
        stale: "Esa versión ya no es la que se descargó. Vuelva a comprobar las actualizaciones.",
      },
      no_update: "El servidor de actualizaciones no tiene nada publicado para esta plataforma",
      suppressed: {
        unparsable: "El número de versión publicado no se pudo entender",
        not_newer: "Ya está en esta versión o en una más reciente",
        prerelease_on_stable: "Hay una versión preliminar disponible, y el canal estable no recibe versiones preliminares",
        skipped: "Elegió omitir esta versión",
      },
      unavailable: "Esta compilación de la aplicación no puede comprobar actualizaciones",
    },
    upstream: {
      invalid: "Use <remote>/<branch> de un remoto configurado",
    },
    watcher: {
      disabled: "La detección automática de cambios no está disponible, por lo que los archivos solo se comprueban al actualizar",
      overflow: "Algunas notificaciones de archivos se omitieron, por lo que la lista de cambios puede ir un momento por detrás",
      parked: "Este repositorio está aparcado mientras trabaja en otro, por lo que su lista de cambios no se actualiza",
      polling: "La detección automática de cambios está limitada, por lo que los archivos se comprueban con un temporizador",
    },
    worktree: {
      already_locked: "Este árbol de trabajo ya está bloqueado",
      already_registered: "Esta rama está activada en otro árbol de trabajo",
      branch_exists: "Ya existe una rama con ese nombre",
      branch_in_use: "Esa rama está activada en otro árbol de trabajo",
      branch_name_required: "Escriba un nombre para la rama nueva",
      detach_conflict: "Un árbol de trabajo detached no puede además crear una rama nueva",
      dirty: "Este árbol de trabajo tiene archivos sin confirmar o sin seguimiento; no se eliminó nada",
      failed: "Git no pudo completar la operación de árbol de trabajo",
      is_main: "Esta es la copia de trabajo principal y no se puede eliminar desde aquí",
      locked: "Este árbol de trabajo está bloqueado; desbloquéelo antes de eliminarlo",
      not_a_worktree: "Esta ruta no es un árbol de trabajo registrado",
      not_locked: "Este árbol de trabajo no está bloqueado",
      origin_required: "Elija el commit o la rama que activar",
      path_empty: "Escriba una ubicación para el árbol de trabajo",
      path_exists: "Ya existe un archivo o carpeta en esa ubicación",
      path_in_git_dir: "No se puede crear un árbol de trabajo dentro de la carpeta .git",
      path_invalid: "La ubicación contiene caracteres que no se pueden usar en una ruta",
      path_leading_dash: "La ubicación no puede empezar por «-\"",
      path_rejected: "Git rechazó esa ubicación",
      request_invalid: "Elija una rama existente o un nombre de rama nueva, no ambas",
      unavailable: "La gestión de árboles de trabajo necesita el carril de git de línea de comandos",
    },
  },
  'ru-RU': {
    blame: {
      failed: "Не удалось загрузить blame для этого файла",
    },
    blob: {
      too_large: "Сохранённая версия этого файла слишком велика, чтобы открыть её здесь.",
    },
    branch: {
      checked_out: "Эта ветка уже извлечена",
      create_failed: "Не удалось создать ветку",
      delete_failed: "Не удалось удалить ветку",
      exists: "Ветка с таким именем уже существует",
      lookup_failed: "Не удалось прочитать ветку из репозитория",
      not_found: "Ветка больше не существует",
      not_merged: "Ветка не полностью слита; для удаления используйте принудительное удаление",
      protected: "Эта операция заблокирована, потому что ветка защищена. См. \"Protected branches\" в настройках; переопределение для репозитория заменяет глобальный список, а \"show details\" указывает, какой список и какое правило применились.",
      rename_failed: "Не удалось переименовать ветку",
    },
    checkout: {
      block: {
        local_changes: "У этого файла есть локальные изменения, которые целевая ветка перезапишет",
        staged_removal: "Удаление, добавленное вами здесь в индекс, будет перезаписано целевой веткой",
        untracked: "Неотслеживаемый файл здесь был бы перезаписан целевой веткой",
      },
      discard_failed: "Не удалось отменить локальные изменения, поэтому переключение ветки не выполнено",
      failed: "Не удалось переключить рабочее дерево. Ничего не изменено.",
      no_head: "В репозитории нет коммита, с которого можно выполнить переключение",
      rename_no_room: "Ни один из мешающих файлов не удалось переименовать: все доступные имена уже заняты, поэтому переключение ветки не выполнено. Удалите или переименуйте один из них в своей папке, затем повторите попытку.",
      stash_failed: "Не удалось поместить локальные изменения в stash, поэтому переключение ветки не выполнено",
      stash_kept: "Переключение выполнено, но изменения в stash конфликтуют и всё ещё находятся в списке stash",
      unstage_failed: "Не удалось убрать отсюда удаление из индекса, поэтому переключение ветки не выполнено",
    },
    cherry_pick: {
      failed: "Не удалось выполнить cherry-pick коммита",
    },
    clipboard: {
      read_failed: "Не удалось прочитать буфер обмена",
      text_unavailable: "В буфере обмена больше нет текста для вставки",
      too_large: "Текст в буфере обмена слишком велик для вставки здесь. Скопируйте меньший фрагмент и повторите попытку.",
    },
    clone: {
      auth_failed: "Проверка подлинности не пройдена. Проверьте учётные данные и URL удалённого репозитория.",
      failed: "Клонирование не удалось",
      network_failed: "Не удалось связаться с удалённым репозиторием. Проверьте сеть и URL.",
      unavailable: "Клонирование недоступно в этой сборке",
    },
    commit: {
      amend_no_head: "Нет коммита, который можно исправить (amend)",
      amend_no_message: "Коммит после amend остался бы с пустым сообщением",
      conflicts_blocked: "Разрешите конфликты перед созданием коммита",
      empty_message: "Введите сообщение коммита",
      failed: "Не удалось создать коммит",
      gpg_failed: "Не удалось подписать коммит с помощью GPG. Проверьте, настроен ли инструмент подписи.",
      hook_failed: "Git hook отклонил коммит",
      hook_timeout: "Git hook выполнялся слишком долго и был остановлен, поэтому этот коммит не создан. Исправьте hook или отключите \"Run Git hooks\" для этого коммита.",
      nothing_selected: "Выберите хотя бы один файл для коммита",
      nothing_to_commit: "Нет изменений для коммита. Сначала добавьте в индекс изменения, которые нужно включить.",
    },
    compare: {
      unknown_revision: "Не удалось разрешить ревизию",
    },
    config: {
      failed: "Не удалось прочитать конфигурацию репозитория",
      repair_refused: "Эта программа не будет записывать этот параметр Git, потому что не может убедиться, что изменение безопасно",
    },
    conflict: {
      malformed: "Маркеры конфликта в этом файле имеют неверную форму",
      unmerged_files: "Некоторые файлы всё ещё не слиты; сначала разрешите конфликты",
      removal_blocked: "Конфликт этого файла касается его содержимого, поэтому удаление файла не является решением. Откройте файл и выберите, какую версию сохранить.",
      removal_nothing_selected: "Выберите хотя бы один конфликтующий файл для удаления",
      removal_not_unmerged: "Этот файл больше не в конфликте, поэтому ничего не удалено. Обновите, чтобы увидеть его текущее состояние.",
      mark_resolved_side_kept: "Этот файл был удалён на одной стороне и изменён на другой, поэтому \"mark resolved\" молча сохранил бы ту версию, которая находится на диске. Вместо этого выберите сторону или удалите файл.",
      save_resolution_not_unmerged: "Этот файл больше не в конфликте, поэтому в него ничего не записано. Обновите, чтобы увидеть его текущее состояние.",
      unterminated: "Блок конфликта не закрыт",
    },
    console: {
      invalid: "Введите git-команду, начинающуюся с \"git\" и подкоманды",
    },
    credential: {
      applied: "Учётные данные хранятся в памяти только для этого сеанса и исчезнут при закрытии вкладки",
      config_unreadable: "Не удалось прочитать конфигурацию помощников по учётным данным Git, поэтому неизвестно, в какую цепочку помощников сохранять учётные данные",
      erase_done: "Ни один помощник по учётным данным больше не хранит учётные данные для этого хоста",
      erase_incomplete: "Помощник по учётным данным всё ещё хранит учётные данные для этого хоста, поэтому следующая отправка может использовать их",
      erase_unverified: "Git принял удаление, но подтвердить, что ни один помощник больше не хранит учётные данные, не удалось",
      helper_failed: "Помощник по учётным данным завершился с ошибкой",
      incomplete: "Введите и имя пользователя, и пароль или токен",
      not_stored: "Git принял учётные данные, но ни один помощник по учётным данным их не сохранил",
      protocol_unsupported: "Только удалённые репозитории http и https могут использовать введённые здесь учётные данные",
      stored: "Помощник по учётным данным сохранил учётные данные для этого хоста",
      unavailable: "Хранение учётных данных недоступно для этого репозитория",
    },
    diff: {
      failed: "Не удалось сравнить изменения",
      not_changed: "У этого файла нет изменений для показа",
    },
    drop: {
      no_paths_selected: "Выберите хотя бы один файл для удаления из этого коммита.",
      unborn: "В этом репозитории ещё нет коммитов, поэтому удалять нечего",
      not_in_history: "Этого коммита больше нет в текущей истории. Обновите журнал и повторите попытку.",
      only_commit: "Это единственный коммит репозитория, и его удаление оставит пустой репозиторий. Вместо этого удалите репозиторий.",
      merge_in_history: "Между этим коммитом и вершиной истории находится слияние, и удаление этого коммита разрушило бы это слияние. Вместо этого сделайте revert коммита.",
      index_dirty: "Создайте коммит для изменений в индексе или поместите их в stash перед переписыванием истории.",
      worktree_dirty: "Создайте коммит или поместите ваши изменения в stash перед переписыванием истории.",
      conflicts: "Слияние всё ещё выполняется с неразрешёнными конфликтами. Разрешите их или прервите его перед переписыванием истории.",
      failed: "Не удалось удалить коммит",
      partial_failed: "Не удалось удалить изменения из этого коммита. Ваша история и файлы остались без изменений.",
    },
    edit: {
      refuse: {
        binary: "Этот файл содержит байты, не являющиеся текстом, поэтому локальный редактор не смог бы сохранить их без изменений.",
        encoding: "Этот файл не является текстом UTF-8, поэтому локальный редактор не смог бы сохранить его без изменений.",
        large: "Этот файл больше, чем встроенный редактор готов открывать.",
        lone_break: "Текст содержит перевод строки из одного символа возврата каретки, который git не считает строкой. Выберите стиль переводов строк для сохранения.",
        lone_cr: "Этот файл завершает строки одиночным символом возврата каретки, который git не считает переводом строки.",
        not_file: "Этот путь не является обычным файлом, поэтому здесь нет содержимого для редактирования.",
        nothing_to_write: "Записывать нечего: пустой файл не может также заканчиваться переводом строки.",
        stale: "Этот файл изменился на диске после открытия, поэтому ничего не было перезаписано. Перезагрузите его, чтобы продолжить редактирование.",
      },
      save: {
        not_file: "Этот путь перестал быть обычным файлом, поэтому файл не сохранён.",
        stale: "Этот файл изменился на диске во время сохранения, поэтому ничего не было перезаписано.",
        too_large: "Отредактированный файл больше, чем это приложение готово записывать из редактора.",
        unexpected_body: "Сохранённое содержимое не удалось прочитать обратно как текст, поэтому его параметры неизвестны.",
      },
    },
    eol: {
      action: {
        commit_as_is: "Закоммитить как есть",
        fix_and_commit: "Исправить и закоммитить",
      },
      autocrlf: {
        false: "Выключено",
        input: "Хранить LF, файлы оставлять как есть",
        true: "Хранить LF, при извлечении — CRLF",
        unset: "Не настроено",
      },
      config_unusable: "У этого репозитория есть настройка переводов строк, которую Git не может прочитать, поэтому перед коммитом ничего не удалось проверить.",
      config_unreachable: "Не удалось выполнить исправление переводов строк.",
      nothing_selected: "Не выбрано ни одного файла для проверки.",
      write_failed: "Не удалось записать исправление переводов строк в некоторые файлы.",
      platform: {
        unix: "LF (конвенция Unix)",
        windows: "CRLF (конвенция Windows)",
      },
      profile: {
        crlf: "CRLF",
        empty: "Нет",
        lf: "LF",
        lone_cr: "Одиночный CR",
        mixed: "Смешанные",
      },
      refuse: {
        crlf_would_be_replaced_by_lf: "CRLF в этом файле был бы заменён на LF",
        lf_would_be_replaced_by_crlf: "LF в этом файле был бы заменён на CRLF",
      },
      safecrlf: {
        false: "Выключено",
        true: "Отказывать в необратимых преобразованиях",
        warn: "Предупреждать, но всё равно преобразовывать",
      },
      target: {
        crlf: "CRLF",
        lf: "LF",
        platform: "Системный по умолчанию",
      },
      unreadable: {
        attributes: "Git не сообщил правила переводов строк для этого файла, поэтому он не был проверен.",
        io: "Не удалось открыть этот файл, поэтому он не был проверен.",
        missing: "Этого файла нет на диске, поэтому он не был проверен.",
        too_large: "Этот файл больше, чем читает проверка перед коммитом, поэтому он не был проверен.",
      },
      warning: {
        crlf_to_lf: "При коммите символы CR в этом файле будут удалены и не вернутся",
        lf_to_crlf: "При извлечении LF в этом файле станут CRLF",
      },
    },
    error: {
      bare_repository: "Голые (bare) репозитории нельзя открывать в рабочей области",
      crashed: "Git внезапно завершился при выполнении этой команды; ничего не изменено",
      credential_rejected: "Удалённый сервер отклонил ваш вход, или Git не смог запросить учётные данные. Проверьте учётные данные, используемые для этого хоста.",
      credential_helper_failed: "Git не смог запустить помощник по учётным данным, поэтому учётные данные не были отправлены. Проверьте параметр credential.helper (git config --get-all credential.helper) и то, что помощник может выполняться.",
      destination_occupied: "Целевая папка не пуста, поэтому Git не будет в неё записывать. Выберите пустую папку.",
      disk_full: "Диск, на котором находится этот репозиторий, заполнен. Освободите место и повторите попытку.",
      git_failed: "Команда git завершилась с ошибкой",
      git_not_found: "Git не найден в PATH. Установите Git или укажите его расположение.",
      git_version_unsupported: "Эта версия Git слишком стара, поэтому возможности командной строки отключены. Обновите Git или укажите более новый исполняемый файл.",
      git_unparsable_version: "Не удалось определить версию Git из настроенного исполняемого файла.",
      host_key_unverified: "Git не подключился, потому что SSH не смог проверить подлинность этого сервера.",
      index_lock: "Другая операция Git всё ещё использует этот репозиторий. Закройте другой клиент Git и повторите попытку.",
      internal: "Произошла внутренняя ошибка. Подробности — в журнале.",
      invalid_oid: "Этот хеш коммита не является допустимым идентификатором объекта. Скопируйте его заново из журнала.",
      invalid_path: "Этот путь нельзя открыть. Выберите существующую папку.",
      io: "Файловая операция завершилась с ошибкой",
      lfs_unavailable: "Git не смог завершить операцию, потому что Git LFS недоступен",
      none: "Команда завершилась без ошибки",
      not_a_repository: "Эта папка не является репозиторием Git. Откройте папку выше или выполните клонирование.",
      not_found: "Этого объекта Git больше не существует. Обновите, чтобы увидеть текущее состояние.",
      not_implemented: "Настроенный движок Git не поддерживает эту операцию.",
      open_failed: "Не удалось открыть репозиторий",
      object_corrupt: "Некоторые объекты репозитория на диске повреждены, и Git не может их прочитать",
      operation_in_progress: "Перебаза, cherry-pick, revert или слияние всё ещё выполняется. Сначала завершите или прервите это.",
      porcelain_unsupported: "Эта версия Git не поддерживает запрошенный формат команды. Обновите Git.",
      repo_not_found: "Этот репозиторий больше не открыт здесь",
      read_lane_busy: "Это приложение ещё обрабатывает другие чтения репозитория. Повторите попытку через мгновение.",
      write_lane_busy: "Другие операции с репозиторием ещё выполняются. Эта операция не началась; повторите попытку.",
      source_not_a_repository: "Этот адрес не является репозиторием Git. Проверьте адрес или введённый путь.",
      ssh_key_rejected: "Удалённый сервер отклонил предоставленный SSH-ключ. Проверьте, какой ключ вы используете для этого хоста.",
      too_many_repositories: "Слишком много открытых репозиториев. Закройте один, прежде чем открывать другой.",
      transport_failed: "Соединение с удалённым репозиторием прервалось до того, как Git успел обменяться данными",
      unsafe_ownership: "Git не откроет этот репозиторий, потому что его папка принадлежит другой учётной записи пользователя.",
      window_limit: "Слишком много открытых окон. Закройте одно и повторите попытку; ограничение — {{context}}.",
      window_open_failed: "Не удалось открыть новое окно ({{context}}).",
      write_blocked: "Git не смог выполнить запись в репозиторий. Проверьте, что его папка существует и доступна для записи.",
    },
    fetch: {
      auth_failed: "Проверка подлинности не пройдена при получении",
      cancelled: "Получение остановлено здесь; перечисленные ниже удалённые репозитории не были опрошены",
      complete: "Получение выполнено со всех удалённых репозиториев",
      failed: "Получение не удалось",
      one_cancelled: "Получение остановилось до завершения работы с удалённым репозиторием",
      one_complete: "Получение завершено",
      partial: "Получение выполнено не со всех удалённых репозиториев; эти завершились ошибкой:",
      unshallow_redundant: "У этого репозитория уже есть полная история, поэтому углублять получение нечего",
    },
    frame: {
      checksum: "Ответ пришёл повреждённым при передаче и был отброшен. Повторите попытку.",
      count: "В ответе не хватало части данных, поэтому он не был использован. Повторите попытку.",
      expired: "Этот ответ был слишком велик, чтобы держать его открытым дольше. Повторите попытку.",
      not_a_frame: "Ответ пришёл в форме, которую эта версия не умеет читать. Обновите приложение.",
      over_cap: "Ответ был больше, чем может занимать одно сообщение. Повторите попытку.",
      truncated: "Ответ пришёл обрезанным. Повторите попытку.",
      version: "Ответ использует более новый формат сообщений, чем понимает эта версия. Обновите приложение.",
    },
    gitop: {
      idle: "Нет выполняющихся операций",
      merging: "Выполняется слияние",
      rebasing: "Выполняется перебаза",
      cherry_picking: "Выполняется cherry-pick",
      reverting: "Выполняется revert",
      conflict_blocked: "Сначала разрешите оставшиеся конфликты",
    },
    head: {
      detached: "Сейчас ни одна ветка не извлечена. Выберите ветку, чтобы продолжить работу.",
      failed: "Не удалось разрешить HEAD",
    },
    history_order: {
      too_far: "Эти коммиты разделены в истории сильнее, чем допускает лимит в {{context}} коммитов на одну операцию. Применяйте их по несколько за раз.",
      stale_selection: "{{context}} из выбранных коммитов больше нет в этой истории. Обновите журнал и выберите заново.",
    },
    hostkey: {
      alias_unresolved: "Имя хоста в этом адресе взято из вашей конфигурации SSH и не было разрешено; проверьте псевдоним в ~/.ssh/config",
      line_body: "Данные ключа в этой записи не читаются как ключ",
      line_control: "Эта запись содержит символы, которых не может быть в known_hosts",
      line_fields: "В этой записи нет частей, необходимых записи known_hosts",
      line_pattern: "Хостовая часть этой записи не может быть использована в текущем виде",
      line_shape: "Эта запись не является допустимой строкой ключа known_hosts, поэтому ничего не записано",
      line_type: "Эта запись указывает тип ключа, который этот SSH не распознаёт",
      no_home: "Не удалось найти папку пользователя, поэтому не удалось найти known_hosts",
      not_ssh: "Этот удалённый репозиторий больше не имеет адреса SSH, поэтому подтверждать ключ хоста не нужно",
      not_ssh_url: "Этот адрес не является адресом SSH, поэтому подтверждать ключ хоста не нужно",
      probe_failed: "Не удалось связаться с хостом, чтобы прочитать предлагаемый им ключ",
      tool_output: "Инструменты ключей SSH вернули нечитаемый вывод, поэтому отпечаток показать не удалось",
      tool_unavailable: "Инструменты ключей SSH, входящие в состав git, не удалось запустить, поэтому ключ хоста не удалось проверить",
      write_failed: "Не удалось записать ключ хоста в known_hosts",
    },
    identity: {
      email_invalid: "Введите допустимый адрес электронной почты",
      missing: "Задайте user.name и user.email перед коммитом",
      name_required: "Введите имя автора",
    },
    ignore: {
      address: {
        unsupported: "Этот файл не является файлом игнорирования, который это приложение умеет редактировать.",
      },
      exclude: "Добавить в .git/info/exclude",
      gitignore: "Добавить в .gitignore",
      not_untracked: "Игнорировать можно только неотслеживаемые файлы",
      nothing_selected: "Выберите хотя бы один файл для игнорирования",
      read: {
        too_large: "Этот файл игнорирования слишком велик, чтобы открыть его здесь для редактирования.",
      },
      save: {
        stale: "Этот файл игнорирования изменился на диске с момента открытия. Перезагрузите его перед сохранением.",
        too_large: "Этот файл игнорирования слишком велик, чтобы сохранять его отсюда.",
      },
    },
    image: {
      file_too_large: "Файл на диске слишком велик для чтения здесь.",
      file_unreadable: "Не удалось прочитать файл на диске.",
      malformed_header: "Заголовок этого изображения заявляет размеры, которых не может быть, поэтому ничего не было декодировано. Возможно, файл неполон.",
      missing_side: "Этого файла не существует на той стороне сравнения.",
      too_many_bytes: "Этот файл изображения слишком велик для предпросмотра здесь.",
      too_many_pixels: "В этом изображении больше пикселей, чем способен отобразить предпросмотр.",
      unsupported_format: "Для этого формата изображений нет предпросмотра.",
    },
    index: {
      failed: "Не удалось прочитать или сохранить содержимое индекса. Проверьте подробности, чтобы узнать причину.",
    },
    init: {
      unavailable: "Инициализация репозитория недоступна в этой сборке",
    },
    job: {
      cancelled: "Операция отменена",
      auto_fetch: "Автополучение",
      clone: "Клонирование",
      commit: "Коммит",
      fetch: "Получение (fetch)",
      fetch_all: "Получение со всех удалённых репозиториев",
      fetch_unshallow: "Загрузка отсутствующей истории",
      fsck: "Проверка репозитория",
      op: "Операция Git",
      pull: "Обновление (pull)",
      update: "Обновить проект",
      push: "Отправка (push)",
      pushTag: "Отправка тега",
      submodule_update: "Получение содержимого подмодулей",
      probe_host_key: "Проверка подлинности сервера",
      lfs_fetch: "Загрузка объектов LFS",
      lfs_pull: "Замена указателей LFS в файлах",
      lfs_push: "Выгрузка объектов LFS",
      deleteRemoteBranch: "Удаление удалённой ветки",
    },
    lfs: {
      unavailable: "Возможности Git LFS недоступны в этом окне, потому что компонент, запускающий Git LFS, не был запущен.",
      available: "Git LFS доступен",
      binary_missing: "Git LFS не установлен, поэтому большие файлы остаются указателями.",
      version_too_old: "Эта версия Git LFS слишком стара для передачи объектов. Обновите Git LFS и повторите попытку.",
      version_unreadable: "Не удалось определить эту версию Git LFS, поэтому большие файлы остаются указателями. Проверьте установку Git LFS.",
      not_initialised: "Этот репозиторий не настроен для Git LFS, поэтому его объекты не передаются. Выполните git lfs install для настройки.",
      state_unknown: "Не удалось прочитать настройку Git LFS этого репозитория, поэтому объекты не передаются. Файлы остаются указателями.",
      paths_unreadable: "Не удалось прочитать содержимое некоторых выбранных файлов, поэтому ни один объект не был передан. Обновите состояние, подтвердите выбор и начните передачу заново.",
      initialised: {
        yes: "Git LFS настроен в этом репозитории",
        no: "Git LFS не настроен в этом репозитории",
        unknown: "Не удалось прочитать состояние настройки Git LFS",
      },
      filters: {
        absent: "Фильтр содержимого Git LFS в этом репозитории не настроен.",
        partial: "Фильтр содержимого Git LFS настроен лишь частично, поэтому непредсказуемо, что этот репозиторий сохранит для большого файла.",
        complete: "Фильтр содержимого Git LFS настроен.",
      },
      hooks: {
        owned: "Hooks Git LFS уже установлены здесь.",
        none: "В этом репозитории не установлено ни одного hook.",
        foreign: "В этом репозитории есть hooks, которые не принадлежат Git LFS, поэтому его настройка заменит их.",
      },
      hook_spawn_failed: "Не удалось запустить checkout-hook Git LFS.",
      remote_missing_object: "На сервере отсутствует объект Git LFS, поэтому этот файл нельзя скачать.",
      missing_local_object: "На этой машине отсутствует объект Git LFS, поэтому его нельзя выгрузить. Сначала получите его.",
      transport: "Git LFS не смог связаться с сервером.",
      smudge_failed: "Git LFS не смог заменить файл его реальным содержимым, поэтому настоящее содержимое может отсутствовать в рабочем дереве.",
      unknown_failure: "Операция Git LFS завершилась ошибкой.",
      plan: {
        ready: "Объекты готовы к передаче",
        nothing_to_do: "Всё из этого выбора уже здесь",
        empty_scope: "Файлы не выбраны, поэтому передавать нечего.",
        no_eligible_paths: "Ни один из выбранных файлов не хранится через Git LFS.",
        unaddressable_scope: "Git LFS не может выбрать файл {{context}} по имени, потому что его имя содержит один из этих символов ( , [ ? * ). Git LFS воспринимает их как разделитель списка или подстановку, а не как часть имени файла. Ничего не передано. Передача всех файлов работает, но передаст всё содержимое репозитория.",
        push_oids_unresolved: "Объект Git LFS за одним из выбранных файлов локально неизвестен, поэтому его смогла бы отправить только передача всего репозитория. Ничего не выгружено.",
        stale: "Файлы, из которых планировалась эта передача, больше не совпадают с тем, что сообщает репозиторий, поэтому ничего не передано. Обновите состояние репозитория, подтвердите выбор и начните передачу заново.",
      },
      spawn: {
        no_dry_run: "У Git LFS нет предпросмотра для этой операции, поэтому ничего не выполнялось.",
        empty_oid_list: "Передача не указала объектов для отправки, поэтому ничего не выгружено.",
        missing_remote: "Передаче не указан удалённый репозиторий для отправки объектов, поэтому ничего не выгружено.",
      },
      push: {
        no_remote: "У этого репозитория нет удалённого репозитория, в который Git LFS мог бы отправить объекты, поэтому ничего не выгружено. Сначала добавьте удалённый репозиторий.",
      },
      install: {
        failed: "Не удалось настроить Git LFS для этого репозитория. Подробности — в том, что он сообщил.",
      },
      entry: {
        needs_transfer: "Требуется передача",
        transfer_not_needed: "Объект уже на этой машине",
        content_present: "Реальное содержимое уже в рабочем дереве",
        not_lfs_tracked: "Не хранится через Git LFS",
        malformed_pointer: "Файл-указатель повреждён и останется без изменений",
        missing_local_object: "Объект отсутствует локально — выгрузка завершится ошибкой",
      },
    },
    log: {
      commit_not_found: "Коммит больше недостижим",
      invalid_path: "Фильтр по пути не является допустимым путём в репозитории",
      invalid_regex: "Фильтр не является допустимым регулярным выражением",
      no_start: "Выберите ветку или коммит, от которого вести журнал",
    },
    longpaths: {
      blocked: "Путь длиннее, чем допускает Windows, поэтому Git не смог его обработать. Включите поддержку длинных путей и повторите попытку.",
      warning: "Git не смог прочитать все пути, потому что некоторые длиннее, чем допускает Windows, поэтому этот список может быть неполным. Включите поддержку длинных путей.",
    },
    merge: {
      failed: "Слияние не удалось",
      stopped_on_conflict: "Слияние остановилось на конфликтах, требующих разрешения",
    },
    merge_pick: {
      needs_choice: "Этот коммит является слиянием, поэтому у него более одного родителя. Выберите, относительно какого родителя сохранить изменения, перед его применением.",
      not_a_merge: "У этого коммита один родитель, поэтому основную ветку выбирать не нужно. Запустите снова без неё.",
      mainline_out_of_range: "Выбранная основная линия не является родителем этого коммита. Возможно, ветку слили снова; выберите заново.",
      mainline_not_positive: "Основная линия считается от 1, поэтому не может быть нулевой или отрицательной. Выберите родителя из списка.",
    },
    object: {
      invalid: "Это имя не ссылается на допустимый объект Git. Выберите ветку, тег или коммит заново.",
    },
    oplog: {
      io: "Не удалось записать историю операций",
      parse: "История операций повреждена",
    },
    pathspec: {
      no_match: "Ни один файл в репозитории не совпадает с этим путём",
    },
    pull: {
      auth_failed: "Проверка подлинности не пройдена при обновлении",
      blocked: {
        local_changes: "Ваши незакоммиченные изменения будут перезаписаны обновлением",
        untracked: "Неотслеживаемый файл здесь был бы перезаписан обновлением",
      },
      conflicting_flags: "Эти параметры обновления нельзя объединять",
      failed: "Обновление не удалось",
      flags_not_applicable: "Эти параметры применимы только к обновлению слиянием",
      invalid_options: "Параметры обновления недействительны",
      no_current_branch: "У detached HEAD нет ветки для обновления",
    },
    push: {
      auth_failed: "Проверка подлинности не пройдена при отправке",
      detached: "Detached HEAD нельзя отправить",
      failed: "Отправка не удалась",
      hook_declined: "Удалённый репозиторий отклонил отправку из-за серверного правила для этой ветки",
      no_destination: "У этой ветки нет удалённого репозитория для отправки. Сначала добавьте удалённый репозиторий.",
      no_head: "Нет коммита для отправки",
      remote_checked_out: "В репозиторий, куда вы отправляете, эта ветка извлечена в собственном рабочем дереве, поэтому он не примет обновление. Отправьте другую ветку или используйте голый (bare) репозиторий как удалённый.",
      rejected: "Отправка отклонена, потому что на удалённом репозитории есть более свежие коммиты",
      shallow_rejected: "Это поверхностное (shallow) клонирование: часть его истории так и не была загружена, а удалённый репозиторий не примет коммиты, построенные на отсутствующей части.",
      unsupported_combo: "Эти параметры отправки нельзя объединять",
    },
    rebase: {
      failed: "Перебаза остановилась до завершения. Разрешите её или прервите и повторите попытку.",
      pause: {
        applying: "Перебаза применяет свои патчи по одному.",
        awaiting: "Перебаза приостановлена на этом коммите, ожидая продолжения.",
        conflicts: "Перебаза приостановлена на конфликтах.",
        editing: "Перебаза приостановлена, чтобы вы могли исправить (amend) этот коммит.",
      },
      stopped_on_conflict: "Перебаза остановилась, потому что коммит натолкнулся на конфликты. Разрешите их, чтобы продолжить.",
      skip_drops_unrelated_work: "Пропуск этого коммита выбросит {{context}} ваших незакоммиченных изменений, которые не являются разрешениями конфликтов, и git напечатает сообщение об успехе, делая это. Ничто их не восстановит. Сначала завершите или поместите эти изменения в stash, либо используйте Skip в баннере — он называет их и спрашивает сначала.",
      abort_drops_unrelated_work: "Прерывание этой перебазы выбросит {{context}} ваших незакоммиченных изменений, которые не являются разрешениями конфликтов, и git напечатает сообщение об успехе, делая это. Ничто их не восстановит. Сначала завершите или поместите эти изменения в stash, либо используйте Abort в баннере — он называет их и спрашивает сначала.",
    },
    recovery: {
      applied: {
        longpaths: "Поддержка длинных путей теперь включена для этого репозитория",
        trusted: "Git теперь доверяет этому репозиторию",
      },
      clone_from_origin: "Клонировать свежую копию с удалённого репозитория",
      fsck: {
        clean: "Проверка репозитория не нашла повреждений",
        corrupt: "Git не может прочитать некоторые объекты этого репозитория, поэтому его история может быть неполной",
        unclassified: "Проверка репозитория завершилась с ответом, который эта программа не может интерпретировать",
        unreachable: "До некоторых объектов больше нельзя добраться ни из одной ветки — это нормально и не требует исправления",
      },
      discard_untracked_and_retry: "Удалить неотслеживаемые файлы и повторить попытку",
      fetch_unshallow: "Загрузить отсутствующую историю",
      install_lfs: "Установить Git LFS",
      none: "Безопасного автоматического исправления для этого сбоя нет",
      open_conflict_resolution: "Разрешить конфликты",
      open_operation_status: "Открыть состояние операций",
      open_remote_setup: "Управление удалёнными репозиториями",
      open_signing_settings: "Открыть настройки подписи",
      pull_then_retry: "Получить (pull), затем отправить снова",
      retry_same_command: "Повторить попытку",
      retry_with_auth: "Повторить с новыми учётными данными",
      review_host_key: "Проверить ключ хоста",
      run_fsck: "Проверить репозиторий на повреждения",
      set_config_and_retry: "Применить предложенную настройку и повторить попытку",
      set_identity: "Настроить личность",
      stash_then_retry: "Поместить изменения в stash и повторить попытку",
      trust_repository: "Доверять этому репозиторию",
    },
    ref: {
      locked: "Git не смог обновить ссылку, потому что мешает файл блокировки. Закройте другой процесс Git и повторите попытку.",
    },
    refname: {
      at_brace: "Имя ссылки не может содержать \"@{\"",
      component_lock: "Компонент имени ссылки не может начинаться с \".lock\"",
      component_start_dot: "Компонент имени ссылки не может начинаться с \".\"",
      consecutive_slashes: "Имя ссылки не может содержать идущие подряд слеши",
      control_or_space: "Имя ссылки не может содержать пробелы или управляющие символы",
      double_dot: "Имя ссылки не может содержать \"..\"",
      empty: "Имя ссылки не может быть пустым",
      forbidden_char: "Имя содержит символ, запрещённый в ссылках",
      invalid: "Введите допустимое имя ссылки Git",
      leading_dash: "Имя ссылки не может начинаться с \"-\"",
      leading_dot: "Имя ссылки не может начинаться с \".\"",
      lone_at: "Имя ссылки не может быть просто \"@\"",
      trailing_dot: "Имя ссылки не может заканчиваться на \".\"",
      trailing_slash: "Имя ссылки не может заканчиваться на \"/\"",
    },
    remote: {
      empty_url: "Введите URL удалённого репозитория",
      invalid_name: "Введите допустимое имя удалённого репозитория",
      invalid_url: "Введите допустимый URL или путь удалённого репозитория",
      name: "Введите имя удалённого репозитория",
      not_found: "Удалённый репозиторий с таким именем не существует в этом репозитории",
    },
    repair: {
      unavailable: "Эта программа не может проверить или исправить этот репозиторий, потому что её операции Git обеспечиваются компонентом без таких возможностей",
    },
    repo: {
      unborn: "В репозитории ещё нет коммитов",
      audit_unavailable: "Эта программа не смогла проверить этот репозиторий на исполняемую конфигурацию Git, поэтому не выполнила эту операцию",
    },
    reset: {
      failed: "Сброс не завершился. Обновите, чтобы увидеть текущее состояние.",
      hard_drops_work: "Жёсткий сброс здесь выбросит {{context}} ваших незакоммиченных изменений отслеживаемых файлов, и git сообщит об успехе, делая это. Ничто их не восстановит. Сначала поместите эти изменения в stash или закоммитьте их, либо выполните сброс из списка коммитов или из reflog — там они названы, и у вас спросят сначала.",
    },
    restore: {
      nothing_selected: "Выберите хотя бы один файл для взятия из этого коммита",
      missing_in_commit: "Этот коммит не содержит этого файла",
      not_a_file: "Это имя — папка или подмодуль в этом коммите, а не файл с единственной версией для взятия",
      blocked_unmerged: "У этого файла всё ещё неразрешённый конфликт. Его восстановление отбросило бы ваше разрешение.",
      blocked_untracked: "Файл здесь не отслеживается Git, поэтому восстановление перезаписало бы его без возможности отменить.",
      blocked_occupied_directory: "Файл стоит там, где должна быть папка с этим именем. Восстановление удалило бы этот файл.",
      incomplete: "Восстановление не завершилось, и некоторые файлы, возможно, уже были заменены. Это нельзя отменить — обновите, чтобы увидеть текущее состояние.",
    },
    revert: {
      no_file_changes: "Этот коммит не изменяет ни одного из выбранных файлов",
      no_commit_with_paths: "Попорционный revert всегда оставляет изменения в индексе. Снимите выбор файлов, чтобы сделать revert без коммита.",
      mainline_with_paths: "Попорционный revert всегда сравнивает с первым родителем коммита. Снимите выбор файлов, чтобы выбрать другого родителя.",
      failed: "Не удалось сделать revert коммита",
      stopped_on_conflict: "Revert остановился, потому что коммит натолкнулся на конфликты. Разрешите их, чтобы продолжить.",
      rename: "Этот файл был переименован, поэтому строки, которые этот Diff удаляет, принадлежат его старому имени и не могут быть возвращены по одному блоку изменений. Отредактируйте эти строки самостоятельно.",
      gitlink: "Этот путь — подмодуль, который записывает коммит вместо строк файла, поэтому здесь нет блоков изменений для revert.",
      new_file: "У этого файла ещё нет закоммиченной версии, поэтому ни одна его строка ниоткуда не пришла и некуда возвращать. Удалите ненужные строки редактированием.",
      binary: "Этот файл бинарный или слишком велик для построчного сравнения, поэтому здесь нет блоков изменений для revert.",
      worktree_missing: "Этот файл удалён с диска, поэтому здесь нет строк для revert. Откатите файл, чтобы вернуть его.",
      lossy_bytes: "У этого файла переводы строк или байты, которые построчная запись не может восстановить точно, поэтому блок изменений остался нетронутым. Откатите весь файл целиком — это отбросит и его другие изменения — или отредактируйте эти строки самостоятельно.",
      whitespace_display_mismatch: "Игнорирование пробелов скрывает часть изменений в этом файле, поэтому блоки изменений на экране — не те блоки, которые использует эта запись, и файл оставлен нетронутым. Отключите игнорирование пробелов и выберите заново.",
      empty_selection: "Блок изменений не выбран. Сначала выберите строки для revert.",
      stale_hunk: "Блоки изменений в этом файле больше не совпадают с теми, что на экране, поэтому ничего не было откачено через revert. Обновите Diff, затем повторите revert.",
      stale_view: "Файл изменился на диске после вычисления этого Diff. Обновите Diff, затем повторите revert.",
      changed_nothing: "Revert этого блока изменений оставил бы файл ровно таким, какой он сейчас.",
    },
    revision: {
      unknown: "Git не нашёл эту ревизию или путь в этом репозитории",
    },
    reword: {
      failed: "Не удалось изменить сообщение коммита",
    },
    rollback: {
      conflicts_blocked: "Разрешите конфликты перед откатом",
      nothing_selected: "Выберите хотя бы один файл для отката",
    },
    session: {
      path_not_changed: "Файл не изменился на диске",
    },
    settings: {
      future_schema: "Файл настроек записан более новой версией и не может быть прочитан",
      io: "Файл настроек не удалось прочитать или записать",
      parse: "Файл настроек не является допустимым JSON",
      context_range: "Этот размер контекста вне диапазона, который допускают настройки diff.",
      zoom_range: "Этот уровень масштабирования вне диапазона, который допускают настройки внешнего вида.",
      config_dir: "Настройки и журнал операций",
      logs_dir: "Журналы приложения",
      cache_dir: "Кэш",
      dir_unwritable: "Эту папку не удалось создать, поэтому её нельзя открыть.",
      launch_failed: "Не удалось открыть файловый менеджер",
      over_cap: "Файл настроек больше, чем читает эта версия ({{context}}). Ваш файл не был изменён.",
    },
    stage: {
      failed: "Набор в индексе не удалось изменить. Ничего не добавлено в индекс.",
    },
    staging: {
      threeway: {
        gitlink: "Этот путь — подмодуль, который записывает коммит вместо содержимого файла. Добавьте в индекс весь подмодуль целиком.",
        binary: "Этот файл бинарный, поэтому в нём нет строк, которые можно передать от одной версии к другой. Добавьте в индекс весь файл целиком.",
        oversized: "Этот файл слишком велик для показа по версиям. Изучите его в просмотрщике diff или добавьте в индекс весь файл.",
        no_head: "У этого репозитория ещё нет коммитов, поэтому не с чем сравнивать версию из репозитория. Добавьте в индекс весь файл целиком.",
        unmerged: "У этого файла ещё есть конфликты для разрешения, поэтому его версии ещё не определены. Сначала разрешите конфликты.",
        too_large: "Эти версии различаются слишком большим числом строк, чтобы надёжно сопоставиться, поэтому ничего не добавлено в индекс. Добавьте в индекс весь файл целиком.",
        stale: "Этот файл изменился с момента чтения версий, поэтому выбор на экране ему больше не соответствует. Ничего не добавлено в индекс — обновите сравнение и выберите заново.",
      },
    },
    stash: {
      empty_scope: "Ни у одного из выбранных файлов нет локальных изменений, поэтому в stash помещать нечего",
      failed: "Операция stash не удалась",
      in_progress: "Завершите или прервите выполняющееся слияние, перебазу, cherry-pick или revert перед stash",
      invalid_selector: "Введите запись stash вида stash@{0}",
      keep_index_conflict: "«Сохранить изменения в индексе» нельзя объединить с stash выбранных файлов",
      not_found: "Запись stash больше не существует",
      nothing_to_stash: "Нет локальных изменений для помещения в stash",
      rename_conflict: "Мешающие файлы изменились до того, как их удалось переименовать, поэтому ничего не переименовано, и запись stash всё ещё в списке",
      rename_failed: "Файлы не удалось переименовать, поэтому запись stash не применена. Возможно, какая-то программа держит один из них открытым, или он доступен только для чтения.",
      rename_no_room: "Ни один из мешающих файлов не удалось переименовать: все доступные имена уже заняты. Удалите или переименуйте один из них в своей папке, затем повторите попытку.",
      restore_partial_file: "Запись всё ещё в вашем списке stash. Её изменения отслеживаемых файлов применены, но её неотслеживаемый файл не удалось восстановить, потому что это имя уже занято в вашей папке. Чтобы завершить, либо закоммитьте или отмените только что применённые изменения и уберите мешающий файл, затем примените запись снова — простой повтор попытки не сработает, потому что только что вступившие изменения теперь тоже мешают.",
      restore_partial_dir: "Запись всё ещё в вашем списке stash. Её изменения отслеживаемых файлов применены, но её неотслеживаемые файлы не удалось восстановить, потому что файл стоит там, где нужно создать папку. Чтобы завершить, либо закоммитьте или отмените только что применённые изменения и уберите этот файл, затем примените запись снова — простой повтор попытки не сработает, потому что только что вступившие изменения теперь тоже мешают.",
      restore_partial_unnamed: "Запись всё ещё в вашем списке stash, и часть её применена, но остальное не удалось восстановить, и git не сказал, что мешает. Просмотрите только что применённые изменения, освободите место для того, что запись ещё хочет записать, затем примените запись снова.",
    },
    status: {
      failed: "Рабочее дерево не удалось проверить на изменения",
    },
    submodule: {
      parse_key_without_section: "В файле .gitmodules есть параметр выше его первой секции [submodule]",
      parse_unterminated_section: "В файле .gitmodules есть заголовок секции без закрывающей \"]\"",
      parse_unterminated_quote: "В файле .gitmodules есть значение в кавычках без закрывающей кавычки",
      parse_invalid_key: "В файле .gitmodules есть значение без имени параметра перед \"=\"",
      parse_invalid_escape: "В файле .gitmodules используется экранирование обратной косой чертой, которое конфигурация Git не допускает",
      parse_missing_name: "Секция [submodule] в файле .gitmodules не имеет имени",
      parse_missing_field: "У подмодуля в файле .gitmodules не задан path",
      parse_invalid_path: "Путь подмодуля в файле .gitmodules не является путём внутри репозитория",
      parse_duplicate_path: "Два подмодуля в файле .gitmodules указывают на один и тот же путь",
      parse_record: "Git сообщил состояние подмодуля, которое эта версия не может прочитать",
      unconfigured: "У этого подмодуля нет записи в файле .gitmodules, поэтому нет URL для клонирования. Добавьте соответствие или удалите записанную папку.",
      missing_url: "В файле .gitmodules есть запись этого подмодуля без параметра url. Добавьте URL и повторите попытку.",
      commit_missing: "Коммит, который записывает этот подмодуль, больше не существует в его удалённом репозитории, поэтому его нельзя получить. Обновите записанный коммит в родительском репозитории.",
      transport_blocked: "Git отказывается клонировать подмодуль с локального пути папки. Обслуживайте дочерний репозиторий по http:// или ssh:// либо клонируйте его сами.",
      path_not_found: "По этому пути больше не записан ни один подмодуль. Обновите список, чтобы увидеть текущее состояние.",
      not_initialized: "Этот подмодуль не инициализирован, поэтому его содержимое не клонировано. Инициализируйте его и повторите попытку.",
      already_registered: "По этому пути уже есть подмодуль, поэтому его нельзя добавить дважды. Выберите другой путь.",
      child_dirty: "Git отказался перемещать этот подмодуль, потому что в нём есть незакоммиченные изменения, и они всё ещё там. Обновите снова с «Force», только если отбросить их — то, что вы хотите.",
      child_untracked: "Git отказался извлекать этот подмодуль, потому что неотслеживаемый файл здесь был бы перезаписан, и этот файл всё ещё на диске. Он ни в одном коммите, поэтому «Force» удалил бы его безвозвратно — откройте подмодуль и разберитесь с ним сначала.",
      child_blocked: "В этой папке уже есть файлы, поэтому Git не стал клонировать в неё подмодуль. Git не тронул эти файлы; очистите папку или переместите её, затем повторите попытку.",
      clone_failed: "Подмодуль не удалось клонировать, поэтому его содержимое не получено. Причины ниже: переименованный репозиторий, отсутствующий доступ или отсутствие сети. Ничего остальное в этом репозитории не было изменено.",
      path_empty: "Введите путь папки подмодуля внутри репозитория.",
      path_option_like: "Путь подмодуля не может начинаться с дефиса. Выберите имя папки, которое не начинается.",
      path_absolute: "Путь подмодуля относителен корню репозитория. Уберите ведущий слеш или букву диска.",
      unavailable: "Действия с подмодулями требуют командной строки Git, которой эта сборка не предоставлена. Приведённый выше список по-прежнему отражает состояние репозитория.",
      selection_empty: "Сначала выберите хотя бы один подмодуль. Это приложение не будет запускать обновление всех подмодулей репозитория при пустом выборе.",
      config_framing: "Git сообщил свои настройки подмодулей в форме, которую эта версия не может прочитать, поэтому пометки устаревания недоступны. Ни один подмодуль не был изменён.",
    },
    sync: {
      update: {
        park_failed: "Локальные изменения не удалось отложить, поэтому обновление не началось. Ничего не было получено, слито, перебазировано или удалено.",
        protected_refused: "Обновление со сбросом на удалённую ветку отклонено, потому что входящая целевая ветка защищена. Обновление не выполнено, и уже отложенные изменения всё ещё в записи stash.",
        pull_failed: "Обновление отклонено, и отложенные изменения тоже не удалось вернуть. Они всё ещё в записи stash; репозиторий не изменён.",
        prune_unavailable: "Не удалось спросить у Git, какие отслеживающие удалённые ссылки устарели, поэтому часть этого отчёта об удалённых ветках может быть неполной.",
        skip_current: "Ветка сохранена, потому что это ветка, извлечённая в данный момент",
        skip_delete_failed: "Git отказался удалять ветку, поэтому она сохранена; отказ сообщает свою причину в подробностях",
        skip_protected: "Ветка сохранена, потому что она в списке защищённых веток",
        stash_kept: "Обновление выполнено, но изменения из stash не удалось вернуть, и они всё ещё в списке stash",
      },
    },
    tag: {
      create_failed: "Не удалось создать тег",
      delete_failed: "Не удалось удалить тег",
      exists: "Тег с таким именем уже существует",
      not_found: "Тег больше не существует",
    },
    tools: {
      diff_tool: "Настройка внешней программы сравнения",
      external_editor: "Настройка внешнего редактора",
      not_configured: "Для этого действия не настроена внешняя программа",
      role_missing: "Внешняя программа запрашивает файл, которого у этого действия нет",
      staged_not_file: "Этот путь не является обычным файлом, поэтому у внешней программы нет содержимого файла для открытия.",
      staged_oversized: "Этот файл больше, чем читает это приложение ({{context}}), поэтому внешняя программа не была открыта.",
      template_invalid: "Шаблон команды программы неприменим",
      name_unsupported: "Имя программы нельзя безопасно запустить",
      merge_tool: "Настройка внешней программы слияния",
      launch: "Не удалось подготовить внешнюю программу",
      launch_failed: "Команду внешней программы не удалось запустить",
      terminal: "Настройка внешнего терминала",
    },
    undo: {
      no_commit: "У этой операции нет коммита, к которому можно вернуться",
      root_commit: "Первый коммит нельзя отменить таким способом",
    },
    unstage: {
      binary: "Этот файл бинарный или слишком велик для построчного сравнения. Уберите из индекса весь файл целиком.",
      conflicts_blocked: "Разрешите конфликты перед убиранием строк из индекса",
      gitlink: "Этот путь — подмодуль, у которого нет строк файла для убирания из индекса. Уберите из индекса весь подмодуль целиком.",
      new_file: "Этот файл новый, поэтому все его строки добавлены вместе. Уберите из индекса весь файл целиком.",
      nothing_selected: "Выберите хотя бы одну изменённую строку, чтобы убрать из индекса",
      nothing_staged: "У этого файла больше ничего нет в индексе. Обновите список изменений, чтобы увидеть текущее состояние.",
      rename: "Этот файл был переименован, поэтому его строки нельзя убирать из индекса по одной. Уберите из индекса весь файл целиком.",
    },
    update: {
      busy: "Обновление уже загружается. Дождитесь его завершения или перезапустите приложение, чтобы повторить попытку.",
      check: {
        signature: "Подпись обновления не совпадает с заявленной версией, поэтому оно не установлено",
        misconfigured: "Эта версия приложения опубликована без допустимого адреса обновления",
        endpoint_error: "Адрес обновления, с которым опубликована эта версия, непригоден для использования",
        network: "Не удалось связаться с сервером обновлений. Проверьте соединение и повторите попытку.",
        target_missing: "У сервера обновлений ещё нет выпуска для этой платформы",
      },
      delivery: {
        system_package: "Эта копия приложения управляется системным менеджером пакетов, поэтому обновления приходят оттуда",
        platform_unsupported: "На этой платформе нет встроенного обновления в приложении, поэтому устанавливайте новые версии вручную",
        not_provisioned: "У этой сборки приложения нет собственного канала обновлений",
      },
      hold: {
        policy_disabled: "Автоматические проверки обновлений отключены в настройках",
        manual_only: "Автоматические проверки обновлений выключены, поэтому приложение спрашивает только по вашему требованию",
        delivery_unavailable: "Эта копия приложения не может установить обновление самостоятельно",
        throttled: "Приложение уже спрашивало про обновления недавно",
      },
      install: {
        network: "Обновление не удалось загрузить. Повторите попытку.",
        signature: "Загруженное обновление не прошло проверку подписи, поэтому оно не установлено",
        pending: "Загруженного обновления, готового к установке, ещё нет",
        stale: "Эта версия больше не та, что была загружена. Проверьте обновления заново.",
      },
      no_update: "Сервер обновлений ничего не публиковал для этой платформы",
      suppressed: {
        unparsable: "Номер опубликованной версии не удалось понять",
        not_newer: "Вы уже на этой версии или более новой",
        prerelease_on_stable: "Доступна предварительная версия, а стабильный канал предварительные версии не получает",
        skipped: "Вы выбрали пропустить эту версию",
      },
      unavailable: "Эта сборка приложения не может проверять обновления",
    },
    upstream: {
      invalid: "Используйте <remote>/<branch> из настроенного удалённого репозитория",
    },
    watcher: {
      disabled: "Автоматическое обнаружение изменений недоступно, поэтому файлы проверяются только при обновлении",
      overflow: "Некоторые уведомления о файлах были пропущены, поэтому список изменений может немного отставать",
      parked: "Этот репозиторий припаркован, пока вы работаете в другом, поэтому его список изменений не обновляется",
      polling: "Автоматическое обнаружение изменений ограничено, поэтому файлы проверяются по таймеру",
    },
    worktree: {
      already_locked: "Этот worktree уже заблокирован",
      already_registered: "Эта ветка извлечена в другом worktree",
      branch_exists: "Ветка с таким именем уже существует",
      branch_in_use: "Эта ветка извлечена в другом worktree",
      branch_name_required: "Введите имя новой ветки",
      detach_conflict: "Отсоединённый worktree не может также создавать новую ветку",
      dirty: "У этого worktree есть незакоммиченные или неотслеживаемые файлы; ничего не удалено",
      failed: "Git не смог завершить операцию с worktree",
      is_main: "Это главное рабочее дерево, и его нельзя удалить отсюда",
      locked: "Этот worktree заблокирован; снимите блокировку перед удалением",
      not_a_worktree: "Этот путь не является зарегистрированным worktree",
      not_locked: "Этот worktree не заблокирован",
      origin_required: "Выберите коммит или ветку для извлечения",
      path_empty: "Введите расположение для worktree",
      path_exists: "По этому расположению уже существует файл или папка",
      path_in_git_dir: "Нельзя создать worktree внутри папки .git",
      path_invalid: "Расположение содержит символы, недопустимые в пути",
      path_leading_dash: "Расположение не может начинаться с \"-\"",
      path_rejected: "Git отклонил это расположение",
      request_invalid: "Выберите существующую ветку или имя новой ветки, а не обе сразу",
      unavailable: "Управление worktree требует командного канала git",
    },
  },
} as const;