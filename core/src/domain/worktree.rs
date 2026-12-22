//! Worktree read model and admission rules (DESIGN.md 2.9.2 "Worktree", P2 / M5+).
//!
//! Two responsibilities, deliberately kept in the pure layer:
//!
//! 1. [`parse_worktree_list`] turns `git worktree list --porcelain` into a model.
//!    The porcelain format is the only stable machine interface for this
//!    (`gitworktree(5)` documents the on-disk layout but not as an API), and it is
//!    block-oriented with optional marker lines, so the parser has to be tolerant
//!    of markers it does not know: git adds them without a format version bump.
//! 2. [`validate_worktree_path`] rejects the inputs that git cannot handle safely
//!    *before* git is asked. This is not decoration -- see the measurement quoted
//!    on the function.
//!
//! Dirty badges: the one part of this panel that scans, and the reason the pure layer
//! only plans it. [`plan_dirty_scan`] decides *which* working copies a single call opens
//! and what it must refuse to claim about the rest; [`dirty_state_from_status`] folds one
//! answer into [`WorktreeDirtiness`]. Both are pure because the alternative — a scan
//! policy that can only be observed against a real repository — is how a badge that lies
//! next to a delete button reaches a release.
//!
//! What is still deliberately absent: dirt inside [`parse_worktree_list`]. `git worktree
//! list --porcelain` has no dirt marker at all (measured: the only lines git 2.56 emits
//! are `worktree`/`HEAD`/`branch`/`detached`/`bare`/`locked`/`prunable`), so a dirty flag
//! cannot come from the listing; it costs one status spawn per working copy, and the
//! session layer gates that behind explicit trust because `git status` itself can execute
//! repository-authored filters. The panel therefore starts with the structural facts one
//! listing answers, and the badge is a separate, capped, opt-in call.

/// Global `-c` override that keeps `worktree add` from running the repository's
/// hooks: [`crate::domain::argv::DISABLE_HOOKS_OPTION`], shared with the
/// submodule lane so the trailing `=` that makes the override work cannot drift
/// apart between the two.
use crate::domain::argv::DISABLE_HOOKS_OPTION;
use crate::domain::refname::validate_ref_name;

/// One entry of `git worktree list --porcelain`.
///
/// `path` is absolute in git's answer (git prints the resolved path with forward
/// slashes on Windows), so the UI can reveal it without joining anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeEntry {
    /// Absolute path as printed by git, with the C-style quoting removed.
    pub path: String,
    /// Commit the worktree points at; `None` for a bare repository, which has no
    /// checkout and therefore no HEAD commit.
    pub head: Option<String>,
    /// `refs/heads/…` when a branch is checked out; `None` when detached, bare,
    /// or in the middle of an operation that moved HEAD to a raw commit
    /// (bisect/rebase put a bare SHA on the `branch` line, which is not a
    /// branch -- see [`WorktreeEntry::detached`]).
    pub branch: Option<String>,
    /// HEAD is not on a branch. True for a detached checkout and for the
    /// during-operation shapes, because the user-facing consequence is the same:
    /// commits made here belong to no branch. Independent of [`Self::bare`] --
    /// git prints the two markers separately, and a bare repository is rendered as
    /// "no working copy" rather than as a detached checkout.
    pub detached: bool,
    /// Bare repository: no working copy exists, so nothing can be staged here.
    pub bare: bool,
    /// `locked` marker. The inner value is the operator-supplied reason
    /// (`git worktree lock --reason <text>`); it is repository-controlled free
    /// text and must be credential-scrubbed before display.
    pub locked: Option<Option<String>>,
    /// `prunable` marker with git's reason. Present when the gitdir link is
    /// broken or the working copy was moved; `git worktree prune` is the fix.
    pub prunable: Option<String>,
    /// The main working copy -- the directory the repository was created in.
    ///
    /// Set from the *position* in the listing rather than from a path comparison,
    /// because that is what git actually guarantees: measured on git 2.56 by
    /// running `git worktree list --porcelain` from inside a linked worktree, and
    /// the main working copy is still printed first. Position is also the only
    /// discriminator that works without a second spawn, and it survives the case
    /// where the user opened the app on a linked worktree (then this row is *not*
    /// the session root, and a path comparison would mark nothing as main).
    ///
    /// The panel needs it because the main working copy cannot be removed:
    /// `git worktree remove -- <main>` answers `fatal: '<p>' is a main working
    /// tree`, a message the classifier deliberately does not turn into its own key
    /// (see [`classify_worktree_error`]). A disabled control that says why is a
    /// better answer than a dialog that quotes git.
    pub main: bool,
}

impl WorktreeEntry {
    /// The branch this worktree occupies, or `None`. git reuses the `branch` line
    /// during a rebase or bisect to carry a raw commit, which would otherwise be
    /// offered as "the checked-out branch" and produce a checkout attempt against
    /// a SHA.
    pub fn checked_out_branch(&self) -> Option<&str> {
        let branch = self.branch.as_deref()?;
        branch
            .strip_prefix("refs/heads/")
            .filter(|name| !name.is_empty())
    }

    /// True when this worktree blocks checking `branch` out elsewhere (2.9.2
    /// "分支更新与 worktree": the UI must offer "open that worktree" instead of a
    /// checkout that git will refuse).
    pub fn occupies(&self, branch: &str) -> bool {
        self.checked_out_branch() == Some(branch)
    }

    /// A locked worktree is protected from `prune` and from an ordinary
    /// `remove --force`, so the panel must not offer a plain delete.
    pub fn is_locked(&self) -> bool {
        self.locked.is_some()
    }

    /// git already considers the registration stale: the record exists, the
    /// working copy does not (or moved).
    pub fn is_prunable(&self) -> bool {
        self.prunable.is_some()
    }
}

/// Parses `git worktree list --porcelain`.
///
/// Contract, measured against git 2.56 in this workspace (main + branch +
/// detached + locked + prunable + bare all present):
///
/// * Blocks are separated by an empty line; each begins with `worktree <path>`.
/// * Marker lines are bare (`bare`, `detached`) or key/value (`HEAD <sha>`,
///   `branch <ref>`, `locked [reason]`, `prunable <reason>`).
/// * The first block is the main working copy; every later block is a linked
///   worktree.
/// * A `locked` line without a reason means "locked, no reason recorded" --
///   distinct from not locked, so it maps to `Some(None)`.
/// * Unrecognized lines inside a block are skipped: git adds markers over time and
///   a strict parser turns a git upgrade into an empty panel.
///
/// The path is C-style unquoted only when git quoted it (a path containing a
/// double quote, a backslash, a control character, or -- with `core.quotePath`
/// left on -- a non-ASCII byte). Quoting matters here for correctness, not
/// cosmetics: a quoted path that is displayed verbatim cannot be opened, and an
/// unquoted path that is opened verbatim points at the wrong directory.
pub fn parse_worktree_list(text: &str) -> Vec<WorktreeEntry> {
    let mut entries: Vec<WorktreeEntry> = Vec::new();
    // A block is accumulated here and pushed on the next `worktree` line or at the
    // end of input; git terminates blocks with a blank line, but the last block is
    // followed only by EOF, and a truncated write must still yield what it got.
    let mut current: Option<WorktreeEntry> = None;

    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            continue;
        }
        let (key, value) = match line.split_once(' ') {
            Some((key, value)) => (key, Some(value.trim())),
            None => (line, None),
        };
        match key {
            "worktree" => {
                if let Some(entry) = current.take() {
                    entries.push(entry);
                }
                current = Some(WorktreeEntry {
                    // A missing path is a malformed line, not an empty path: an
                    // empty string would render as a row that opens the parent
                    // directory when clicked.
                    path: unquote_c_style(value.unwrap_or_default()),
                    head: None,
                    branch: None,
                    detached: false,
                    bare: false,
                    locked: None,
                    prunable: None,
                    main: false,
                });
            }
            "HEAD" => {
                if let Some(entry) = current.as_mut() {
                    entry.head = value.filter(|v| !v.is_empty()).map(str::to_string);
                }
            }
            "branch" => {
                if let Some(entry) = current.as_mut() {
                    entry.branch = value.filter(|v| !v.is_empty()).map(str::to_string);
                }
            }
            "detached" => {
                if let Some(entry) = current.as_mut() {
                    entry.detached = true;
                }
            }
            "bare" => {
                if let Some(entry) = current.as_mut() {
                    entry.bare = true;
                }
            }
            "locked" => {
                if let Some(entry) = current.as_mut() {
                    entry.locked = Some(value.filter(|v| !v.is_empty()).map(str::to_string));
                }
            }
            "prunable" => {
                if let Some(entry) = current.as_mut() {
                    // The reason is git's own English sentence, kept only as
                    // diagnostic detail (never rendered as the label -- the label
                    // comes from `worktree.prunable`). An absent reason is stored as
                    // an empty string rather than an invented one: core holds no
                    // display text (4.10), and a fabricated reason would read as a
                    // diagnosis we did not make.
                    entry.prunable = Some(value.unwrap_or_default().to_string());
                }
            }
            _ => {}
        }
    }
    if let Some(entry) = current {
        entries.push(entry);
    }
    // git prints the main working copy first, always (measured, see
    // [`WorktreeEntry::main`]). Marking it after the loop keeps one place where the
    // position assumption lives, so a future git that changes the order shows up as
    // one failing test rather than as a panel that disables Remove on a random row.
    if let Some(first) = entries.first_mut() {
        first.main = true;
    }
    entries
}

/// Recovers a path git may have C-style quoted.
///
/// Only a value that both starts and ends with `"` is treated as quoted, so a
/// legitimate directory name that happens to begin with a quote stays intact
/// (git escapes interior quotes, so a real quoted path can never end in an
/// unescaped quote).
///
/// Decoding works on bytes and converts once at the end, because git escapes a
/// non-ASCII path byte by byte (`é` becomes `\303\251` with `core.quotePath`
/// left on): decoding escape by escape would turn one character into two
/// replacement characters. `from_utf8_lossy` matches git's own display behaviour
/// -- an undecodable byte becomes a placeholder instead of truncating the path.
fn unquote_c_style(value: &str) -> String {
    let Some(body) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) else {
        return value.to_string();
    };
    let mut bytes: Vec<u8> = Vec::with_capacity(body.len());
    let mut chars = body.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            // Non-ASCII characters outside an escape only appear when git is
            // configured to emit them; `encode_utf8` keeps their bytes rather than
            // silently dropping the character.
            let mut buf = [0u8; 4];
            bytes.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            continue;
        }
        match chars.next() {
            Some('n') => bytes.push(b'\n'),
            Some('t') => bytes.push(b'\t'),
            Some('r') => bytes.push(b'\r'),
            Some('b') => bytes.push(0x08),
            Some('f') => bytes.push(0x0C),
            Some('v') => bytes.push(0x0B),
            Some('a') => bytes.push(0x07),
            Some('\\') => bytes.push(b'\\'),
            Some('"') => bytes.push(b'"'),
            Some(digit @ '0'..='7') => {
                // git emits exactly three octal digits per byte; taking two more
                // keeps `\303\251` as two bytes instead of mis-splitting it.
                let mut octal: [char; 3] = [digit, '\0', '\0'];
                let mut taken = 1usize;
                for slot in &mut octal[1..] {
                    match chars.next() {
                        Some(next @ '0'..='7') => {
                            *slot = next;
                            taken += 1;
                        }
                        _ => break,
                    }
                }
                let text: String = octal[..taken].iter().collect();
                match u8::from_str_radix(&text, 8) {
                    Ok(byte) => bytes.push(byte),
                    // > 0o377 cannot happen with three octal digits, and a shorter
                    // group always parses; keep the raw text if it somehow does not
                    // so nothing is lost from the path.
                    Err(_) => {
                        bytes.push(b'\\');
                        bytes.extend_from_slice(text.as_bytes());
                    }
                }
            }
            // A trailing or unknown escape is kept verbatim: dropping it would
            // silently rewrite the path the user then cannot find on disk.
            Some(other) => {
                bytes.push(b'\\');
                let mut buf = [0u8; 4];
                bytes.extend_from_slice(other.encode_utf8(&mut buf).as_bytes());
            }
            None => bytes.push(b'\\'),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Rejects a worktree path before git ever sees it.
///
/// Design basis, measured on git 2.56 in this workspace: `git worktree add --
/// -evil` does *not* treat `-evil` as a path. git creates the branch `-evil`
/// first, then fails with `error: unknown switch 'e'` -- exit 255, branch left
/// behind. `--` is therefore insufficient for `worktree add` (unlike `fetch`,
/// where it works): positional parsing happens after the branch has been
/// created, so an unchecked path performs a partial mutation the user cannot see
/// in the error. That is precisely the class of half-done write this client must
/// not produce, so the path is validated up front.
///
/// Rules, and why each one exists:
/// * empty -- nothing to create, and the caller's relative-path join would land
///   in the repository root.
/// * leading `-` -- the measured case above. A user who really wants a directory
///   named `-evil` passes `./-evil`, which git and this check both accept.
/// * control characters (including newline) -- the path is echoed back by git on
///   the `worktree` line and, with `core.quotePath`, a newline comes back quoted;
///   rejecting it keeps the parse round trip total and prevents a crafted name
///   from injecting an extra record into the listing.
/// * a `.git` segment, in either separator spelling -- measured on git 2.56:
///   `git worktree add --detach -- .git/sub` *succeeds*. git has no guard at all,
///   so a worktree can be nested inside the admin directory, where the user
///   cannot see it, `git worktree remove` races with the very files it is
///   deleting, and any later `git gc` or repack may collect the directory. The
///   layout it produces is unsupported by upstream tooling and unrecoverable
///   through this panel, so the path is refused rather than cleaned up after the
///   fact. A nested repository is still a legitimate host: the user puts the
///   worktree beside the checkout, not inside its metadata.
///
/// The check is deliberately textual, not canonicalising. Resolving the path
/// requires the repository root and a filesystem walk, and a path that resolves
/// *through* a `.git` component via a symlink is rare enough that a false
/// negative costs less than rejecting every path containing a directory that
/// happens to be named `.git` in an unrelated parent (`.tmp/.git-backup` style
/// scratch directories are common enough in real developer homes).
pub fn validate_worktree_path(path: &str) -> Result<(), &'static str> {
    if path.is_empty() {
        return Err("worktree.path_empty");
    }
    if path.starts_with('-') {
        return Err("worktree.path_leading_dash");
    }
    if path.chars().any(char::is_control) {
        return Err("worktree.path_invalid");
    }
    if is_git_admin_path(path) {
        return Err("worktree.path_in_git_dir");
    }
    Ok(())
}

/// True when any path component of `path` is exactly `.git`.
///
/// Both spellings are checked because this client hands Windows-shaped paths to
/// git unchanged and git accepts `\` as a separator on every platform it builds
/// for.
fn is_git_admin_path(path: &str) -> bool {
    path.split(['/', '\\']).any(|segment| segment == ".git")
}

/// The check applied to a worktree that already exists, before it is removed.
///
/// Narrower than [`validate_worktree_path`] on purpose. That function's job is to
/// stop a *creation* request from producing a half-done mutation, and to refuse
/// layouts this client would then have to support. Removal is the recovery path
/// for the registry, and the registry is not ours alone: a worktree registered by
/// an older release, by `git` on the command line, or by another GUI may sit at a
/// path this client would never have offered. Rejecting those paths would leave
/// the user with an entry in the panel that can never be deleted, which is worse
/// than the (already registered) layout.
///
/// What is kept is only the shapes that break the *argument vector* rather than
/// the layout: an empty path (git would resolve it to the current directory,
/// i.e. the main worktree) and a leading `-` (still parsed as an option by
/// `worktree remove`). Control characters are kept too because the value travels
/// through the same parser that produced it, and a name containing a newline is a
/// listing-integrity problem independent of direction.
pub fn validate_existing_worktree_path(path: &str) -> Result<(), &'static str> {
    if path.is_empty() {
        return Err("worktree.path_empty");
    }
    if path.starts_with('-') {
        return Err("worktree.path_leading_dash");
    }
    if path.chars().any(char::is_control) {
        return Err("worktree.path_invalid");
    }
    Ok(())
}

/// True when both strings name the same directory.
///
/// Needed because the panel marks the row that corresponds to the tab the user is
/// looking at, and the two sides spell the same directory differently:
///
/// * git prints forward slashes on Windows (measured:
///   `worktree D:/item/ai-git/.tmp/wtprobe/r`) while the session root comes from
///   the canonicalised path the user opened, i.e. backslashes.
/// * A Windows path comparison is case-insensitive, and the drive letter is one of
///   the places where the case genuinely differs between sources.
/// * A trailing separator may or may not be present depending on where the path
///   came from (the OS picker, a hand-typed value, git).
///
/// This is deliberately *lexical*, not canonicalising: it answers "do these two
/// spellings mean the same directory", which is all the highlight needs. It is never
/// used to authorise a write -- the writes go to git with the path git itself
/// printed -- so resolving symlinks here would add a filesystem round trip and,
/// worse, a TOCTOU gap between the check and the use.
pub fn same_worktree_path(left: &str, right: &str) -> bool {
    let a = normalize_worktree_path(left);
    let b = normalize_worktree_path(right);
    a.eq_ignore_ascii_case(&b)
}

/// Lexical normal form used by [`same_worktree_path`]: forward slashes, no trailing
/// separator, no repeated separator.
fn normalize_worktree_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for segment in path.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            // A leading empty segment is the root of an absolute POSIX path; keeping
            // the first one preserves the difference between `/a` and `a`.
            if out.is_empty() && path.starts_with('/') {
                out.push('/');
            }
            continue;
        }
        if !out.is_empty() && out != "/" {
            out.push('/');
        }
        out.push_str(segment);
    }
    out
}

/// Validates the branch name a `worktree add -b <name>` would create.
///
/// Reuses [`crate::domain::refname::validate_ref_name`] because a worktree branch is an ordinary branch;
/// the extra measurement here is that git creates it *before* it validates the
/// path, so a bad path can leave a good branch behind -- the reverse order (check
/// both, then write) is the only way to keep the operation atomic from the user's
/// point of view.
pub fn validate_worktree_branch(name: &str) -> Result<(), &'static str> {
    validate_ref_name(name).map_err(|error| error.message_key())
}

/// Why a worktree request was refused before git ran.
///
/// Two of the three cases are the user's own input, and the third is a caller defect,
/// which is the distinction the panel needs:
/// * [`WorktreeRequestError::Location`] and the ref variants are inline field errors --
///   the panel shows the key under the dialog and keeps it open. The offending `value`
///   travels with the error because the *builder* is the thing that knows which slot was
///   refused; a caller that had to guess would eventually mark the path box for a bad
///   branch name (the mistake this shape makes impossible).
/// * A request whose slots contradict each other cannot be built at all (see
///   [`WorktreeAddShape`]), so this enum has no "bad combination" case: the wire DTO is
///   where an ambiguous request is refused, in the session layer that decodes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeRequestError {
    /// The path was refused by [`validate_worktree_path`].
    Location { key: &'static str, value: String },
    /// The branch to create was refused by [`validate_worktree_branch`].
    BranchName { key: &'static str, value: String },
    /// The revision slot (start point, checked-out revision, or detach target) was
    /// refused. Validated with the same ref rules as a branch name -- stricter than git's
    /// rev grammar, which accepts `HEAD~2`, so an arithmetic start point reaches git and
    /// gets git's own answer rather than being refused here (see
    /// [`WorktreeAddShape::NewBranch`]).
    StartPoint { key: &'static str, value: String },
}

impl WorktreeRequestError {
    /// The i18n key the user reads.
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::Location { key, .. }
            | Self::BranchName { key, .. }
            | Self::StartPoint { key, .. } => key,
        }
    }

    /// The stable diagnostic code for the task centre (2.10.4).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Location { .. } => "E_WORKTREE_PATH_INVALID",
            Self::BranchName { .. } | Self::StartPoint { .. } => "E_INVALID_REF",
        }
    }

    /// The value the user should fix, for the task centre's detail line.
    pub fn value(&self) -> &str {
        match self {
            Self::Location { value, .. }
            | Self::BranchName { value, .. }
            | Self::StartPoint { value, .. } => value,
        }
    }
}

/// The shape of a `git worktree add`, in the three forms the panel offers (2.9.2 "Add").
///
/// A type rather than `branch: Option<&str>, create: bool, detach: bool`, because that
/// shape's illegal *and ambiguous* states are the reason this lane exists in the first
/// place: with one revision slot and two booleans, "the branch to create" and "the
/// revision to start from" were the same field, so a new branch could only ever be cut
/// from HEAD even though git honours a start point (measured; see
/// [`worktree_add_args`]). Here each variant names what its slots mean, and the four
/// refusals the earlier builder performed at runtime became unrepresentable:
///
/// * `-b` with no name (`-b` would consume the path as the branch name) -- `name` is not
///   optional.
/// * create + detach (`-b` + `--detach` creates a branch and then checks the start point
///   out detached, leaving a branch the user cannot see; git itself also refuses,
///   measured: `options '-b', '-B', and '--detach' cannot be used together`, rc 128).
/// * neither a branch nor `--detach` (plain `git worktree add <path>` silently invents a
///   branch named after the directory basename, measured on git 2.56) -- every variant
///   says what it checks out.
/// * a revision whose role is unknown -- the variant is the role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeAddShape<'a> {
    /// `-b <name>`, cut from `start_point` or from HEAD when it is `None`.
    ///
    /// `start_point` is any revision git can resolve. It is deliberately *not*
    /// re-validated with the ref rules here, because it is a revision, not a ref to
    /// create: `HEAD~2` and `v1.2.3^{commit}` are valid start points and refusing them
    /// would take a feature away. Two measurements make that safe rather than merely
    /// convenient, both on git 2.56 with a `<name>` that does not exist yet:
    /// `worktree add -b nb -- <path> totally-missing` and the same command with `-x` as
    /// the start point each returned rc 128 (`fatal: invalid reference: …`) and left
    /// **nothing behind** -- no branch in `git branch`, no directory, no registry entry.
    /// So a refused start point cannot perform the partial mutation that makes an
    /// unchecked *path* dangerous (git creates the branch before it re-parses the path),
    /// and the leading-dash channel is closed by git itself resolving the revision.
    NewBranch {
        name: &'a str,
        start_point: Option<&'a str>,
    },
    /// Check out the existing revision `revision` (a branch, a tag, or a commit).
    Checkout { revision: &'a str },
    /// Detached HEAD at `revision`, or at this worktree's HEAD when it is `None`.
    ///
    /// `None` is legal here and only here: detaching at HEAD is a real request ("let me
    /// look at this commit without a branch"), whereas for the other two shapes an empty
    /// slot would silently mean a different operation than the one the user picked.
    Detached { revision: Option<&'a str> },
}

/// One `git worktree add` request, ready for [`worktree_add_args`].
///
/// `run_hooks` is carried in the same struct because it changes the argv (the global
/// `-c` override goes *before* the subcommand), and a caller that passed it separately
/// could put it in the wrong position -- the mistake the constant below exists to
/// prevent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorktreeAdd<'a> {
    pub path: &'a str,
    pub shape: WorktreeAddShape<'a>,
    pub run_hooks: bool,
}

/// Builds the argument vector for `git worktree add`, after validating the
/// request.
///
/// Keeping this pure (rather than inlining the `Vec` in the adapter) is what makes
/// the measured argv ordering testable without spawning git: every rule below was
/// measured on git 2.56 and each one is a *wrong result* rather than an error if it
/// is broken, which is exactly the class of bug a unit test must hold.
///
/// Rules, all measured:
/// * `-b <name>` goes *before* `--` (it takes an argument); the path and any revision go
///   *after* it. The revision after `--` is what makes an arbitrary revision string safe:
///   `add -- <path> -x` is data, whereas `add <path> -- -x` is `unknown switch 'e'`.
/// * A creation request may also carry a start point, and git honours it: measured with
///   `main` at `f2b9ee3` and `feat` at `b2e6972`,
///   `worktree add -b sf-from-feat -- <path> feat` returned 0 and put `sf-from-feat` at
///   `b2e6972`, i.e. at `feat` and *not* at HEAD. Before this slot existed the panel could
///   only offer "branch off whatever HEAD happens to be here", which is not what the log's
///   "create branch from this commit" action means.
/// * The name of a new branch goes through the ref rules; its start point does not (see
///   [`WorktreeAddShape::NewBranch`]). The checked-out revision and the detach target do,
///   which is stricter than git's rev grammar but keeps one field-level error for the
///   dialog. Measured fallback if a bad rev reaches git anyway:
///   `fatal: invalid reference: -evil`, rc 128, no directory created -- the start point is
///   resolved before anything is written.
/// * The path and the name are checked *before anything spawns*, and in that order:
///   `--` is measurably insufficient for `worktree add` because git creates the branch
///   before it re-parses the positional, so a leading dash in the path performs a partial
///   mutation.
/// * `run_hooks = false` prepends the global option `-c core.hooksPath=`. Measured on
///   git 2.56: with that override the worktree is still created (rc 0) but the
///   repository's `post-checkout` does not fire, while without it the hook runs. The
///   option has to precede the `worktree` subcommand because it is a git-level config
///   override, not a worktree flag.
///
/// `run_hooks` maps the existing global "Run Git hooks" setting (DESIGN.md 2.11.2, 2.11.2) onto the one
/// other spawn in the app that fires a hook. It is *not* a security control: a checkout
/// also applies `filter.*.smudge` from `.gitattributes`, which no config override
/// switches off, so the trust audit (2.13.2, whose executable keys include `filter.*`
/// and `core.hooksPath`) is what keeps an untrusted repository from running code here.
pub fn worktree_add_args<'a>(
    request: &WorktreeAdd<'a>,
) -> Result<Vec<&'a str>, WorktreeRequestError> {
    use WorktreeRequestError as Error;
    let location = |key: &'static str| Error::Location {
        key,
        value: request.path.to_string(),
    };
    validate_worktree_path(request.path).map_err(location)?;
    let shape = match request.shape {
        WorktreeAddShape::NewBranch { name, start_point } => {
            validate_worktree_branch(name).map_err(|key| Error::BranchName {
                key,
                value: name.to_string(),
            })?;
            // Emitted after `--`, so no ref validation is needed for the safety of it.
            ("branch", Some(name), start_point)
        }
        WorktreeAddShape::Checkout { revision } => {
            validate_worktree_branch(revision).map_err(|key| Error::StartPoint {
                key,
                value: revision.to_string(),
            })?;
            ("checkout", None, Some(revision))
        }
        WorktreeAddShape::Detached { revision } => {
            if let Some(target) = revision {
                validate_worktree_branch(target).map_err(|key| Error::StartPoint {
                    key,
                    value: target.to_string(),
                })?;
            }
            ("detached", None, revision)
        }
    };
    let (_, name, revision) = shape;

    let mut args: Vec<&'a str> = Vec::new();
    if !request.run_hooks {
        args.extend_from_slice(&DISABLE_HOOKS_OPTION);
    }
    args.push("worktree");
    args.push("add");
    if matches!(request.shape, WorktreeAddShape::Detached { .. }) {
        args.push("--detach");
    }
    if let Some(name) = name {
        args.push("-b");
        args.push(name);
    }
    args.push("--");
    args.push(request.path);
    // The single positional. For a creation request it is the start point; for the other
    // two it is the revision itself. `Detached { revision: None }` emits nothing, which
    // is git's "detach at HEAD" -- the one case where an absent revision is the intent.
    if let Some(revision) = revision {
        args.push(revision);
    }
    Ok(args)
}

/// Builds the argument vector for `git worktree remove`.
///
/// `--force` is the only force form ever emitted. Measured on git 2.56: a single
/// `--force` still refuses a *locked* tree (`cannot remove a locked working
/// tree … use 'remove -f -f' to override or unlock first`), and that refusal is the
/// lock's entire purpose -- a second force would defeat it, so unlocking stays its
/// own confirmed action rather than a checkbox on a delete dialog.
pub fn worktree_remove_args(path: &str, force: bool) -> Result<Vec<&str>, WorktreeRequestError> {
    validate_existing_worktree_path(path).map_err(|key| WorktreeRequestError::Location {
        key,
        value: path.to_string(),
    })?;
    let mut args: Vec<&str> = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push("--");
    args.push(path);
    Ok(args)
}

/// Classifies a failed `git worktree …` from its stderr (2.10.4 error mapping:
/// every failure needs a message and an action, not a raw exit code).
///
/// Markers are lowercased git text, measured on git 2.56 in this workspace:
/// dirty removal, locked removal, unknown path, occupied branch, re-lock, and the
/// option-parsing escape hatch that [`validate_worktree_path`] is meant to close
/// (kept as a defence in depth -- a marker string git prints for a reason we did
/// not predict must still produce an actionable message).
pub fn classify_worktree_error(stderr_lower: &str) -> (&'static str, &'static str) {
    if stderr_lower.contains("contains modified or untracked files") {
        ("E_WORKTREE_DIRTY", "worktree.dirty")
    } else if stderr_lower.contains("cannot remove a locked working tree") {
        ("E_WORKTREE_LOCKED", "worktree.locked")
    } else if stderr_lower.contains("already locked") {
        ("E_WORKTREE_LOCKED", "worktree.already_locked")
    } else if stderr_lower.contains("not locked") {
        ("E_WORKTREE_NOT_LOCKED", "worktree.not_locked")
    } else if stderr_lower.contains("is already used by worktree") {
        ("E_WORKTREE_BRANCH_IN_USE", "worktree.branch_in_use")
    } else if stderr_lower.contains("already registered") {
        ("E_WORKTREE_EXISTS", "worktree.already_registered")
    } else if stderr_lower.contains("is not a working tree") {
        ("E_WORKTREE_MISSING", "worktree.not_a_worktree")
    } else if stderr_lower.contains("a branch named")
        // The whole branch-name-exists family must beat the generic arm below:
        // git 2.56 prints `a branch named 'x' already exists` for the direct
        // collision, and `cannot lock ref 'refs/heads/feat/x': 'refs/heads/feat'
        // exists; cannot create 'refs/heads/feat/x'` (measured) for the nested
        // D/F collision; older git phrased the first as `the branch 'x' already
        // exists`. All three mean "the *branch* name is taken", which the dialog
        // answers by offering the existing branch — reporting a path collision
        // instead would send the user to the wrong field.
        || stderr_lower.contains("the branch '")
        || stderr_lower.contains("cannot lock ref")
    {
        ("E_WORKTREE_BRANCH_EXISTS", "worktree.branch_exists")
    } else if stderr_lower.contains("already exists") {
        ("E_WORKTREE_PATH_EXISTS", "worktree.path_exists")
    } else if stderr_lower.contains("invalid reference") || stderr_lower.contains("not a valid") {
        ("E_INVALID_REF", "refname.invalid")
    } else if stderr_lower.contains("unknown switch") {
        ("E_WORKTREE_PATH_REJECTED", "worktree.path_rejected")
    } else {
        ("E_GIT_FAILED", "worktree.failed")
    }
}

/// Whether a working copy has anything the user has not committed.
///
/// Three states because "no changes" and "no answer" are different claims, and a
/// badge that confuses them is a data-loss risk: telling a user a tree is clean when
/// the scan failed invites them to delete the directory ("Remove" is one click below
/// the badge) and throw away uncommitted work. Measured refusal shapes that must land
/// in [`Self::Unknown`] rather than [`Self::Clean`]: a working-copy directory that
/// vanished (rc 128 in 8.8 ms, `.tmp/m50-wtdirty/probe2.log`) and a bare repository
/// (rc 128 in 8.5 ms, `.tmp/m50-wtdirty/probe3.log`) — both fail *fast*, so treating a
/// failure as "clean" would also be the cheapest wrong answer available.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorktreeDirtiness {
    /// The scan finished and the working copy matches HEAD and the index, with no
    /// untracked files.
    Clean,
    /// The scan finished and found at least one change: staged, unstaged or untracked.
    Dirty,
    /// The scan could not answer, or was never run. The reason lives in the row's own
    /// structural flags (`bare`, `prunable`) or in the response's `unscanned` count,
    /// never invented here.
    Unknown,
}

/// The budget the whole dirty scan is held to, in milliseconds.
///
/// Inherited from DESIGN.md 3 「增量 status … < 300ms」: the badges appear inside a
/// panel refresh, and the design already decided that a user-visible status refresh
/// must not take longer than that. The alternative anchor — the 2 s full-status budget
/// — was rejected: it prices a *100 000-file* repository scan, and spending it to
/// decorate a sidebar would make the badge the slowest thing in the panel.
pub const DIRTY_SCAN_BUDGET_MS: u64 = 300;

/// Measured cost of one scan, rounded up to a whole millisecond.
///
/// `.tmp/m50-wtdirty/probe4.log`, git 2.56.0.windows.2, ten linked worktrees of 2 000
/// files each, each measured on its **first** scan (cold: no stat cache, empty OS page
/// cache for that directory): 585 ms for ten scans run serially, i.e. 58.5 ms each.
/// The same ten a second time cost 19.9 ms each, which is why the cold figure is the
/// one used here — the panel is opened once per session and must not be the thing the
/// user waits for.
///
/// Deliberately *not* the parallel figure (the same ten under a four-thread pool
/// finished in 30 ms of wall time): the port scans serially, see
/// [`crate::ports::GitWorktree::dirtiness`].
pub const DIRTY_SCAN_COLD_MS_PER_WORKTREE: u64 = 60;

/// The most working copies one dirty-scan call will open.
///
/// Derived, not chosen: `DIRTY_SCAN_BUDGET_MS / DIRTY_SCAN_COLD_MS_PER_WORKTREE` =
/// 300 / 60 = 5, floored because a budget that is *overrun* is not a budget. Locked by
/// [`tests::dirty_scan_cap_is_the_budget_divided_by_the_measured_cost`] so the number
/// cannot drift away from either input.
///
/// Five is not a squeeze in practice: the current tab is never scanned (its dirt
/// already exists in the snapshot, see [`plan_dirty_scan`]) and bare/prunable rows are
/// skipped, so a session badges up to six working copies. A repository with more
/// parallel trees than that is a build farm, and in a build farm the honest answer is
/// "not scanned" — see [`DirtyScanPlan::over_budget`].
pub const WORKTREE_DIRTY_SCAN_CAP: usize =
    (DIRTY_SCAN_BUDGET_MS / DIRTY_SCAN_COLD_MS_PER_WORKTREE) as usize;

/// A zero cap would mean the feature silently never runs, and the floor below
/// one would turn the division into zero for any budget under one scan's cost.
const _: () = assert!(
    WORKTREE_DIRTY_SCAN_CAP >= 1,
    "a zero cap means the dirty scan silently never runs"
);

/// The budget must cover at least one cold scan, or the integer division above
/// floors the cap to zero for every repository.
const _: () = assert!(
    DIRTY_SCAN_BUDGET_MS >= DIRTY_SCAN_COLD_MS_PER_WORKTREE,
    "a budget under one scan's cost divides the cap down to zero"
);

/// What one row of a listing will contribute to the dirty column.
///
/// A *decision per row* rather than a set of paths plus counters, for two reasons that both
/// turned out to matter. First, the panel needs an answer for **every** row, including the
/// rows that are deliberately not scanned; a "targets" list answers four rows and leaves the
/// panel to re-derive the other two from row flags — which puts the safety rule ("a row with
/// no working copy must not look clean") in a second language the wire gate cannot check, and
/// leaves two wire states unreachable. Second, a target list plus counters can disagree with
/// itself: the counts are then derived by counting the decisions, so they cannot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirtyRowDecision {
    /// Open one status scan for this working copy.
    Scan,
    /// The row the tab is showing: answer from the already-loaded snapshot instead of a
    /// second scan. Saves a spawn *and* keeps the badge and the Changes view in the same
    /// window from ever disagreeing.
    FromSnapshot,
    /// Nothing to scan: bare (no checkout at all) or prunable (broken gitdir link). Both
    /// measurably exit 128, so scanning is a guaranteed failure per row.
    NoWorkingCopy,
    /// Readable, but the cost cap was spent on earlier rows. Non-zero counts must be
    /// disclosed by the panel: a silently missing badge reads as "clean" to everyone who has
    /// ever used a sidebar.
    OverBudget,
}

/// The per-row outcome of the dirty-scan policy, index-aligned with the listing it was
/// planned from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirtyScanPlan {
    pub decisions: Vec<DirtyRowDecision>,
}

impl DirtyScanPlan {
    /// Readable rows the cap dropped. See [`DirtyRowDecision::OverBudget`].
    ///
    /// The only aggregate the plan exposes, because it is the only one the wire needs: the
    /// rows themselves already say *why* each of them is not a badge, so a second counter for
    /// "no working copy" would be a number that can only ever disagree with them.
    pub fn over_budget(&self) -> usize {
        self.decisions
            .iter()
            .filter(|decision| **decision == DirtyRowDecision::OverBudget)
            .count()
    }
}

/// Decide what each row of one listing will say. Pure, so the whole skip/truncate policy is
/// covered by unit tests instead of by a repository fixture nobody scans twice.
///
/// `current_path` is the session root spelled the way git spells its own paths
/// ([`same_worktree_path`] does the comparison); pass an empty string when no row is
/// current, which simply scans everything the cap allows.
pub fn plan_dirty_scan(entries: &[WorktreeEntry], current_path: &str, cap: usize) -> DirtyScanPlan {
    let mut decisions = Vec::with_capacity(entries.len());
    let mut scanned = 0usize;
    for entry in entries {
        let decision = if entry.bare || entry.is_prunable() {
            DirtyRowDecision::NoWorkingCopy
        } else if !current_path.is_empty() && same_worktree_path(&entry.path, current_path) {
            // Checked before the cap on purpose: the snapshot costs no spawn, so the row the
            // user is looking at is badged whatever else the budget decided.
            DirtyRowDecision::FromSnapshot
        } else if scanned < cap {
            scanned += 1;
            DirtyRowDecision::Scan
        } else {
            DirtyRowDecision::OverBudget
        };
        decisions.push(decision);
    }
    DirtyScanPlan { decisions }
}

/// True when a `status --porcelain` stream contains at least one change record.
///
/// This is a **one-bit test and must never be used to count rows**, which is what makes
/// it tolerant: any byte that is not a NUL or line ending can only come from a record,
/// whatever the format's record shape happens to be. Counting would need the real
/// grammar — v1 `-z` writes two NULs for a rename/copy record (`XY <orig>\0<path>\0`),
/// and git adds record shapes without bumping a format version.
///
/// The empty-answer case matters more than it looks: `--porcelain=v1` prints *nothing*
/// for a clean tree (measured, `.tmp/m50-wtdirty/probe6.log` A1: `rc=0 out=b''`), which
/// is exactly why the dirty scan cannot reuse the main lane's `--porcelain=v2` call —
/// v2 always leads with `# branch.oid` / `# branch.head` header lines, so "output is
/// non-empty" would report every worktree on a branch as dirty.
pub fn status_output_has_rows(output: &[u8]) -> bool {
    output
        .iter()
        .any(|byte| !matches!(byte, b'\0' | b'\n' | b'\r' | b' ' | b'\t'))
}

/// Fold one scan's outcome into the tri-state.
///
/// A failure wins over whatever it printed: git writes partial porcelain to stdout and
/// the fatal to stderr on the same run when the tree is half-scannable, and "the scan
/// did not complete" is the only honest answer for a badge that sits next to a delete
/// button.
pub fn dirty_state_from_status(success: bool, output: &[u8]) -> WorktreeDirtiness {
    if !success {
        return WorktreeDirtiness::Unknown;
    }
    if status_output_has_rows(output) {
        WorktreeDirtiness::Dirty
    } else {
        WorktreeDirtiness::Clean
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "worktree /repo/main\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\nbranch refs/heads/master\n\nworktree /repo/wt1\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\nbranch refs/heads/branch1\n\nworktree /repo/wt2\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\ndetached\nlocked\n\nworktree /repo/wt3\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\nbranch refs/heads/branch3\nprunable gitdir file points to non-existent location\n\n";

    #[test]
    fn parses_every_measured_marker_shape() {
        let entries = parse_worktree_list(SAMPLE);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].path, "/repo/main");
        assert_eq!(
            entries[0].checked_out_branch(),
            Some("master"),
            "index 0 is the main working copy"
        );
        assert_eq!(entries[1].checked_out_branch(), Some("branch1"));
        assert!(entries[2].detached);
        assert_eq!(entries[2].locked, Some(None), "locked without a reason");
        assert_eq!(
            entries[3].prunable.as_deref(),
            Some("gitdir file points to non-existent location")
        );
        assert!(entries[3].is_prunable());
        assert!(!entries[0].is_locked());
    }

    #[test]
    fn bare_repository_has_no_head_and_stays_distinct_from_detached() {
        let entries = parse_worktree_list("worktree /srv/bare.git\nbare\n\n");
        assert_eq!(entries.len(), 1);
        assert!(entries[0].bare);
        assert!(!entries[0].detached, "git prints `bare` alone");
        assert_eq!(entries[0].head, None);
        assert_eq!(entries[0].checked_out_branch(), None);
    }

    #[test]
    fn prunable_without_a_reason_is_still_prunable_and_invents_no_text() {
        let entries = parse_worktree_list(
            "worktree /repo/wt\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\nprunable\n\n",
        );
        assert!(entries[0].is_prunable());
        assert_eq!(entries[0].prunable.as_deref(), Some(""));
    }

    #[test]
    fn locked_reason_survives_and_is_distinct_from_plain_lock() {
        let entries = parse_worktree_list(
            "worktree /repo/wt\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\nlocked keep for CI\n\n",
        );
        assert_eq!(
            entries[0].locked.as_ref().map(Option::as_deref),
            Some(Some("keep for CI"))
        );
    }

    #[test]
    fn detached_head_during_an_operation_is_not_offered_as_a_branch() {
        // git prints `branch <sha>` while HEAD sits on a raw commit (bisect,
        // rebase); exposing that as a branch name offers a checkout that cannot
        // be described as a branch.
        let entries = parse_worktree_list(
            "worktree /repo/wt\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\nbranch 3547803663b55675bc0e46e276f06baa252bb2b1\ndetached\n\n",
        );
        assert_eq!(entries[0].checked_out_branch(), None);
        assert!(
            entries[0].branch.is_some(),
            "the raw value is kept for detail"
        );
    }

    #[test]
    fn occupied_branch_lookup_uses_the_short_name() {
        let entries = parse_worktree_list(SAMPLE);
        assert!(entries[1].occupies("branch1"));
        assert!(!entries[1].occupies("master"));
        assert!(!entries[2].occupies("branch1"), "detached occupies nothing");
    }

    #[test]
    fn quoted_paths_are_recovered() {
        let entries = parse_worktree_list(
            "worktree \"/repo/we\\\"ird/x\"\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\n\n",
        );
        assert_eq!(entries[0].path, "/repo/we\"ird/x");
    }

    #[test]
    fn unquoted_path_beginning_with_a_quote_stays_verbatim() {
        let entries = parse_worktree_list(
            "worktree \"/repo/legacy\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\n\n",
        );
        assert_eq!(entries[0].path, "\"/repo/legacy");
    }

    #[test]
    fn unknown_markers_are_ignored_not_fatal() {
        // git adds markers without bumping a format version; a strict parser turns
        // a git upgrade into an empty panel.
        let entries = parse_worktree_list(
            "worktree /repo/main\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\nbranch refs/heads/main\nsomefuturemarker whatever\n\n",
        );
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].checked_out_branch(), Some("main"));
    }

    #[test]
    fn missing_trailing_blank_line_still_yields_the_last_block() {
        let entries = parse_worktree_list(
            "worktree /a\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\n\nworktree /b\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\n",
        );
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1].path, "/b");
    }

    #[test]
    fn windows_paths_with_forward_slashes_are_kept_verbatim() {
        let entries = parse_worktree_list(
            "worktree C:/Users/dev/src/wt1\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\nbranch refs/heads/x\n\n",
        );
        assert_eq!(entries[0].path, "C:/Users/dev/src/wt1");
    }

    #[test]
    fn option_shaped_path_is_refused_before_git_runs() {
        assert_eq!(
            validate_worktree_path("-evil"),
            Err("worktree.path_leading_dash")
        );
        assert_eq!(validate_worktree_path(""), Err("worktree.path_empty"));
        assert_eq!(validate_worktree_path("a\nb"), Err("worktree.path_invalid"));
        // The documented escape hatch for a directory that really starts with a
        // dash, and the ordinary cases.
        assert_eq!(validate_worktree_path("./-evil"), Ok(()));
        assert_eq!(validate_worktree_path("../wt1"), Ok(()));
        assert_eq!(validate_worktree_path("we ird"), Ok(()));
    }

    #[test]
    fn a_path_inside_the_admin_directory_is_refused() {
        // Measured: git itself accepts all three of these and leaves the caller
        // with a worktree no listing-based tool expects to find.
        assert_eq!(
            validate_worktree_path(".git/sub"),
            Err("worktree.path_in_git_dir")
        );
        assert_eq!(
            validate_worktree_path("/repo/.git\\wt"),
            Err("worktree.path_in_git_dir")
        );
        assert_eq!(
            validate_worktree_path("../sibling/.git/x"),
            Err("worktree.path_in_git_dir")
        );
        // Only an exact component counts: a bare `.git` file, a dotted name and a
        // suffix are all ordinary directories a worktree may legitimately live in.
        assert_eq!(validate_worktree_path(".gitignore"), Ok(()));
        assert_eq!(validate_worktree_path("repo.git/wt"), Ok(()));
        assert_eq!(validate_worktree_path(".githooks/pre-commit"), Ok(()));
    }

    #[test]
    fn worktree_branch_follows_the_ref_rules() {
        assert_eq!(validate_worktree_branch("feature/x"), Ok(()));
        assert_eq!(
            validate_worktree_branch("-x"),
            Err("refname.leading_dash"),
            "a branch beginning with a dash is created before the path fails"
        );
    }

    /// Test helper: the argv for one shape, with the path fixed so each case reads as
    /// the shape alone.
    fn add_args<'a>(path: &'a str, shape: WorktreeAddShape<'a>, run_hooks: bool) -> Vec<&'a str> {
        worktree_add_args(&WorktreeAdd {
            path,
            shape,
            run_hooks,
        })
        .unwrap()
    }

    #[test]
    fn add_puts_the_revision_after_the_separator() {
        // Measured: a revision placed before `--` is parsed as an option
        // (`add <path> -- -x` is `unknown switch 'e'`), while after it git resolves it
        // as data. The `--detach` flag is git's, and goes with the other flags.
        assert_eq!(
            add_args(
                "../wt-a",
                WorktreeAddShape::Detached {
                    revision: Some("HEAD")
                },
                true
            ),
            ["worktree", "add", "--detach", "--", "../wt-a", "HEAD"]
        );
        assert_eq!(
            add_args(
                "../wt-a",
                WorktreeAddShape::Checkout {
                    revision: "origin/main"
                },
                true
            ),
            ["worktree", "add", "--", "../wt-a", "origin/main"]
        );
        // Detaching with no revision is the one shape whose absent revision is the
        // intent: git detaches at this worktree's HEAD.
        assert_eq!(
            add_args(
                "../wt-a",
                WorktreeAddShape::Detached { revision: None },
                true
            ),
            ["worktree", "add", "--detach", "--", "../wt-a"]
        );
    }

    #[test]
    fn add_keeps_the_new_branch_name_before_the_separator() {
        assert_eq!(
            add_args(
                "../wt-b",
                WorktreeAddShape::NewBranch {
                    name: "feat",
                    start_point: None
                },
                true
            ),
            ["worktree", "add", "-b", "feat", "--", "../wt-b"]
        );
        // With no start point the name appears exactly once: a second positional would
        // make git check that revision out instead of the new branch.
        assert_eq!(
            add_args(
                "../wt-b",
                WorktreeAddShape::NewBranch {
                    name: "feat",
                    start_point: None
                },
                true
            )
            .iter()
            .filter(|arg| **arg == "feat")
            .count(),
            1
        );
    }

    #[test]
    fn a_new_branch_can_start_at_a_revision_that_is_not_head() {
        // Measured on git 2.56 (`main` at f2b9ee3, `feat` at b2e6972):
        // `worktree add -b sf-from-feat -- ../sf2 feat` returned 0 and put the new branch
        // at b2e6972, i.e. at `feat`. The ordering below is what that command is.
        assert_eq!(
            add_args(
                "../sf2",
                WorktreeAddShape::NewBranch {
                    name: "sf-from-feat",
                    start_point: Some("feat")
                },
                true
            ),
            [
                "worktree",
                "add",
                "-b",
                "sf-from-feat",
                "--",
                "../sf2",
                "feat"
            ]
        );
        // A start point is a revision, not a ref to create, so the arithmetic forms the
        // ref rules refuse are passed through for git to resolve. Refusing them here would
        // remove a capability the user can already use on the command line.
        assert_eq!(
            add_args(
                "../wt",
                WorktreeAddShape::NewBranch {
                    name: "fix",
                    start_point: Some("HEAD~2")
                },
                true
            ),
            ["worktree", "add", "-b", "fix", "--", "../wt", "HEAD~2"]
        );
    }

    #[test]
    fn skipping_hooks_prepends_the_config_override() {
        // Measured on git 2.56: `-c core.hooksPath= worktree add` creates the worktree
        // (rc 0) without running the repository's `post-checkout`; without the override the
        // hook fires. The override is a *global* option, so position is part of the
        // contract -- after the subcommand git would read it as the path.
        assert_eq!(
            add_args(
                "../wt-c",
                WorktreeAddShape::NewBranch {
                    name: "feat",
                    start_point: None
                },
                false
            ),
            [
                "-c",
                "core.hooksPath=",
                "worktree",
                "add",
                "-b",
                "feat",
                "--",
                "../wt-c"
            ]
        );
        // The default shape stays free of the override: an empty `core.hooksPath` would
        // also silence hooks a *user* installed globally, which is not what "skip this
        // repository's hooks" would mean if the setting were ever inverted.
        assert_eq!(
            add_args(
                "../wt-c",
                WorktreeAddShape::NewBranch {
                    name: "feat",
                    start_point: None
                },
                true
            ),
            ["worktree", "add", "-b", "feat", "--", "../wt-c"]
        );
    }

    #[test]
    fn every_input_slot_is_checked_before_anything_spawns() {
        use WorktreeRequestError as Error;
        let shape = WorktreeAddShape::NewBranch {
            name: "feat",
            start_point: None,
        };
        assert_eq!(
            worktree_add_args(&WorktreeAdd {
                path: "-evil",
                shape,
                run_hooks: true
            }),
            Err(Error::Location {
                key: "worktree.path_leading_dash",
                value: "-evil".to_string()
            }),
            "path is checked first, because git creates the branch before it re-parses the path"
        );
        assert_eq!(
            worktree_add_args(&WorktreeAdd {
                path: "../wt",
                shape: WorktreeAddShape::NewBranch {
                    name: "bad..name",
                    start_point: None
                },
                run_hooks: true
            }),
            Err(Error::BranchName {
                key: "refname.double_dot",
                value: "bad..name".to_string()
            })
        );
        // The checked-out revision keeps the strict ref check (it is what the dialog's
        // branch field offers), so a leading dash never reaches git as an argument.
        assert_eq!(
            worktree_add_args(&WorktreeAdd {
                path: "../wt",
                shape: WorktreeAddShape::Checkout { revision: "-x" },
                run_hooks: true
            }),
            Err(Error::StartPoint {
                key: "refname.leading_dash",
                value: "-x".to_string()
            })
        );
    }

    #[test]
    fn the_illegal_request_shapes_cannot_be_built() {
        // The shapes the previous builder refused at runtime are absent from the type:
        // `NewBranch` has a mandatory name, `--detach` cannot coexist with `-b`, and every
        // variant says what it checks out, so plain `worktree add <path>` -- which silently
        // invents a branch named after the directory basename (measured) -- has no
        // representation. Each shape below is also asserted to emit exactly one revision
        // positional: a shape that leaked its name *and* its start point when none was
        // asked for would be the same guessing bug in a new costume.
        let created = WorktreeAdd {
            path: "../wt",
            shape: WorktreeAddShape::NewBranch {
                name: "feat",
                start_point: None,
            },
            run_hooks: true,
        };
        assert_eq!(
            worktree_add_args(&created).unwrap(),
            ["worktree", "add", "-b", "feat", "--", "../wt"]
        );
        assert_eq!(
            worktree_add_args(&WorktreeAdd {
                path: "../wt",
                shape: WorktreeAddShape::NewBranch {
                    name: "feat",
                    start_point: Some("main")
                },
                run_hooks: true
            })
            .unwrap(),
            ["worktree", "add", "-b", "feat", "--", "../wt", "main"]
        );
        assert_eq!(
            worktree_add_args(&WorktreeAdd {
                path: "../wt",
                shape: WorktreeAddShape::Checkout { revision: "feat" },
                run_hooks: true
            })
            .unwrap(),
            ["worktree", "add", "--", "../wt", "feat"]
        );
    }

    #[test]
    fn a_refused_request_carries_the_field_the_panel_marks() {
        use WorktreeRequestError as Error;
        assert_eq!(
            Error::Location {
                key: "worktree.path_empty",
                value: String::new()
            }
            .code(),
            "E_WORKTREE_PATH_INVALID"
        );
        assert_eq!(
            Error::BranchName {
                key: "refname.empty",
                value: String::new()
            }
            .code(),
            "E_INVALID_REF"
        );
        assert_eq!(
            Error::StartPoint {
                key: "refname.empty",
                value: String::new()
            }
            .code(),
            "E_INVALID_REF",
            "a bad revision is the same class of user error as a bad branch name"
        );
        assert_eq!(
            Error::BranchName {
                key: "refname.empty",
                value: String::new()
            }
            .message_key(),
            "refname.empty",
            "the user still reads the ref rule, not a generic message"
        );
        assert_eq!(
            Error::StartPoint {
                key: "refname.leading_dash",
                value: "-x".to_string()
            }
            .value(),
            "-x",
            "the task centre's detail line names the value that was refused, not the path"
        );
        assert_eq!(
            Error::Location {
                key: "worktree.path_leading_dash",
                value: "-evil".to_string()
            }
            .value(),
            "-evil"
        );
    }

    #[test]
    fn remove_uses_a_single_force_and_a_separator() {
        use WorktreeRequestError as Error;
        assert_eq!(
            worktree_remove_args("../wt", false).unwrap(),
            ["worktree", "remove", "--", "../wt"]
        );
        assert_eq!(
            worktree_remove_args("../wt", true).unwrap(),
            ["worktree", "remove", "--force", "--", "../wt"]
        );
        assert_eq!(
            worktree_remove_args("", false),
            Err(Error::Location {
                key: "worktree.path_empty",
                value: String::new()
            }),
            "an empty path would resolve to the current directory"
        );
    }

    #[test]
    fn removal_accepts_a_registered_path_the_creator_would_have_refused() {
        // Recovery must stay possible for a registry entry this client would never have
        // created, so the removal check is strictly weaker than the creation check.
        assert_eq!(
            validate_worktree_path(".git/sub"),
            Err("worktree.path_in_git_dir")
        );
        assert_eq!(validate_existing_worktree_path(".git/sub"), Ok(()));
    }

    #[test]
    fn every_measured_failure_maps_to_its_own_key() {
        let cases = [
            (
                "fatal: '../wt1' contains modified or untracked files, use --force to delete it",
                ("E_WORKTREE_DIRTY", "worktree.dirty"),
            ),
            (
                "fatal: cannot remove a locked working tree, lock reason: keep for CI",
                ("E_WORKTREE_LOCKED", "worktree.locked"),
            ),
            ("fatal: '../wt2' is already locked", ("E_WORKTREE_LOCKED", "worktree.already_locked")),
            (
                "fatal: '../wt2' is not locked",
                ("E_WORKTREE_NOT_LOCKED", "worktree.not_locked"),
            ),
            (
                "fatal: 'b7' is already used by worktree at 'C:/repo/wt7'",
                ("E_WORKTREE_BRANCH_IN_USE", "worktree.branch_in_use"),
            ),
            (
                "fatal: '../nope' is not a working tree",
                ("E_WORKTREE_MISSING", "worktree.not_a_worktree"),
            ),
            (
                "fatal: a branch named 'noStart' already exists",
                ("E_WORKTREE_BRANCH_EXISTS", "worktree.branch_exists"),
            ),
            (
                "error: the branch 'feat/x' already exists",
                ("E_WORKTREE_BRANCH_EXISTS", "worktree.branch_exists"),
            ),
            (
                "fatal: cannot lock ref 'refs/heads/feat/x': 'refs/heads/feat' exists; cannot create 'refs/heads/feat/x'",
                ("E_WORKTREE_BRANCH_EXISTS", "worktree.branch_exists"),
            ),
            (
                "fatal: 'C:/repo/wt1' already exists",
                ("E_WORKTREE_PATH_EXISTS", "worktree.path_exists"),
            ),
            ("error: unknown switch `e'", ("E_WORKTREE_PATH_REJECTED", "worktree.path_rejected")),
        ];
        for (stderr, expected) in cases {
            let lower = stderr.to_lowercase();
            assert_eq!(classify_worktree_error(&lower), expected, "for {stderr}");
        }
        assert_eq!(
            classify_worktree_error("fatal: something new"),
            ("E_GIT_FAILED", "worktree.failed")
        );
    }

    #[test]
    fn every_worktree_code_is_mirrored_in_ports() {
        // Same contract as `errorscan::every_error_code_is_mirrored_in_ports`, for
        // the codes that are *not* `Diagnosis` arms: the worktree classifier mints
        // them from its own literals, so without this pin a rename here would ship a
        // code that `ports`, the locales and the UI switches never learned about.
        use crate::ports;

        let cases = [
            (
                classify_worktree_error("contains modified or untracked files").0,
                ports::E_WORKTREE_DIRTY,
            ),
            (
                classify_worktree_error("cannot remove a locked working tree").0,
                ports::E_WORKTREE_LOCKED,
            ),
            (
                classify_worktree_error("is already locked").0,
                ports::E_WORKTREE_LOCKED,
            ),
            (
                classify_worktree_error("is not locked").0,
                ports::E_WORKTREE_NOT_LOCKED,
            ),
            (
                classify_worktree_error("is already used by worktree at").0,
                ports::E_WORKTREE_BRANCH_IN_USE,
            ),
            (
                classify_worktree_error("already registered").0,
                ports::E_WORKTREE_EXISTS,
            ),
            (
                classify_worktree_error("is not a working tree").0,
                ports::E_WORKTREE_MISSING,
            ),
            (
                classify_worktree_error("a branch named 'x' already exists").0,
                ports::E_WORKTREE_BRANCH_EXISTS,
            ),
            (
                classify_worktree_error("'c:/repo/wt1' already exists").0,
                ports::E_WORKTREE_PATH_EXISTS,
            ),
            (
                classify_worktree_error("invalid reference").0,
                ports::E_INVALID_REF,
            ),
            (
                classify_worktree_error("unknown switch `e'").0,
                ports::E_WORKTREE_PATH_REJECTED,
            ),
            (
                classify_worktree_error("nothing recognised").0,
                ports::E_GIT_FAILED,
            ),
        ];
        for (emitted, published) in cases {
            assert_eq!(emitted, published);
        }

        // The self-name convention, restated here because these consts have no
        // `Diagnosis` arm to derive them from: a code is greppable from a log line
        // straight to its const only while value == name.
        let published = [
            (ports::E_WORKTREE_DIRTY, "E_WORKTREE_DIRTY"),
            (ports::E_WORKTREE_LOCKED, "E_WORKTREE_LOCKED"),
            (ports::E_WORKTREE_NOT_LOCKED, "E_WORKTREE_NOT_LOCKED"),
            (ports::E_WORKTREE_BRANCH_IN_USE, "E_WORKTREE_BRANCH_IN_USE"),
            (ports::E_WORKTREE_EXISTS, "E_WORKTREE_EXISTS"),
            (ports::E_WORKTREE_MISSING, "E_WORKTREE_MISSING"),
            (ports::E_WORKTREE_BRANCH_EXISTS, "E_WORKTREE_BRANCH_EXISTS"),
            (ports::E_WORKTREE_PATH_EXISTS, "E_WORKTREE_PATH_EXISTS"),
            (ports::E_WORKTREE_PATH_REJECTED, "E_WORKTREE_PATH_REJECTED"),
            (ports::E_WORKTREE_PATH_INVALID, "E_WORKTREE_PATH_INVALID"),
            (ports::E_INVALID_REF, "E_INVALID_REF"),
        ];
        for (value, name) in published {
            assert_eq!(value, name);
        }

        // The request validator's client-side codes, which no stderr produces. The
        // keys are the ones `validate_worktree_path` and `validate_ref_name` actually
        // return, because `check-i18n` reads every Rust string literal as a key the
        // engine can send: a made-up key here would demand copy for a sentence no
        // user can ever be shown (and would let a real key drift unnoticed).
        assert_eq!(
            WorktreeRequestError::Location {
                value: "x".into(),
                key: "worktree.path_invalid"
            }
            .code(),
            ports::E_WORKTREE_PATH_INVALID
        );
        assert_eq!(
            WorktreeRequestError::BranchName {
                value: "x".into(),
                key: "refname.invalid"
            }
            .code(),
            ports::E_INVALID_REF
        );
    }

    /// Builds a listing of `linked` linked worktrees under one main working copy, so
    /// the plan tests talk about counts rather than about hand-written blocks.
    fn listing(linked: usize) -> Vec<WorktreeEntry> {
        let mut text = String::from(
            "worktree /repo/main\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\n\
             branch refs/heads/master\n\n",
        );
        for index in 1..=linked {
            text.push_str(&format!(
                "worktree /repo/wt{index}\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\n\
                 branch refs/heads/wt{index}\n\n"
            ));
        }
        parse_worktree_list(&text)
    }

    #[test]
    fn dirty_scan_cap_is_the_budget_divided_by_the_measured_cost() {
        // The cap is only honest while both of its inputs still mean what the
        // measurement said. Re-deriving it here means a change to either constant moves
        // the cap, instead of a comment quietly claiming a number that is no longer true.
        // The zero-cap and floor guards are compile-time pins at the constant
        // (module scope).
        assert_eq!(
            WORKTREE_DIRTY_SCAN_CAP,
            (DIRTY_SCAN_BUDGET_MS / DIRTY_SCAN_COLD_MS_PER_WORKTREE) as usize
        );
    }

    #[test]
    fn plan_uses_the_snapshot_for_the_current_row_and_covers_the_rest() {
        let plan = plan_dirty_scan(&listing(4), "/repo/main", WORKTREE_DIRTY_SCAN_CAP);
        assert_eq!(
            plan.decisions,
            vec![
                DirtyRowDecision::FromSnapshot,
                DirtyRowDecision::Scan,
                DirtyRowDecision::Scan,
                DirtyRowDecision::Scan,
                DirtyRowDecision::Scan,
            ],
            "the row the user is looking at is badged from the snapshot it already has, not \
             from a second scan that could disagree with it, and the rest follow in git's own \
             listing order so badges fill top-down"
        );
        assert_eq!(plan.over_budget(), 0);
    }

    #[test]
    fn plan_reports_rows_dropped_by_the_cap() {
        // Six linked trees, one current, cap 5: the sixth must be *reported*, never
        // quietly missing — an absent badge reads as "clean".
        let plan = plan_dirty_scan(&listing(6), "/repo/main", WORKTREE_DIRTY_SCAN_CAP);
        assert_eq!(
            plan.decisions
                .iter()
                .filter(|d| **d == DirtyRowDecision::Scan)
                .count(),
            WORKTREE_DIRTY_SCAN_CAP
        );
        assert_eq!(plan.over_budget(), 1);
        assert_eq!(
            plan.decisions.last().copied(),
            Some(DirtyRowDecision::OverBudget),
            "the dropped row keeps its place in the plan; truncation happens to the budget, \
             never to the answer list"
        );
    }

    #[test]
    fn plan_skips_rows_with_no_readable_working_copy() {
        // Bare and prunable rows both measurably exit 128 on a status scan
        // (`.tmp/m50-wtdirty/probe3.log`, `.tmp/m50-wtdirty/probe2.log` for a vanished
        // directory); scanning them is a guaranteed failure per row.
        let entries = parse_worktree_list(
            "worktree /repo/main\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\n\n\
             worktree /repo/bare\nbare\n\n\
             worktree /repo/gone\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\n\
             prunable gitdir file points to non-existent location\n\n\
             worktree /repo/wt1\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\n\n",
        );
        let plan = plan_dirty_scan(&entries, "", WORKTREE_DIRTY_SCAN_CAP);
        assert_eq!(
            plan.decisions,
            vec![
                DirtyRowDecision::Scan,
                DirtyRowDecision::NoWorkingCopy,
                DirtyRowDecision::NoWorkingCopy,
                DirtyRowDecision::Scan,
            ]
        );
        // An empty session root means "no row is current", which must not be a path match
        // against everything — otherwise the first row silently loses its scan.
        assert!(!plan.decisions.contains(&DirtyRowDecision::FromSnapshot));
    }

    #[test]
    fn plan_matches_the_current_row_however_it_is_spelled() {
        // The session root arrives with backslashes on Windows while git prints forward
        // slashes; the current row is the one row that must never be scanned twice.
        let posix = plan_dirty_scan(&listing(2), "/repo/main", WORKTREE_DIRTY_SCAN_CAP);
        assert_eq!(
            posix.decisions,
            vec![
                DirtyRowDecision::FromSnapshot,
                DirtyRowDecision::Scan,
                DirtyRowDecision::Scan,
            ]
        );
        let windows = parse_worktree_list(
            "worktree C:/repo/main\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\n\n\
             worktree C:/repo/wt1\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\n\n",
        );
        let windows = plan_dirty_scan(&windows, r"c:\repo\main\", WORKTREE_DIRTY_SCAN_CAP);
        assert_eq!(
            windows.decisions,
            vec![DirtyRowDecision::FromSnapshot, DirtyRowDecision::Scan]
        );
    }

    #[test]
    fn plan_answers_every_row_it_was_given() {
        // The whole reason the plan is per-row instead of a target list: the caller zips the
        // decisions onto the listing, so a plan shorter than its input would drop rows from
        // the reply — and a row with no state in the reply is a row the panel has to guess.
        let entries = parse_worktree_list(
            "worktree /repo/main\nHEAD 3547803663b55675bc0e46e276f06baa252bb2b1\n\n\
             worktree /repo/bare\nbare\n",
        );
        for (current, cap) in [("", 0), ("", 99), ("/repo/main", 0), ("/repo/nope", 1)] {
            let plan = plan_dirty_scan(&entries, current, cap);
            assert_eq!(
                plan.decisions.len(),
                entries.len(),
                "current={current} cap={cap}"
            );
        }
        // Cap 0 is not a state the constants produce (`WORKTREE_DIRTY_SCAN_CAP` is asserted
        // to be at least 1); it is the input that proves the budget cannot empty the answer
        // list, which is the failure mode the cap is otherwise trusted not to cause.
        // `listing(3)` is four rows: main plus three linked.
        let exhausted = plan_dirty_scan(&listing(3), "", 0);
        assert_eq!(exhausted.over_budget(), 4);
        assert!(exhausted
            .decisions
            .iter()
            .all(|d| *d == DirtyRowDecision::OverBudget));
    }

    #[test]
    fn empty_porcelain_is_the_only_clean_answer() {
        // Measured (`.tmp/m50-wtdirty/probe6.log` A1): a clean tree prints nothing.
        assert_eq!(dirty_state_from_status(true, b""), WorktreeDirtiness::Clean);
        assert!(
            !status_output_has_rows(b""),
            "an all-NUL or whitespace tail is a terminator, not a record"
        );
        assert!(!status_output_has_rows(b"\0\0\n\r\n"));
    }

    #[test]
    fn any_record_shape_rouses_the_one_bit_test() {
        // Not a parser on purpose: v1 `-z` puts two NUL-separated fields into a
        // rename/copy record, and git adds record shapes without a format version bump.
        // Anything that can only come from a record must count as dirty, including a
        // path that is itself non-ASCII bytes (`-z` prints paths raw, unquoted).
        assert!(status_output_has_rows(b" M a.txt\0"));
        assert!(status_output_has_rows(b"R  \0"));
        assert!(status_output_has_rows(b"?? \xc3\xa4.txt\0"));
        assert_eq!(
            dirty_state_from_status(true, b"?? \xc3\xa4.txt\0"),
            WorktreeDirtiness::Dirty
        );
    }

    #[test]
    fn a_failed_scan_is_never_clean() {
        // The badge sits beside Remove. rc 128 for a vanished directory or a bare
        // repository is measured (`.tmp/m50-wtdirty/probe3.log`), and a partial listing
        // on stdout with a fatal on stderr is the same run — so the failure wins over
        // whatever bytes came out.
        assert_eq!(
            dirty_state_from_status(false, b""),
            WorktreeDirtiness::Unknown
        );
        assert_eq!(
            dirty_state_from_status(false, b" M a.txt\0"),
            WorktreeDirtiness::Unknown,
            "a half-scanned tree must not be reported as clean"
        );
    }
}
