//! 「取得此版本」 — restore one path out of one commit (DESIGN.md 2.11.4 文件历史
//! 「Get 指定版本」, 2.11.2 提交详情).
//!
//! The write itself is one command (`git restore --source=<commit> -- <pathspec>`,
//! see [`crate::ports::GitWrite::restore_from_commit`]) and it *replaces working tree
//! content*. That is the whole danger of this feature, and it is a different danger
//! from a branch checkout: a checkout can be undone from refs, this cannot. Measured
//! on git 2.56.0.windows.2, checking a path out of a commit moves no ref at all
//! (`status=[M  a.txt]` with the branch unchanged), so the ref-snapshot undo lane
//! (DESIGN.md 2.9.4) structurally has nothing to undo here. The engine therefore
//! protects this operation *before* it runs, which is what this module decides:
//!
//! 1. **Refuse** what git would destroy silently (unmerged stages, untracked files).
//! 2. **Name** the work that is about to be replaced and make the caller confirm it.
//! 3. **Park** that work in a stash entry when the user asks, so the promise of a
//!    second chance is durable instead of a Toast that expires.
//!
//! The classification lives here, away from the adapters, because it is a policy
//! question («is the user about to lose something?») rather than a git question, and
//! because both engines must give the same answer to the same repository state.
//! All measurements cited below are from `.tmp/verget/probe*.log` on git
//! 2.56.0.windows.2.

use super::argv::PATHSPEC_LITERAL;
use super::change::{Change, ChangeKind};
use super::checkout::{BlockReason, BlockedPath, CheckoutPlan};
use super::ids::{Oid, RepoPath};
use super::stash::StashPushRequest;

/// Prefix of the stash entry 「取得此版本」 parks away (DESIGN.md 2.11.4).
///
/// Same reasoning as [`super::checkout::SMART_STASH_PREFIX`]: git gives a stash entry
/// no operation identity, so the message is the only handle on "the entry we just
/// wrote", and a `stash push` that captures nothing creates no entry at all — a blind
/// pop would consume someone else's entry. ASCII because the message travels through a
/// shell on the system-git lane. Distinct from the Smart Checkout prefix on purpose:
/// the two lanes pop their own entries and must never claim each other's.
pub const VERSION_RESTORE_PREFIX: &str = "ai-git: get version from ";
/// Separates the abbreviated oid from the path count.
///
/// A named constant rather than a character in a `format!` for the same reason as the
/// prefix: this whole string is a label this module owns and other code matches its
/// tail. ASCII, and a glyph that can never appear inside an abbreviated oid or a path
/// count, so the two halves stay distinguishable when the entry is read back.
pub const VERSION_RESTORE_PATHS: &str = " @ ";

/// Width of the oid inside a parked stash message.
///
/// Not an independent choice: it is the hash abbreviation the DESIGN.md wireframes
/// render everywhere (`90463ffd` in the 5.5 log row and the file-history line), which
/// the UI encodes once as `shortHash` and the operation log encodes as
/// [`crate::app::oplog::UNDO_SUMMARY_HASH_LEN`]. A stash entry written by this feature
/// is read next to those same hashes and names the same commit, so a different width
/// would show one commit three ways. The domain layer cannot import the app layer
/// (DESIGN.md 4.12.2), so the number is restated here and those two comments are the
/// link — change the wireframe width and all three sites change together.
pub const SHORT_OID_LEN: usize = 8;

/// Builds the stash message for a parked 「取得此版本」.
///
/// Shape: `ai-git: get version from ab000000 @ 3 paths`.
///
/// The oid is abbreviated to the wireframe width on purpose (a stash list row is one
/// line, and the full 40 hex would push the useful part off-screen); the count is
/// included because the stash panel shows only the message, and "how much did I park
/// away?" has to be answerable from it — the file list itself lives in the entry, not in
/// the label. Pluralisation is in English like the neighbouring `WIP on <branch>` and
/// Smart Checkout labels: a stash message is a technical label read next to git's own
/// English wording, not application copy, and translating it would put locale-decided
/// text into a durable repository field.
pub fn version_restore_message(commit: &Oid, paths: usize) -> String {
    format!(
        "{VERSION_RESTORE_PREFIX}{}{VERSION_RESTORE_PATHS}{paths} {}",
        commit.short(SHORT_OID_LEN),
        if paths == 1 { "path" } else { "paths" }
    )
}

/// Does this stash entry belong to a 「取得此版本」? Matches the tail for the reason
/// [`super::checkout::is_smart_stash_message`] documents: git decorates the message it
/// is handed with a branch prefix, so equality can never hold.
pub fn is_version_restore_message(message: &str, marker: &str) -> bool {
    message.ends_with(marker)
}

/// What the chosen commit stores at one exact path.
///
/// The four answers exist because the user needs four different sentences, and because
/// two of them must be refused rather than reported as "not found":
///
/// * [`TreeEntry::Folder`] — a directory pathspec is not an error, it is a **subtree
///   replace**, and the two measured shapes are both worse than a refusal. Measured on git
///   2.56.0.windows.2:
///   - present in the source (`.tmp/verget/probe24.log` Y2): rc 0, and every tracked file
///     under it is rewritten from that commit (`sub/keep.txt` → `base-keep`) while
///     untracked files survive (`sub/new-here.txt` still there) — so the user gets a
///     silently half-old directory, which is the least explainable result git could
///     produce;
///   - absent from the source (`.tmp/verget/probe23.log` X4): rc 0 with *empty stderr* and
///     the whole subtree **deleted** (`status=[ D sub/s.txt]`).
///
///   One click on a tree row therefore either rewrites or erases a subtree, and there is
///   no git-side guard to lean on because git considers both cases success. Expanding the
///   directory into its files here is not the fix either: the selection would then carry
///   paths the user never named, and 「取得此版本」 on a folder is a different feature
///   (2.14.2 Compare) with its own confirmation.
/// * [`TreeEntry::Submodule`] — a gitlink has no content of its own; "this version" would
///   be a commit *pointer*. Measured (probe17 T7, and probe16 D4 for the case whose
///   object is missing) that a gitlink pathspec on the restore channel is either a silent
///   no-op or a "did not match" refusal, and it never creates the empty directory a user
///   would then have to explain. So this refusal buys two things rather than safety: the
///   caller gets one clear sentence instead of git's pathspec error taking the whole
///   multi-file selection down with it (probe17 T6 proves one bad pathspec fails every
///   path in the call), and the submodule lane keeps ownership of a pointer the user
///   should move deliberately.
///
/// A **symlink is deliberately absent** from this list, and that is a decision rather than an
/// omission. gix's `EntryMode::kind()` reports mode `120000` as its own `Link` kind, so a
/// native gix lane *could* answer "this is a symlink" where the CLI lane cannot: measured
/// (probe32-style fixture, `.tmp/verget/probe33.log` S1-S3) that `cat-file --batch-check`
/// answers a `120000` entry as plain `blob` — the type word describes the *object*, and a
/// symlink's object is a blob holding the target text. And `restore` treats it as an ordinary
/// restorable name (S4-S6: rc 0, empty stderr, the entry written, `status` clean). So a
/// `Symlink` arm would buy nothing on this operation's decision (a symlink is restorable,
/// like a file), while making the same repository answer two different sentences depending on
/// which lane served the read — the one inconsistency a user can never be talked out of.
///
/// If a future feature does need the distinction (2.14.2 Compare showing link targets, say),
/// it belongs to a richer read model with its own contract — not to widening this enum, whose
/// four arms are exactly the four sentences 「取得此版本」 can say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeEntry {
    Absent,
    File,
    Folder,
    Submodule,
}

impl TreeEntry {
    /// Copy used by the "that is not a file" refusal. Folder and submodule share one
    /// message because both mean "there is no single version of that name to take";
    /// naming which one it is would need a second key and change nothing the user does.
    ///
    /// The namespace is `restore.*`, deliberately *lowercase* and mirroring
    /// [`crate::domain::checkout::BlockReason`]'s `checkout.block.*`. The screen copy lives
    /// in the `fileHistory` namespace (that is where the dialog's sentences are), but an
    /// engine key has to survive the machine check in `ui/scripts/check-i18n.mjs`, whose
    /// harvest pattern requires a lowercase first namespace segment: `fileHistory.get.…`
    /// compiles, renders as a raw key and is **invisible to the gate** — the exact silent
    /// failure that file exists to catch (it records 17 keys that once shipped with no
    /// copy). Namespacing by the operation rather than by the dialog also keeps the key
    /// honest when the same refusal is reachable from the commit context menu (2.12).
    pub fn message_key(self) -> &'static str {
        match self {
            Self::Absent => "restore.missing_in_commit",
            Self::File | Self::Folder | Self::Submodule => "restore.not_a_file",
        }
    }
}

/// Reads the whole answer of one `git cat-file --batch-check -z` run.
///
/// `queries` is the byte-for-byte payload handed to git ([`batch_check_input`]), which is
/// what makes the answer attributable: git answers one record per input record in input
/// order (probe14 B1, probe15 C5), and `-z` guarantees a record means exactly what this
/// module wrote (probe31/probe32 — see [`BATCH_CHECK_ARGV`]). So the walk is driven by the
/// payload: consume the answer for query 1, then query 2, and the run is only accepted when
/// the last query's answer ends precisely at the last byte.
///
/// Returns one entry per *path* query, in the order of `paths`; the commit-existence probe
/// is consumed, not returned. Every unexpected shape — a payload carrying an unintended
/// record, an answer that is not the query it answers, an unknown type word, bytes left over
/// at the end — is a [`BatchCheckError`], never a guess. That strictness is the point: each
/// of these would otherwise turn "we could not look" into "this commit does not hold that
/// file", and the user acts on *that* sentence.
pub fn parse_batch_check(
    queries: &[u8],
    stdout: &[u8],
    paths: &[RepoPath],
) -> Result<Vec<TreeEntry>, BatchCheckError> {
    // Invariant 1, checked before anything is parsed: the payload must hold exactly one
    // probe plus one record per path. This is the engine's `RepoPath` guarantee being *used*
    // rather than trusted — a newline is legal in a git path name, so an empty or extra
    // record means the payload builder and the caller disagree about what was selected, and
    // no answer can be trusted after that.
    let records: Vec<&[u8]> = split_records(queries).collect();
    if records.len() != paths.len() + 1 {
        return Err(BatchCheckError::Desync);
    }
    if stdout.is_empty() {
        // An empty answer is not an empty *answer record*: git answers every query, so zero
        // bytes means the process produced nothing (killed, or a repository git could not
        // open at all). Reported as a short read, never as "all paths absent".
        return Err(BatchCheckError::Short {
            expected: records.len(),
            got: 0,
        });
    }
    let mut cursor = 0usize;
    let mut answers: Vec<TreeEntry> = Vec::with_capacity(paths.len());
    for (index, query) in records.iter().enumerate() {
        let answer = take_answer(stdout, &mut cursor, query, records.len(), index)?;
        if let BatchAnswer::Missing { echoed } = &answer {
            // Invariant 2: a not-found answer is the query echoed back verbatim plus
            // ` missing` (probe15 C3/C5). Where an answer *is* attributable, this proves it;
            // a found answer carries only the resolved object id (probe32 W3: the peel
            // answers with the commit's own oid, not the `<oid>^{commit}` text), so the
            // in-order walk above is what protects those records.
            if *echoed != *query {
                return Err(BatchCheckError::Desync);
            }
        }
        if index == 0 {
            match answer {
                BatchAnswer::Found { ty, .. } if ty != b"commit" => {
                    return Err(BatchCheckError::NotACommit);
                }
                BatchAnswer::Missing { .. } => return Err(BatchCheckError::UnknownCommit),
                BatchAnswer::Found { .. } => {}
            }
            continue;
        }
        answers.push(match answer {
            BatchAnswer::Missing { .. } => TreeEntry::Absent,
            BatchAnswer::Found { ty } => match ty {
                b"blob" => TreeEntry::File,
                b"tree" => TreeEntry::Folder,
                // Measured (probe17 T3): a gitlink answers `submodule`, so no second
                // command is needed to tell it apart from an absent path.
                b"submodule" => TreeEntry::Submodule,
                // `tag` is reachable when a caller passes a revspec this module did not
                // build (the probe line peels it, the path lines cannot) — refuse rather
                // than call a tag a file.
                other => return Err(BatchCheckError::UnknownType(other.to_vec())),
            },
        });
    }
    // Invariant 3: nothing left over after the last query's answer. Leftover bytes mean git
    // answered more than it was asked, so the payload and the answer disagree about the
    // selection size and the whole batch is untrustworthy.
    if cursor != stdout.len() {
        return Err(BatchCheckError::Extra);
    }
    Ok(answers)
}

/// Consumes the answer for `query` at `*cursor`, advancing it past that answer.
fn take_answer<'a>(
    stdout: &'a [u8],
    cursor: &mut usize,
    query: &[u8],
    expected: usize,
    index: usize,
) -> Result<BatchAnswer<'a>, BatchCheckError> {
    let rest = &stdout[*cursor..];
    // The not-found shape is tested first and wins, because it is matched rather than
    // recognised: the echo is *our* query plus ` missing` plus one terminator, so a name
    // containing a newline or a space or the word `blob` is handled by equality instead of
    // by hoping a heuristic survives it. Git echoes the query byte for byte (probe15 C3
    // measured this for non-ASCII, spaces, quotes, backslashes and a path called `missing`;
    // probe32 W7 for an embedded newline, whose echo spans two physical answer lines).
    let echo = query.len() + MISSING_WORD.len() + 2; // query + " " + "missing" + "\n"
    if rest.len() >= echo
        && rest[..query.len()] == *query
        && rest[query.len()] == b' '
        && rest[query.len() + 1..query.len() + 1 + MISSING_WORD.len()] == *MISSING_WORD
        && rest[echo - 1] == b'\n'
    {
        *cursor += echo;
        return Ok(BatchAnswer::Missing {
            echoed: &rest[..query.len()],
        });
    }
    // Otherwise the answer ends at the next newline: either a found record, which is
    // self-delimiting (`<oid> <type> [<size>]` — no byte of that shape may be a newline, so
    // it cannot swallow the next record), or an echo of some *other* query.
    let end = rest
        .iter()
        .position(|byte| *byte == b'\n')
        .ok_or(BatchCheckError::Short {
            expected,
            got: index,
        })?;
    let line = &rest[..end];
    *cursor += end + 1;
    if is_missing_shape(line) {
        // An echo this module did not ask for. Reporting it as a shape error would blame the
        // wrong thing: the answer is well-formed, it just belongs to another query, and the
        // caller's list and git's answers have drifted apart.
        return Ok(BatchAnswer::Missing { echoed: line });
    }
    parse_answer(line)
}

/// Whether an answer line has the `<query> missing` shape.
///
/// Only reached after the exact echo of *this* query failed to match, so it cannot
/// misclassify: a found record is `<oid> <type> [<size>]`, where the type is one of the
/// words in [`is_type_word`] and a size is all digits, so it can never end in ` missing`.
fn is_missing_shape(line: &[u8]) -> bool {
    line.len() > MISSING_WORD.len()
        && line.ends_with(MISSING_WORD)
        && line[line.len() - MISSING_WORD.len() - 1] == b' '
}

/// Why a `cat-file --batch-check` answer could not be trusted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BatchCheckError {
    /// The answers stopped before the queries did (git truncated, or the process died
    /// mid-write). `expected` counts every query including the probe; `got` counts what
    /// arrived.
    Short { expected: usize, got: usize },
    /// Bytes left over after the last query's answer, or an answer whose shape is neither
    /// `<oid> <type> [<size>]` nor the echo of a query. Both mean the answer is not the one
    /// this payload asked for.
    Extra,
    /// The payload does not hold exactly one probe plus one record per path, or a
    /// ` missing` line echoes something other than the query it should answer. Either way
    /// the positional mapping is lost, and a shifted mapping reports files the user never
    /// selected as absent.
    Desync,
    /// A type word outside `blob` / `tree` / `submodule` / `commit`.
    UnknownType(Vec<u8>),
    /// The probe line resolved but is not a commit object.
    NotACommit,
    /// The probe line did not resolve: `<rev>^{commit}` is the measured existence test
    /// (probe15 C2: a real oid answers `<oid> commit <size>`, `deadbeef^{commit}` answers
    /// `missing`), and without it an unresolvable commit would report *every* path absent.
    UnknownCommit,
}

/// One answer record of a `--batch-check` run.
enum BatchAnswer<'a> {
    /// `<oid> <type> [<size>]` — measured (probe15 line 17-18 of `.tmp/verget/probe15.log`)
    /// that a found path yields three fields and a *type-only* object (the commit probe)
    /// two, so the size field is optional rather than positional from the end.
    Found { ty: &'a [u8] },
    /// `<query> missing` — git echoes the whole query back.
    Missing { echoed: &'a [u8] },
}

/// `missing` as the word a not-found answer ends with.
const MISSING_WORD: &[u8] = b"missing";

fn parse_answer(line: &[u8]) -> Result<BatchAnswer<'_>, BatchCheckError> {
    let mut fields = line.split(|byte| *byte == b' ');
    let head = fields.next().unwrap_or_default();
    let ty = match fields.next() {
        Some(ty) => ty,
        None => return Err(BatchCheckError::Extra),
    };
    // A found answer is `<oid> <type>` or `<oid> <type> <size>` (probe14 B1, probe15 C2):
    // the type is the *second* field, so the size is optional rather than counted from the
    // end, and a fourth field means the line is not this shape at all.
    if head.is_empty() || !is_type_word(ty) {
        return Err(BatchCheckError::Extra);
    }
    match fields.next() {
        None => Ok(BatchAnswer::Found { ty }),
        Some(size)
            if !size.is_empty()
                && size.iter().all(u8::is_ascii_digit)
                && fields.next().is_none() =>
        {
            Ok(BatchAnswer::Found { ty })
        }
        _ => Err(BatchCheckError::Extra),
    }
}

/// The type words git 2.56 answers with on this channel.
///
/// Spelled out instead of "any second field" because an echoed query is free text: the
/// echo is normally caught by the exact match in [`take_answer`], but a malformed answer
/// must still not read a path named `x blob` as a found object of type `blob`.
///
/// `tag` is accepted here so the *probe* line can say what it actually found — a caller
/// that hands this lane an annotated tag oid gets [`BatchCheckError::NotACommit`] rather
/// than a shape error — while a path answered with `tag` still fails as
/// [`BatchCheckError::UnknownType`] (only the three words below describe something a path
/// in a tree can be).
fn is_type_word(field: &[u8]) -> bool {
    matches!(field, b"blob" | b"tree" | b"submodule" | b"commit" | b"tag")
}

/// Split a NUL-terminated payload into its query records.
///
/// Only the final terminator is dropped, never an interior empty record: git answers an
/// empty query (`<empty> missing`, probe32 W5), so filtering empties out would silently
/// shift every later answer while the payload still *looks* self-consistent. Keeping it
/// makes the count invariant in [`parse_batch_check`] fire instead.
fn split_records(payload: &[u8]) -> impl Iterator<Item = &[u8]> {
    let body = payload.strip_suffix(&[b'\0'][..]).unwrap_or(payload);
    body.split(|byte| *byte == b'\0')
}

/// Builds the stdin payload for one pre-flight: the commit probe first, then one
/// `<commit>:<path>` query per path, each terminated by NUL.
///
/// The probe line is `<commit>^{commit}`, which is how a caller tells "that commit does
/// not exist here" apart from "no path here exists in it": without it, an unborn or
/// garbage oid answers `missing` for all N paths, and the user is told the files were
/// never in the commit they just clicked (probe15 C2).
///
/// Every record carries its own terminator, including the last (git answers a final record
/// whose NUL is missing too — probe32 W4 — but a payload that relies on that is one
/// forgotten byte away from joining two records into one query, so the builder always
/// writes it).
pub fn batch_check_input(commit: &Oid, paths: &[RepoPath]) -> Vec<u8> {
    let mut input: Vec<u8> = Vec::with_capacity((paths.len() + 1) * 64);
    input.extend_from_slice(commit.to_hex().as_bytes());
    input.extend_from_slice(PEEL_TO_COMMIT);
    input.push(b'\0');
    for path in paths {
        input.extend_from_slice(commit.to_hex().as_bytes());
        input.push(b':');
        input.extend_from_slice(path.as_str().as_bytes());
        input.push(b'\0');
    }
    input
}

/// Rev syntax that resolves to a commit object or to nothing.
///
/// `^{}` would also peel, but to *any* object; `^{commit}` is the narrow form, measured
/// to answer `missing` for a made-up oid and `<oid> commit <size>` for a real one while
/// still peeling an annotated tag to its commit (probe15 C2/C4).
const PEEL_TO_COMMIT: &[u8] = b"^{commit}";

/// The subcommand for the pre-flight, as argv (queries go on stdin, never in argv).
///
/// `-z` frames the *input* as NUL-separated rather than line-separated. It is not a
/// stylistic choice: on the default channel git splits the payload itself, so a path whose
/// name contains a newline becomes two queries and gets two answers (probe31: three
/// intended queries, four answer lines). With `-z` the same payload is one query and one
/// answer (probe32 W3).
///
/// `-z` deliberately does **not** change the answer framing — answers stay
/// newline-terminated (probe32 W3/W7) — which is why [`parse_batch_check`] still re-joins a
/// ` missing` echo that spans several physical lines. The asymmetry is real, not a
/// misunderstanding of the flag: re-framing the input is what removes the whole
/// "one odd name fails an entire selection" failure class, and re-framing the output would
/// not have helped, because it is the *echo* of a newline-bearing name that carries the
/// newline (probe31 measured exactly that on the `-z` output).
pub const BATCH_CHECK_ARGV: [&str; 3] = ["cat-file", "--batch-check", "-z"];

/// Which of the requested paths the chosen commit actually holds.
///
/// operation gets, and it is an all-or-nothing one: measured, one call naming a
/// present path *and* an absent path exits 1 and writes **nothing**
/// (`staged_a=[]`, `a_now=a2` unchanged; probe6 L10 repeats it with the `:(literal)`
/// spelling). Validating up front therefore cannot leave a half-applied tree, and the
/// engine can report every unusable path at once instead of one per round trip.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RestoreTargets {
    /// Paths the commit holds as a blob, sorted and deduplicated. These are the only
    /// pathspecs ever sent, which also means git's directory expansion can never widen
    /// the write past what was validated.
    pub files: Vec<RepoPath>,
    /// Paths the commit does not hold at all, sorted and deduplicated.
    pub missing: Vec<RepoPath>,
    /// Paths the commit holds as something that is not a file (folder or submodule).
    pub not_files: Vec<RepoPath>,
}

impl RestoreTargets {
    /// Splits a request by what the chosen commit stores at each exact path.
    ///
    /// `entry_at` answers [`TreeEntry`] for one path — both engines answer it from the
    /// same question ("what is the object id and type at this path in that tree"), so
    /// the split cannot depend on which lane replied.
    pub fn classify(requested: &[RepoPath], entry_at: &dyn Fn(&RepoPath) -> TreeEntry) -> Self {
        let mut files: Vec<RepoPath> = Vec::new();
        let mut missing: Vec<RepoPath> = Vec::new();
        let mut not_files: Vec<RepoPath> = Vec::new();
        for path in requested {
            match entry_at(path) {
                TreeEntry::File => files.push(path.clone()),
                TreeEntry::Absent => missing.push(path.clone()),
                TreeEntry::Folder | TreeEntry::Submodule => not_files.push(path.clone()),
            }
        }
        Self {
            files: Self::sort_dedup(files),
            missing: Self::sort_dedup(missing),
            not_files: Self::sort_dedup(not_files),
        }
    }

    /// Same split, for a caller that can list the commit's entries in one pass (the CLI
    /// lane asks git once and looks its own selection up in the answer).
    pub fn classify_from_entries(
        requested: &[RepoPath],
        entries: &[(RepoPath, TreeEntry)],
    ) -> Self {
        let map: std::collections::BTreeMap<&RepoPath, TreeEntry> =
            entries.iter().map(|(path, kind)| (path, *kind)).collect();
        Self::classify(requested, &|path| {
            map.get(&path).copied().unwrap_or(TreeEntry::Absent)
        })
    }

    fn sort_dedup(mut list: Vec<RepoPath>) -> Vec<RepoPath> {
        list.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        list.dedup_by(|a, b| a.as_str() == b.as_str());
        list
    }

    /// Every requested path is restorable, so the write may proceed.
    ///
    /// Both halves matter: an absent path makes git refuse the whole call, and a
    /// folder/submodule would be read as "replace this directory", which is never what
    /// a file-level selection means.
    pub fn is_complete(&self) -> bool {
        self.missing.is_empty() && self.not_files.is_empty()
    }

    /// Whether one status change belongs to this restore, using the same
    /// segment-boundary prefix rule as [`StashPushRequest::covers`] so the risk list
    /// and the stash scope can never describe different sets of files.
    pub fn covers(&self, change: &Change) -> bool {
        self.files
            .iter()
            .any(|path| change.path.starts_with_path(path))
    }

    /// The untracked rows that occupy a **parent directory position** of a selected
    /// file — the file names git removes to make room for the directory it must create.
    ///
    /// [`RestoreTargets::covers`] deliberately answers the opposite direction (a change
    /// *inside* a selection), so the two are complementary, and this is the half that
    /// cannot be expressed as a stash scope: the scope is a set of paths to capture, and
    /// parking `a/b/c.txt` does not save `a/b`. That asymmetry is why this shape is a
    /// refusal while the descendant case gets confirm-and-park.
    ///
    /// Returns the **blocking** paths, like the other two refusals do: the reader's next
    /// action is on those files (move or delete them), and their names are what the
    /// message interpolates — see [`RestoreRefusal::OccupiedDirectory`] for the measured
    /// pair of porcelain rows.
    pub fn occupied_ancestors(&self, changes: &[Change]) -> Vec<RepoPath> {
        let blocked: Vec<RepoPath> = changes
            .iter()
            .filter(|change| {
                // Only an untracked row can be destroyed by the write: a tracked
                // ancestor is a type change on a path git already knows, and the object
                // store still holds its content.
                change.kind == ChangeKind::Untracked
                    && self
                        .files
                        .iter()
                        .any(|path| path.starts_with_path(&change.path) && path != &change.path)
            })
            .map(|change| change.path.clone())
            .collect();
        unique_sorted(blocked)
    }
}

/// Why the engine refuses to run the restore at all.
///
/// Every case is one where git *succeeds* (rc 0) and destroys something on the way,
/// which is why the refusal is the engine's job and cannot be delegated to git's exit
/// code or to a UI dialog:
///
/// - unmerged path: `restore --source` exits 0 and rewrites the file while leaving
///   index stages 1/2/3 and the `UU` status in place — the user's in-progress conflict
///   resolution is gone and the conflict banner still claims the file is being merged.
/// - untracked collision: exits 0 and overwrites an untracked file, which git normally
///   refuses for a branch checkout.
/// - occupied directory: exits 0 and deletes an untracked file that sits at one of the
///   *parent* directory names of a selected path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreRefusal {
    /// A selected path is unmerged (DESIGN.md 2.10.2 conflict banner owns this state).
    Unmerged,
    /// A selected path is untracked here and would be overwritten without a trace.
    UntrackedCollision,
    /// A parent directory name of a selected path is occupied by an untracked file, and
    /// git removes it to make room for the directory it has to create.
    ///
    /// Measured (git 2.56.0.windows.2, `.tmp/verget/probe37.log`): with `a/b/c.txt`
    /// tracked in the tip and `a/b` a regular file on disk, porcelain reports two rows —
    /// `1 .D … a/b/c.txt` and `? a/b` (identical for `--untracked-files=normal` and
    /// `=all`). [`RestoreTargets::covers`] cannot see that pair, because it matches a
    /// change row whose path is a *descendant* of a selection, and here the untracked row
    /// is an *ancestor*: the gate would show a routine "this will be overwritten, may I?"
    /// confirmation for `a/b/c.txt`, git would exit 0, and the user's file `a/b` would be
    /// gone with its bytes unrecoverable (it was never in the object store — Q2 and Q4
    /// both look for the marker afterwards and find nothing).
    ///
    /// A directory at that name is *not* a refusal: an empty one is invisible to
    /// porcelain (Q3: the blob is reported deleted, the directory gets no row, and the
    /// restore replaces it at rc 0 with nothing lost), and a non-empty one is already
    /// refused by [`RestoreRefusal::UntrackedCollision`] through its descendant rows.
    OccupiedDirectory,
}

impl RestoreRefusal {
    /// Keys in the same `restore.*` namespace as [`TreeEntry::message_key`], for the same
    /// reason. These are *engine* refusals (the write is refused before it starts), so
    /// they belong to the operation, not to whichever dialog surfaces them.
    pub fn message_key(self) -> &'static str {
        match self {
            Self::Unmerged => "restore.blocked_unmerged",
            Self::UntrackedCollision => "restore.blocked_untracked",
            Self::OccupiedDirectory => "restore.blocked_occupied_directory",
        }
    }
}

/// What the engine is about to do, and what it replaces.
///
/// The plan is returned *before* the write for the confirmation dialog and *again* with
/// `stashed` set when the user allows parking, so the dialog and the result line can
/// quote the same numbers the engine actually acted on. The path lists are capped, never
/// silently shortened (D34): `truncated` forces the UI to say `and N more`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RestorePlan {
    /// Paths that will be written (exactly [`RestoreTargets::files`]).
    pub paths: Vec<RepoPath>,
    /// Work the write replaces. Reason per path, reusing [`BlockReason`] so the row
    /// wording is shared with Smart Checkout: a path that is dirty in either half of
    /// the status is work the user made, and a path deleted in the worktree is a
    /// deletion this restore discards.
    pub blocked: Vec<BlockedPath>,
    /// Total at-risk paths before the cap.
    pub blocked_count: usize,
    pub truncated: bool,
    /// Every at-risk path, **uncapped**. Deliberately not derived from
    /// [`RestorePlan::blocked`]: the cap is a reading limit for the dialog, while the
    /// stash entry has to hold *all* the work the write replaces. Parking 100 of 120
    /// at-risk files and then announcing a safety copy would be the worst kind of
    /// success message — the 20 missing ones are exactly the work the user comes back
    /// for. Kept as data rather than recomputed so the two lists cannot drift.
    pub stash_paths: Vec<RepoPath>,
    /// Paths with no row in HEAD and none on disk: the restore brings them back or
    /// creates them. Reported so the result says what appeared, not only what changed.
    pub creates: Vec<RepoPath>,
    /// A stash entry was parked (or would be parked) for this plan.
    pub stashed: bool,
    /// The message of that entry, so the Stash panel and the result line name it.
    pub stash_message: Option<String>,
}

impl RestorePlan {
    /// Paths to hand to `stash_push_scoped` so the whole plan's scope is captured.
    ///
    /// `include_untracked` is `false`: untracked paths inside the scope are a refusal
    /// ([`RestoreRefusal::UntrackedCollision`], checked first), so there is nothing
    /// untracked to capture, and asking for it would widen the entry to files the user
    /// never selected. `keep_index` is `false`: the restore leaves the index untouched
    /// (measured: `--source` without `--staged` writes the worktree only and reports
    /// ` M`, and a staged half survives as `MM` with its own content intact), so the
    /// entry has to hold the worktree state the restore is about to replace — which is
    /// exactly what the default mode captures.
    pub fn stash_scope(&self) -> StashPushRequest {
        StashPushRequest {
            message: self.stash_message.clone(),
            include_untracked: false,
            keep_index: false,
            paths: self.stash_paths.clone(),
        }
    }

    /// The at-risk paths shown in the dialog (capped by
    /// [`MAX_BLOCKED_PATHS`](crate::domain::checkout::MAX_BLOCKED_PATHS)).
    pub fn blocked_paths(&self) -> Vec<RepoPath> {
        self.blocked
            .iter()
            .map(|entry| entry.path.clone())
            .collect()
    }
}

/// Result of the pre-flight decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RestoreDecision {
    /// Nothing was selected. The UI disables the action in this state, and the engine
    /// still refuses it, because the same write is reachable from a context menu and
    /// from a keyboard shortcut and an empty pathspec list is the one input whose
    /// wrong answer is "rewrite the whole worktree". Measured (probe18 Y2) git's own
    /// guard for an empty pathspec *file* is `fatal: you must specify path(s) to
    /// restore` (rc 128) with nothing written, so the failure is safe — but a crash
    /// message from git is not an answer to a user who clicked a button.
    EmptySelection,
    /// Some selected paths cannot be restored from this commit at all. Reported as one
    /// decision holding both groups, because the reader fixes it the same way (deselect
    /// and retry) and a dialog per group would mean two round trips over the same
    /// selection. Checked before the repository-state refusals below: it is a property of
    /// the request itself, so it stays true however the working tree changes meanwhile.
    Unusable {
        missing: Vec<RepoPath>,
        not_files: Vec<RepoPath>,
    },
    /// Nothing runs. Sent before any spawn, like the checkout pre-check (2.10.4).
    Refused {
        refusal: RestoreRefusal,
        paths: Vec<RepoPath>,
    },
    /// The write would replace local work and nothing has been parked. The caller must
    /// surface [`RestorePlan::blocked`] and get an explicit answer; this is the engine's
    /// answer to "may I?", not a UI convenience, because the same action is reachable
    /// from the commit context menu where a dialog can be skipped.
    NeedsConfirmation(RestorePlan),
    /// Safe to run now: nothing at risk, or the at-risk work is parked.
    Execute(RestorePlan),
}

impl RestoreDecision {
    /// The plan for a decision that describes work; `None` when nothing may run.
    pub fn plan(&self) -> Option<&RestorePlan> {
        match self {
            Self::EmptySelection | Self::Refused { .. } | Self::Unusable { .. } => None,
            Self::NeedsConfirmation(plan) | Self::Execute(plan) => Some(plan),
        }
    }
}

/// Decides what a 「取得此版本」 request may do.
///
/// Order is load-bearing: refusals are checked against repository state before the
/// confirmation question is asked, because a dialog that offers to stash a path git
/// would refuse anyway would promise a rescue that never happens.
///
/// - `changes`: the merged status (both halves of the index/worktree split, as
///   `RepoSession::merged_changes` reports it).
/// - `in_head`: answers "does the current HEAD hold this path?" — used only to
///   separate *restored* paths from *changed* ones, never to decide whether to run.
/// - `park`: the user already allowed the safety copy (the dialog's second button), so
///   a non-empty risk list becomes [`RestoreDecision::Execute`] with an entry to write.
pub fn assess(
    commit: &Oid,
    targets: &RestoreTargets,
    changes: &[Change],
    in_head: &dyn Fn(&RepoPath) -> bool,
    park: bool,
) -> RestoreDecision {
    if targets.files.is_empty() {
        return RestoreDecision::EmptySelection;
    }
    if !targets.is_complete() {
        return RestoreDecision::Unusable {
            missing: targets.missing.clone(),
            not_files: targets.not_files.clone(),
        };
    }
    let unmerged: Vec<RepoPath> = changes
        .iter()
        .filter(|change| change.kind == ChangeKind::Conflict && targets.covers(change))
        .map(|change| change.path.clone())
        .collect();
    if !unmerged.is_empty() {
        return RestoreDecision::Refused {
            refusal: RestoreRefusal::Unmerged,
            paths: unique_sorted(unmerged),
        };
    }
    let collision: Vec<RepoPath> = changes
        .iter()
        .filter(|change| change.kind == ChangeKind::Untracked && targets.covers(change))
        .map(|change| change.path.clone())
        .collect();
    if !collision.is_empty() {
        return RestoreDecision::Refused {
            refusal: RestoreRefusal::UntrackedCollision,
            paths: unique_sorted(collision),
        };
    }
    // After the collision rule, which it can never compete with for a single row:
    // `covers` needs the row *below* the selection and this needs it *above*, and the
    // two cannot both hold for one path. When a request exposes both shapes on
    // different paths, the collision is reported first because it has a repair inside
    // the dialog — deselect that file and nothing is destroyed — while an occupied
    // ancestor is not in the selection, so the user has to move or delete it first.
    let occupied = targets.occupied_ancestors(changes);
    if !occupied.is_empty() {
        return RestoreDecision::Refused {
            refusal: RestoreRefusal::OccupiedDirectory,
            paths: occupied,
        };
    }

    // One row per path: a path dirty in both halves is one file to the reader, which is
    // the same rule `CheckoutPlan::analyse` applies.
    let mut seen: std::collections::BTreeSet<RepoPath> = std::collections::BTreeSet::new();
    let mut blocked: Vec<BlockedPath> = Vec::new();
    let mut touched: std::collections::BTreeSet<RepoPath> = std::collections::BTreeSet::new();
    for change in changes {
        if !targets.covers(change) {
            continue;
        }
        touched.insert(change.path.clone());
        if !seen.insert(change.path.clone()) {
            continue;
        }
        blocked.push(BlockedPath {
            path: change.path.clone(),
            reason: BlockReason::LocalChanges,
        });
    }
    let creates: Vec<RepoPath> = targets
        .files
        .iter()
        .filter(|path| !touched.contains(path) && !in_head(path))
        .cloned()
        .collect();

    // `CheckoutPlan::cap` owns the truncation rule (D34), including its ordering
    // guarantee, so this feature cannot invent a second, subtly different cap.
    let stash_paths: Vec<RepoPath> = blocked.iter().map(|entry| entry.path.clone()).collect();
    let capped = CheckoutPlan::cap(blocked);
    let stashed = park && capped.blocked_count > 0;
    let plan = RestorePlan {
        paths: targets.files.clone(),
        blocked: capped.blocked,
        blocked_count: capped.blocked_count,
        truncated: capped.truncated,
        stash_paths,
        creates,
        stashed,
        stash_message: stashed.then(|| version_restore_message(commit, capped.blocked_count)),
    };
    if stashed || plan.blocked_count == 0 {
        RestoreDecision::Execute(plan)
    } else {
        RestoreDecision::NeedsConfirmation(plan)
    }
}

/// Stable path list for a refusal message.
fn unique_sorted(mut paths: Vec<RepoPath>) -> Vec<RepoPath> {
    paths.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    paths.dedup_by(|a, b| a.as_str() == b.as_str());
    paths
}

/// One 「取得此版本」 write, ready for [`restore_argv`].
///
/// Carries `run_hooks` in the struct for the reason [`super::worktree::WorktreeAdd`]
/// gives: the flag changes the argv and the global `-c` override must precede the
/// subcommand, so a caller that passed it separately could put it in the wrong position
/// and silently run hooks it meant to skip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreRequest {
    /// Commit whose version of each path is written. Always a resolved oid, never a
    /// revision string: the caller resolved the row the user clicked, so the write
    /// cannot be re-interpreted later (an unborn or moved ref must fail *before* the
    /// dialog opens, not midway through the write).
    pub commit: Oid,
    /// Exact files, taken from [`RestoreTargets::files`]; never empty (an empty
    /// pathspec list would make `git restore` mean "everything" — measured `fatal: you
    /// must specify path(s) to restore` for a bare call, which is git's own guard and
    /// arrives too late to be the engine's).
    pub paths: Vec<RepoPath>,
    /// Whether the repository's hooks may run (DESIGN.md 2.11.2, 2.11.2 「Git hooks 开关」).
    pub run_hooks: bool,
}

/// Builds the argument vector for the restore.
///
/// Pure so the measured shape is unit-testable without spawning git — every rule below
/// is a *wrong result* rather than an error if it breaks, which is the class of bug a
/// unit test has to hold. Measured on git 2.56.0.windows.2 (`.tmp/verget/probe*.log`):
///
/// * `--source=<commit>` plus the **worktree** form: `git restore --worktree
///   --source=<commit>` writes the worktree and leaves the index alone (probe8 W1/W2: an
///   `MM` path ends as ` M` with `index=[staged-mine]` intact). The spelled-out form is
///   emitted rather than relying on the default so the intent is visible in the process
///   list and in a bug report.
/// * `git checkout <commit> -- <path>` is **not** used: it also stages (probe1 case1:
///   `status=[M  a.txt]`, `cached=[a.txt]`), which would silently promote the user's
///   staged half. It additionally fires the hook *and* takes the ref-movement code path
///   that this feature must not touch.
/// * `-c core.hooksPath=` precedes the subcommand when hooks are off (probe8 W3: with
///   the override `hook=[]`, without it `hook=[HOOK]`). A path restore fires
///   `post-checkout` even when it changes nothing, so this is the only way the
///   「运行 Git 钩子」 setting means anything here.
/// * The paths are **not** in argv: [`PATHSPEC_FILE_OPTIONS`] sends them on stdin.
/// * No `-q`: unlike `stash push`, `restore` is silent on success, so there is no
///   chatter to suppress and adding the flag would only mislead the next reader.
pub fn restore_argv(request: &RestoreRequest) -> Vec<String> {
    use super::argv::DISABLE_HOOKS_OPTION;
    let mut argv: Vec<String> = Vec::new();
    if !request.run_hooks {
        argv.extend(
            DISABLE_HOOKS_OPTION
                .iter()
                .map(|value| (*value).to_string()),
        );
    }
    argv.push("restore".to_string());
    argv.push("--worktree".to_string());
    argv.push(format!("--source={}", request.commit.to_hex()));
    argv.extend(
        PATHSPEC_FILE_OPTIONS
            .iter()
            .map(|value| (*value).to_string()),
    );
    argv
}

/// Flags that move the pathspec list from argv to the process's stdin.
///
/// Two independent reasons, both measured:
///
/// * **Length.** Windows `CreateProcess` caps a command line at 32 767 characters, and
///   this write is reachable with a whole folder selected: 2 000 paths in a deep tree
///   need 62 KB of pathspec (probe18 Y6), which no argv can carry. Through stdin the same
///   request is one 62 KB write. The threshold argument is deliberately not taken — one
///   code path whose measured semantics are identical to the argv form (probe19 Z1 vs Z3:
///   same single file rewritten, same refusal text) cannot drift out of the tested path
///   exactly when the selection gets large enough to matter.
/// * **Byte fidelity.** NUL separation means a path may contain anything except NUL,
///   including spaces, quotes and CR (probe17 T2 round-trips `sp ace.txt`). The line mode
///   would need every such path escaped and every escape rule trusted.
///
/// `restore` and `stash push` both accept this channel; `ls-tree` does **not** (probe13
/// X2/X3: `error: unknown option 'pathspec-from-file='`, rc 129), which is why the read
/// side of this lane uses [`batch_check_input`] instead.
pub const PATHSPEC_FILE_OPTIONS: [&str; 2] = ["--pathspec-from-file=-", "--pathspec-file-nul"];

/// Builds the stdin payload for [`PATHSPEC_FILE_OPTIONS`]: one
/// [`PATHSPEC_LITERAL`](super::argv::PATHSPEC_LITERAL)-prefixed path per NUL-terminated
/// record.
///
/// The prefix is not optional. Measured on this git (probe19 Z2/Z4): the *unprefixed*
/// pathspec `a[1].txt` is read as a **glob** and rewrote `a1.txt` as well as the intended
/// file, while `:(literal)a[1].txt` rewrote only `a[1].txt` — on both channels. That is
/// the D38 rule doing real work: repository-controlled names reach this list (the
/// selection comes from `git status` and the file history), and a name like `a[1].txt`
/// silently widening to sibling files is a wrong-write, not an error. An earlier probe of
/// this behaviour (probe7 A2) looked inconclusive only because Windows
/// `core.protectNTFS` rewrites `*` and `:` in tracked names into the private-use area, so
/// that fixture never held the character it was testing.
///
/// Every record is terminated, including the last (probe19 Z7 shows git accepts both, and
/// terminating uniformly is what makes the payload a pure `join` with no edge case).
pub fn pathspec_input(paths: &[RepoPath]) -> Vec<u8> {
    let mut input: Vec<u8> = Vec::new();
    for path in paths {
        input.extend_from_slice(PATHSPEC_LITERAL.as_bytes());
        input.extend_from_slice(path.as_str().as_bytes());
        input.push(0);
    }
    input
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::change::Stage;
    use crate::domain::ids::Oid;

    fn path(text: &str) -> RepoPath {
        RepoPath::new(text).expect("valid path")
    }

    fn change(text: &str, kind: ChangeKind) -> Change {
        Change::new(path(text), kind, Stage::Unstaged)
    }

    fn oid(seed: u8) -> Oid {
        let mut bytes = [0u8; 20];
        bytes[0] = seed;
        Oid::from_bytes(bytes)
    }

    fn file_entry(_: &RepoPath) -> TreeEntry {
        TreeEntry::File
    }

    fn none_in_head(_: &RepoPath) -> bool {
        false
    }

    fn targets(paths: &[&str]) -> RestoreTargets {
        RestoreTargets::classify(
            &paths.iter().map(|text| path(text)).collect::<Vec<_>>(),
            &file_entry,
        )
    }

    #[test]
    fn empty_selection_produces_no_payload_and_no_decision_to_run() {
        assert!(pathspec_input(&[]).is_empty());
        // The engine-level half of the same rule: git's own guard for an empty pathspec
        // file is a 128 `fatal:` (probe18 Y2) which is safe but is not an answer, and
        // `Execute` with zero paths would hand an empty payload to that process.
        let decision = assess(
            &oid(1),
            &RestoreTargets::default(),
            &[],
            &none_in_head,
            true,
        );
        assert_eq!(decision, RestoreDecision::EmptySelection);
        assert!(decision.plan().is_none());
    }

    #[test]
    fn every_path_gets_its_own_literal_prefix_terminated_record() {
        // The prefix is load-bearing, not cosmetic: probe19 Z4 shows the unprefixed
        // `a[1].txt` restored `a1.txt` as well, so a payload without it is a wrong write.
        let input = pathspec_input(&[path("src/a.txt"), path("b[1].txt")]);
        assert_eq!(
            String::from_utf8(input).expect("utf-8 payload"),
            ":(literal)src/a.txt\0:(literal)b[1].txt\0"
        );
    }

    #[test]
    fn restore_uses_the_stdin_pathspec_channel_and_never_a_bare_dash_dash() {
        let request = RestoreRequest {
            commit: oid(0xab),
            paths: vec![path("a.txt"), path("b.txt")],
            run_hooks: false,
        };
        let argv = restore_argv(&request);
        assert_eq!(
            argv,
            vec![
                "-c",
                "core.hooksPath=",
                "restore",
                "--worktree",
                "--source=ab00000000000000000000000000000000000000",
                "--pathspec-from-file=-",
                "--pathspec-file-nul",
            ]
        );
        // Paths live in the payload, so a 2 000-file selection cannot overflow the 32 767
        // character Windows command line (probe18 Y6 measured 62 KB of pathspec).
        assert!(!argv.iter().any(|value| value == "--"));
        assert!(!argv.iter().any(|value| value.contains("a.txt")));

        let with_hooks = RestoreRequest {
            commit: request.commit,
            paths: request.paths.clone(),
            run_hooks: true,
        };
        let argv = restore_argv(&with_hooks);
        assert_eq!(argv.first().map(String::as_str), Some("restore"));
        assert!(!argv.iter().any(|value| value.contains("hooksPath")));
    }

    #[test]
    fn batch_check_payload_probes_the_commit_before_any_path() {
        let input = batch_check_input(&oid(0xab), &[path("a.txt"), path("dir/b.txt")]);
        let text = String::from_utf8(input.clone()).expect("utf-8 payload");
        let records: Vec<&str> = text.split('\0').collect();
        // Every record carries its own terminator, so the payload ends with an empty tail
        // rather than a bare last query (see `batch_check_input`).
        assert_eq!(records.len(), 4);
        assert_eq!(records[3], "");
        assert_eq!(
            records[0],
            "ab00000000000000000000000000000000000000^{commit}"
        );
        assert_eq!(records[1], "ab00000000000000000000000000000000000000:a.txt");
        assert_eq!(
            records[2],
            "ab00000000000000000000000000000000000000:dir/b.txt"
        );
        assert_eq!(input.last(), Some(&b'\0'));
    }

    /// Builds a fake git answer for the payload of `commit` + `paths`, so the parser is
    /// exercised against the exact bytes git emits (probe14 B1, probe15 C2, probe32 W3).
    fn batch_answer(commit: &Oid, answers: &[(&str, TreeEntry)]) -> (Vec<u8>, Vec<u8>) {
        let paths: Vec<RepoPath> = answers
            .iter()
            .map(|(text, _)| path(text))
            .collect::<Vec<_>>();
        let queries = batch_check_input(commit, &paths);
        let hex = commit.to_hex();
        let mut stdout = format!("{hex} commit 117\n").into_bytes();
        for (text, kind) in answers {
            let query = format!("{hex}:{text}");
            match kind {
                // A found answer carries the *resolved* object id, not the query's commit
                // (probe32 W3: `…:plain.txt` answers `3b1915… blob 10`), so the helper uses
                // a different id here on purpose — if the parser ever tried to attribute an
                // answer by its id it would fail this test instead of passing by accident.
                TreeEntry::File => {
                    stdout.extend_from_slice(format!("{BLOB_OID} blob 7\n").as_bytes())
                }
                TreeEntry::Folder => {
                    stdout.extend_from_slice(format!("{TREE_OID} tree 33\n").as_bytes())
                }
                TreeEntry::Submodule => {
                    stdout.extend_from_slice(format!("{GITLINK_OID} submodule\n").as_bytes())
                }
                TreeEntry::Absent => {
                    stdout.extend_from_slice(format!("{query} missing\n").as_bytes())
                }
            }
        }
        (queries, stdout)
    }

    /// Real ids from `.tmp/verget/probe32.log`, standing in for "the object git resolved".
    const BLOB_OID: &str = "3b19154991dded8e596d6c00b9a6851437f1c03e";
    const TREE_OID: &str = "544fb8442a7c6b69cf1632ef165e6e0b39b7cb56";
    const GITLINK_OID: &str = "0000000000000000000000000000000000000001";

    #[test]
    fn batch_check_answers_map_to_the_four_entry_kinds_in_order() {
        let commit = oid(0xab);
        let answers = [
            ("a.txt", TreeEntry::File),
            ("dir", TreeEntry::Folder),
            ("mods/sub", TreeEntry::Submodule),
            ("gone.txt", TreeEntry::Absent),
        ];
        let (queries, stdout) = batch_answer(&commit, &answers);
        let paths: Vec<RepoPath> = answers.iter().map(|(t, _)| path(t)).collect();
        let got = parse_batch_check(&queries, &stdout, &paths).expect("well-formed answer");
        assert_eq!(
            got,
            answers
                .iter()
                .map(|(_, kind)| *kind)
                .collect::<Vec<TreeEntry>>()
        );
        // Spaces and non-ASCII in a path are answered like any other (probe17 T2).
        let (queries, stdout) = batch_answer(
            &commit,
            &[
                ("sp ace.txt", TreeEntry::File),
                ("中文.txt", TreeEntry::Absent),
            ],
        );
        let got = parse_batch_check(&queries, &stdout, &[path("sp ace.txt"), path("中文.txt")])
            .expect("well-formed answer");
        assert_eq!(got, vec![TreeEntry::File, TreeEntry::Absent]);
    }

    #[test]
    fn a_path_name_controlling_the_old_line_framing_is_answered_like_any_other() {
        // The reason `-z` is on the argv: on the line channel git splits the payload itself,
        // so a name containing a newline is two queries and two answers (probe31 measured
        // three intended queries producing four answer lines) and the whole selection has to
        // be refused. NUL framing makes it one record (probe32 W3/W7), so the same name is
        // answered — and, crucially, an *absent* one is answered as absent rather than as
        // "cannot look".
        //
        // End-to-end coverage of this needs a repository authored on a Unix-like system:
        // `update-index --cacheinfo` rejects a newline in a path on Windows (probe32 W1,
        // rc 128 `error: Invalid path`), which is why this is a parser test.
        let commit = oid(0xab);
        let hex = commit.to_hex();
        let paths = vec![path("we\nird.txt"), path("next.txt")];
        let queries = batch_check_input(&commit, &paths);
        let stdout = format!("{hex} commit 117\n{hex}:we\nird.txt missing\n{BLOB_OID} blob 7\n")
            .into_bytes();
        assert_eq!(
            parse_batch_check(&queries, &stdout, &paths),
            Ok(vec![TreeEntry::Absent, TreeEntry::File])
        );
        // And the same name on the *found* side: the answer is one newline-terminated line,
        // so nothing about the query reaches the answer at all.
        let stdout =
            format!("{hex} commit 117\n{BLOB_OID} blob 10\n{BLOB_OID} blob 7\n").into_bytes();
        assert_eq!(
            parse_batch_check(&queries, &stdout, &paths),
            Ok(vec![TreeEntry::File, TreeEntry::File])
        );
    }

    #[test]
    fn a_payload_with_an_extra_record_is_refused_instead_of_blaming_the_wrong_file() {
        // The payload is the only side this module controls, so the record count is checked
        // there before a single answer is read. Under `-z` an extra record can no longer come
        // from git re-splitting a name (probe32 W3); it means the builder and the caller
        // disagree about the selection — including the empty record a dropped path leaves
        // behind, which git politely answers `<empty> missing` (probe32 W5) and would
        // otherwise shift every later answer by one.
        let commit = oid(0xab);
        let hex = commit.to_hex();
        let paths = vec![path("a.txt"), path("b.txt")];
        let poisoned = format!("{hex}^{{commit}}\0{hex}:a.txt\0\0{hex}:b.txt\0").into_bytes();
        let stdout = format!("{hex} commit 117\nmissing\n{BLOB_OID} blob 7\n{hex}:b.txt missing\n")
            .into_bytes();
        assert_eq!(
            parse_batch_check(&poisoned, &stdout, &paths),
            Err(BatchCheckError::Desync)
        );
        // The mirror case: a payload with too *few* records is refused the same way rather
        // than answered against the caller's longer path list.
        let short = format!("{hex}^{{commit}}\0{hex}:a.txt\0").into_bytes();
        assert_eq!(
            parse_batch_check(&short, &stdout, &paths),
            Err(BatchCheckError::Desync)
        );
    }

    #[test]
    fn truncated_and_overlong_answers_are_errors() {
        let commit = oid(0xab);
        let hex = commit.to_hex();
        let paths = vec![path("a.txt")];
        let queries = batch_check_input(&commit, &paths);
        assert_eq!(
            parse_batch_check(&queries, b"", &paths),
            Err(BatchCheckError::Short {
                expected: 2,
                got: 0
            })
        );
        assert_eq!(
            parse_batch_check(&queries, format!("{hex} commit 117\n").as_bytes(), &paths),
            Err(BatchCheckError::Short {
                expected: 2,
                got: 1
            })
        );
        let extra =
            format!("{hex} commit 117\n{BLOB_OID} blob 7\n{BLOB_OID} blob 8\n").into_bytes();
        assert_eq!(
            parse_batch_check(&queries, &extra, &paths),
            Err(BatchCheckError::Extra)
        );
        // An answer that is neither shape — here a found record cut short before its
        // terminator — is refused rather than read as far as the bytes happen to reach.
        let unterminated = format!("{hex} commit 117\n{BLOB_OID} blob").into_bytes();
        assert_eq!(
            parse_batch_check(&queries, &unterminated, &paths),
            Err(BatchCheckError::Short {
                expected: 2,
                got: 1
            })
        );
        // A missing echo that answers for a different query is the other way the mapping
        // can break, and is reported as such rather than as the path being absent.
        let mismatched = format!("{hex} commit 117\n{hex}:other.txt missing\n").into_bytes();
        assert_eq!(
            parse_batch_check(&queries, &mismatched, &paths),
            Err(BatchCheckError::Desync)
        );
    }

    #[test]
    fn an_unresolvable_commit_is_reported_rather_than_reading_as_all_paths_absent() {
        // Without the probe line every path would answer `missing` and the user would be
        // told the files were never in the commit they clicked (probe15 C2).
        let commit = oid(0xab);
        let hex = commit.to_hex();
        let paths = vec![path("a.txt")];
        let queries = batch_check_input(&commit, &paths);
        let dead = format!("{hex}^{{commit}} missing\n{hex}:a.txt missing\n").into_bytes();
        assert_eq!(
            parse_batch_check(&queries, &dead, &paths),
            Err(BatchCheckError::UnknownCommit)
        );
        let tag = format!("{hex} tag 200\n{hex} blob 7\n").into_bytes();
        assert_eq!(
            parse_batch_check(&queries, &tag, &paths),
            Err(BatchCheckError::NotACommit)
        );
        // A path answered with a type word git does not use here is refused, not filed
        // under "file".
        let weird = format!("{hex} commit 117\n{hex} tag 200\n").into_bytes();
        assert_eq!(
            parse_batch_check(&queries, &weird, &paths),
            Err(BatchCheckError::UnknownType(b"tag".to_vec()))
        );
    }

    #[test]
    fn a_path_whose_name_looks_like_a_git_answer_still_reads_as_a_path() {
        // `<query> missing` wins over `<oid> <type>`: an echo of `x blob` has `blob` in the
        // type position, and reading it as a found object would call a nonexistent file
        // restorable.
        let commit = oid(0xab);
        let hex = commit.to_hex();
        let paths = vec![path("x blob"), path("y missing")];
        let queries = batch_check_input(&commit, &paths);
        let stdout = format!("{hex} commit 117\n{hex}:x blob missing\n{hex}:y missing missing\n")
            .into_bytes();
        assert_eq!(
            parse_batch_check(&queries, &stdout, &paths),
            Ok(vec![TreeEntry::Absent, TreeEntry::Absent])
        );
    }

    #[test]
    fn classify_splits_and_sorts_without_losing_either_side() {
        let target =
            RestoreTargets::classify(&[path("z.txt"), path("a.txt"), path("gone.txt")], &|p| {
                if p.as_str() == "gone.txt" {
                    TreeEntry::Absent
                } else {
                    TreeEntry::File
                }
            });
        assert_eq!(
            target.files.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
            vec!["a.txt", "z.txt"]
        );
        assert_eq!(target.missing.len(), 1);
        assert!(!target.is_complete());
    }

    #[test]
    fn classify_from_entries_agrees_with_per_path_probing() {
        // Both engines answer the same question by different means (git2/gix look one
        // path up, the CLI lane lists the tree once); the split may not depend on which
        // one answered.
        let requested = vec![path("a.txt"), path("dir/b.txt"), path("dir")];
        let entries = vec![
            (path("a.txt"), TreeEntry::File),
            (path("dir"), TreeEntry::Folder),
        ];
        let by_listing = RestoreTargets::classify_from_entries(&requested, &entries);
        let by_probe = RestoreTargets::classify(&requested, &|p| match p.as_str() {
            "a.txt" => TreeEntry::File,
            "dir" => TreeEntry::Folder,
            _ => TreeEntry::Absent,
        });
        assert_eq!(by_listing, by_probe);
        assert_eq!(by_listing.not_files, vec![path("dir")]);
        // A path outside the listing is a miss, not a guess: a directory name is never
        // allowed to become a subtree write.
        assert_eq!(by_listing.missing, vec![path("dir/b.txt")]);
        assert!(!by_listing.is_complete());
    }

    #[test]
    fn folder_and_submodule_selections_are_refused_before_any_risk_check() {
        // probe9 N1: `ls-tree <A> -- dir` lists the whole subtree, and a gitlink would
        // be checked out as an empty directory. Neither may reach the write, even when
        // the rest of the request is clean and parking was allowed.
        let target =
            RestoreTargets::classify(&[path("a.txt"), path("dir"), path("vendor")], &|p| match p
                .as_str()
            {
                "dir" => TreeEntry::Folder,
                "vendor" => TreeEntry::Submodule,
                _ => TreeEntry::File,
            });
        let decision = assess(&oid(1), &target, &[], &none_in_head, true);
        assert_eq!(
            decision,
            RestoreDecision::Unusable {
                missing: Vec::new(),
                not_files: vec![path("dir"), path("vendor")],
            }
        );
        assert!(decision.plan().is_none());
        assert_eq!(TreeEntry::Folder.message_key(), "restore.not_a_file");
        assert_eq!(TreeEntry::Absent.message_key(), "restore.missing_in_commit");
    }

    #[test]
    fn clean_restore_is_executed_directly() {
        let decision = assess(&oid(1), &targets(&["a.txt"]), &[], &none_in_head, false);
        let RestoreDecision::Execute(plan) = decision else {
            panic!("expected Execute, got {decision:?}");
        };
        assert_eq!(plan.blocked_count, 0);
        assert!(!plan.stashed);
        assert!(plan.stash_message.is_none());
    }

    #[test]
    fn dirty_path_needs_confirmation_and_names_it() {
        let decision = assess(
            &oid(1),
            &targets(&["a.txt"]),
            &[change("a.txt", ChangeKind::Modified)],
            &none_in_head,
            false,
        );
        let RestoreDecision::NeedsConfirmation(plan) = decision else {
            panic!("expected NeedsConfirmation, got {decision:?}");
        };
        assert_eq!(plan.blocked.len(), 1);
        assert_eq!(plan.blocked[0].reason, BlockReason::LocalChanges);
        assert!(!plan.stashed);
    }

    #[test]
    fn parking_turns_the_same_plan_into_an_execution_with_a_message() {
        let changes = [change("a.txt", ChangeKind::Modified)];
        let parked = assess(&oid(7), &targets(&["a.txt"]), &changes, &none_in_head, true);
        let RestoreDecision::Execute(plan) = parked else {
            panic!("expected Execute, got {parked:?}");
        };
        assert!(plan.stashed);
        let message = plan.stash_message.clone().expect("parked plan has one");
        assert!(is_version_restore_message(&message, &message));
        // git decorates the message it is handed, so only a tail match identifies it.
        assert!(!is_version_restore_message("On main: ", &message));
        assert!(is_version_restore_message(
            &format!("On main: {message}"),
            &message
        ));
        assert!(!is_version_restore_message(
            &super::super::checkout::smart_stash_message("main", "dev"),
            &message
        ));
    }

    #[test]
    fn parking_is_skipped_when_there_is_nothing_to_save() {
        // `stash push` on an empty scope writes no entry, so claiming a safety copy
        // here would be a lie the Stash panel contradicts.
        let decision = assess(&oid(1), &targets(&["a.txt"]), &[], &none_in_head, true);
        let RestoreDecision::Execute(plan) = decision else {
            panic!("expected Execute, got {decision:?}");
        };
        assert!(!plan.stashed);
        assert!(plan.stash_message.is_none());
    }

    #[test]
    fn unmerged_path_is_refused() {
        let decision = assess(
            &oid(1),
            &targets(&["a.txt"]),
            &[change("a.txt", ChangeKind::Conflict)],
            &none_in_head,
            true,
        );
        assert_eq!(
            decision,
            RestoreDecision::Refused {
                refusal: RestoreRefusal::Unmerged,
                paths: vec![path("a.txt")],
            }
        );
        assert!(decision.plan().is_none());
    }

    #[test]
    fn untracked_collision_is_refused_before_the_unmerged_check_reports_nothing() {
        let decision = assess(
            &oid(1),
            &targets(&["a.txt"]),
            &[change("a.txt", ChangeKind::Untracked)],
            &none_in_head,
            true,
        );
        assert_eq!(
            decision,
            RestoreDecision::Refused {
                refusal: RestoreRefusal::UntrackedCollision,
                paths: vec![path("a.txt")],
            }
        );
    }

    /// The exact two porcelain rows measured in `.tmp/verget/probe37.log` Q1: the leaf
    /// is `.D` (tracked, missing because a file sits where its parent directory should
    /// be) and the ancestor is `?`. Q2 then shows git exiting 0 with the marker file
    /// unreadable and unrecoverable afterwards, so this test failing means the engine has
    /// started promising a write that eats the user's file.
    #[test]
    fn untracked_file_in_a_parent_directory_position_is_refused() {
        let decision = assess(
            &oid(1),
            &targets(&["a/b/c.txt"]),
            &[
                change("a/b/c.txt", ChangeKind::Deleted),
                change("a/b", ChangeKind::Untracked),
            ],
            &none_in_head,
            // Parking was allowed: the refusal is not a confirmation in disguise, so
            // `park` must not be able to talk the engine into the destructive write.
            true,
        );
        assert_eq!(
            decision,
            RestoreDecision::Refused {
                refusal: RestoreRefusal::OccupiedDirectory,
                // The blocking file, not the selection: that is the file to move.
                paths: vec![path("a/b")],
            }
        );
    }

    #[test]
    fn a_tracked_file_in_a_parent_directory_position_is_not_a_refusal() {
        // The same geometry with a *tracked* ancestor is a type change on a path git
        // already has in the object store, so it is recoverable and belongs to the
        // confirmation path instead of the refusal path.
        let decision = assess(
            &oid(1),
            &targets(&["a/b/c.txt"]),
            &[
                change("a/b/c.txt", ChangeKind::Deleted),
                change("a/b", ChangeKind::Modified),
            ],
            &none_in_head,
            false,
        );
        let RestoreDecision::NeedsConfirmation(plan) = decision else {
            panic!("expected NeedsConfirmation, got {decision:?}");
        };
        assert_eq!(plan.blocked_paths(), vec![path("a/b/c.txt")]);
    }

    #[test]
    fn an_untracked_ancestor_of_another_path_is_ignored_when_it_is_not_a_prefix() {
        // `a` is an untracked sibling-prefix in *string* terms of `ab/c.txt`; the
        // segment-boundary rule is what keeps that shape away from the refusal. It still
        // needs confirmation because the selection itself is dirty, and the untracked
        // sibling must not appear in the risk list — nothing near it is being written.
        let decision = assess(
            &oid(1),
            &targets(&["ab/c.txt"]),
            &[
                change("ab/c.txt", ChangeKind::Deleted),
                change("a", ChangeKind::Untracked),
            ],
            &none_in_head,
            false,
        );
        let RestoreDecision::NeedsConfirmation(plan) = decision else {
            panic!("expected NeedsConfirmation, got {decision:?}");
        };
        assert_eq!(plan.blocked_paths(), vec![path("ab/c.txt")]);
    }

    #[test]
    fn unmerged_wins_when_a_request_touches_both_kinds() {
        // The two refusals name different repairs; reporting the collision alone would
        // send the user to stash a conflict.
        let decision = assess(
            &oid(1),
            &targets(&["a.txt", "b.txt"]),
            &[
                change("b.txt", ChangeKind::Untracked),
                change("a.txt", ChangeKind::Conflict),
            ],
            &none_in_head,
            false,
        );
        let RestoreDecision::Refused { refusal, paths } = decision else {
            panic!("expected Refused, got {decision:?}");
        };
        assert_eq!(refusal, RestoreRefusal::Unmerged);
        assert_eq!(paths, vec![path("a.txt")]);
    }

    #[test]
    fn dirty_outside_the_selection_does_not_block() {
        let decision = assess(
            &oid(1),
            &targets(&["a.txt"]),
            &[change("other.txt", ChangeKind::Modified)],
            &none_in_head,
            false,
        );
        assert!(matches!(decision, RestoreDecision::Execute(_)));
    }

    #[test]
    fn a_selected_path_covers_its_subtree_and_dirty_halves_count_once() {
        // `covers` is the same segment-boundary rule `StashPushRequest::covers` uses, so
        // a scope naming one path captures that path *and* what is below it, never a
        // same-prefix sibling. A path dirty in both status halves stays one row for the
        // reader.
        let target = RestoreTargets {
            files: vec![path("src")],
            missing: Vec::new(),
            not_files: Vec::new(),
        };
        let decision = assess(
            &oid(1),
            &target,
            &[
                change("src/a.txt", ChangeKind::Modified),
                change("src/sub/b.txt", ChangeKind::Deleted),
                change("src/a.txt", ChangeKind::Modified),
                change("srcother.txt", ChangeKind::Modified),
            ],
            &none_in_head,
            false,
        );
        let RestoreDecision::NeedsConfirmation(plan) = decision else {
            panic!("expected NeedsConfirmation, got {decision:?}");
        };
        assert_eq!(plan.blocked_count, 2);
        assert_eq!(plan.blocked[0].path.as_str(), "src/a.txt");
        assert_eq!(plan.blocked[1].path.as_str(), "src/sub/b.txt");
    }

    #[test]
    fn both_status_halves_count_as_one_at_risk_path() {
        let decision = assess(
            &oid(1),
            &targets(&["a.txt"]),
            &[
                Change::new(path("a.txt"), ChangeKind::Modified, Stage::Staged),
                Change::new(path("a.txt"), ChangeKind::Modified, Stage::Unstaged),
            ],
            &none_in_head,
            false,
        );
        let RestoreDecision::NeedsConfirmation(plan) = decision else {
            panic!("expected NeedsConfirmation, got {decision:?}");
        };
        assert_eq!(plan.blocked.len(), 1);
        assert_eq!(plan.blocked_count, 1);
    }

    #[test]
    fn restored_paths_are_reported_separately_from_changed_ones() {
        let in_head = |p: &RepoPath| p.as_str() == "kept.txt";
        let decision = assess(
            &oid(1),
            &targets(&["kept.txt", "gone.txt"]),
            &[],
            &in_head,
            false,
        );
        let RestoreDecision::Execute(plan) = decision else {
            panic!("expected Execute, got {decision:?}");
        };
        // `gone.txt` is absent at HEAD and has no status row: the write brings it back.
        assert_eq!(plan.creates, vec![path("gone.txt")]);
        assert_eq!(plan.paths.len(), 2);
    }

    #[test]
    fn risk_list_is_capped_with_the_shared_rule() {
        let many: Vec<Change> = (0..120)
            .map(|index| change(&format!("f{index:03}.txt"), ChangeKind::Modified))
            .collect();
        let target = RestoreTargets {
            files: (0..120)
                .map(|index| path(&format!("f{index:03}.txt")))
                .collect(),
            missing: Vec::new(),
            not_files: Vec::new(),
        };
        let decision = assess(&oid(1), &target, &many, &none_in_head, false);
        let RestoreDecision::NeedsConfirmation(plan) = decision else {
            panic!("expected NeedsConfirmation, got {decision:?}");
        };
        assert_eq!(
            plan.blocked.len(),
            crate::domain::checkout::MAX_BLOCKED_PATHS
        );
        assert_eq!(plan.blocked_count, 120);
        assert!(plan.truncated);
        // The stash scope is the *uncapped* question: an entry has to hold all of it,
        // so parking may never silently drop the rows the dialog could not show.
        let parked = assess(&oid(1), &target, &many, &none_in_head, true);
        let RestoreDecision::Execute(parked) = parked else {
            panic!("expected Execute, got {parked:?}");
        };
        assert_eq!(parked.stash_scope().paths.len(), 120);
        assert_eq!(
            parked.blocked.len(),
            crate::domain::checkout::MAX_BLOCKED_PATHS
        );
        assert!(parked
            .stash_message
            .expect("parked plan has one")
            .contains("120 paths"));
    }

    #[test]
    fn stash_scope_captures_the_worktree_without_widening() {
        let plan = RestorePlan {
            paths: vec![path("a.txt")],
            blocked: vec![BlockedPath {
                path: path("a.txt"),
                reason: BlockReason::LocalChanges,
            }],
            blocked_count: 1,
            truncated: false,
            stash_paths: vec![path("a.txt")],
            creates: Vec::new(),
            stashed: true,
            stash_message: Some("m".to_string()),
        };
        let request = plan.stash_scope();
        assert_eq!(request.paths, vec![path("a.txt")]);
        assert!(!request.include_untracked);
        assert!(!request.keep_index);
        // The combination measured to leave an inconsistent state must stay impossible.
        assert!(request.validate().is_ok());
    }

    #[test]
    fn stash_message_is_one_line_with_an_abbreviated_oid() {
        // Exact shape, because the Stash panel and the restore-back lane match this
        // tail: the format is a contract, not a label to tweak.
        assert_eq!(
            version_restore_message(&oid(0xab), 3),
            "ai-git: get version from ab000000 @ 3 paths"
        );
        assert_eq!(
            version_restore_message(&oid(0xab), 1),
            "ai-git: get version from ab000000 @ 1 path"
        );
        let message = version_restore_message(&oid(0xab), 3);
        assert!(!message.contains("ab0000000"));
        assert_eq!(message.matches('@').count(), 1);
        assert!(!message.contains('\n'));
    }
}

/// Property tests for the stdin pathspec channel ([`pathspec_input`],
/// [`PATHSPEC_FILE_OPTIONS`], [`restore_argv`]), driven by the same hostile-path
/// generator that `domain::argv::proptests` uses for the argv channel, so the two
/// channels are held to one vocabulary. The named hostile shapes (option leads,
/// revision syntax, `--` itself, glob metacharacters, quotes, spaces, embedded
/// newline, `a[1].txt` bracket names) are in the generator's constant pool; NUL is
/// excluded there because [`RepoPath::new`] now refuses it, which is the fact the
/// case at the bottom of this module pins.
#[cfg(test)]
mod proptests {
    use super::{pathspec_input, restore_argv, RestoreRequest, PATHSPEC_FILE_OPTIONS};
    use crate::domain::argv::proptests::hostile_repo_paths;
    use crate::domain::argv::PATHSPEC_LITERAL;
    use crate::domain::ids::{Oid, RepoPath, RepoPathError};
    use crate::domain::revert::pathspec_args;
    use proptest::prelude::*;

    fn oid(seed: u8) -> Oid {
        let mut bytes = [0u8; 20];
        bytes[0] = seed;
        Oid::from_bytes(bytes)
    }

    proptest! {
        /// Invariant 3 (framing): the payload is exactly one
        /// `PATHSPEC_LITERAL`-prefixed record per path, each terminated by its own
        /// NUL (including the last), and *no other* NUL byte exists. A path
        /// containing spaces, quotes, backslashes, CR/LF or `[1]`-style brackets
        /// therefore cannot merge with a neighbour or split into two records: the
        /// NUL count is the record count. This is the property the existing
        /// hand-written `every_path_gets_its_own_literal_prefix_terminated_record`
        /// asserts for two paths; the generator asserts it for all of them.
        #[test]
        fn payload_is_exactly_one_nul_terminated_record_per_path(paths in hostile_repo_paths()) {
            let payload = pathspec_input(&paths);
            let text = String::from_utf8_lossy(&payload).into_owned();
            let mut records: Vec<&str> = text.split('\0').collect();
            let tail = records.pop().expect("split always yields one element");
            // Uniform termination (probe19 Z7): the payload ends *with* a terminator,
            // so the tail is the one empty fragment and every real record is closed.
            prop_assert_eq!(tail, "");
            prop_assert_eq!(records.len(), paths.len(), "records merged or split");
            prop_assert_eq!(
                payload.iter().filter(|byte| **byte == 0u8).count(),
                paths.len(),
                "a stray NUL byte inside a path merged or split a record"
            );
            for (index, path) in paths.iter().enumerate() {
                let record = records[index];
                prop_assert!(
                    record.starts_with(PATHSPEC_LITERAL),
                    "record {record:?} lost its literal prefix (probe19 Z4: unprefixed globs)"
                );
                prop_assert_eq!(
                    record.strip_prefix(PATHSPEC_LITERAL),
                    Some(path.display()),
                    "record is not the literal plus the path exactly once"
                );
            }
        }

        /// Invariant 3 (channel agreement): for the same selection, the stdin
        /// records and the argv records (`revert::pathspec_args` minus its
        /// separator) are the same strings in the same order — the claim in the
        /// `PATHSPEC_FILE_OPTIONS` docs that stdin is a channel swap, not a
        /// semantics change (probe19 Z1 vs Z3).
        #[test]
        fn stdin_channel_carries_the_same_records_as_the_argv_channel(paths in hostile_repo_paths()) {
            let payload = pathspec_input(&paths);
            let text = String::from_utf8_lossy(&payload).into_owned();
            let mut records: Vec<&str> = text.split('\0').collect();
            records.pop();
            let argv = pathspec_args(&paths);
            let argv_records: Vec<&str> = if paths.is_empty() {
                Vec::new()
            } else {
                argv[1..].iter().map(String::as_str).collect()
            };
            prop_assert_eq!(records, argv_records);
        }

        /// Invariant 4 (order / no silent dedup): the record list *is* the caller's
        /// list — duplicates repeated, order preserved — mirroring the order the
        /// existing unit tests document (selection order in, nothing dropped).
        #[test]
        fn stdin_payload_preserves_caller_order_and_duplicates(paths in hostile_repo_paths()) {
            let payload = pathspec_input(&paths);
            let text = String::from_utf8_lossy(&payload).into_owned();
            let stripped: Vec<String> = text
                .split('\0')
                .filter(|record| !record.is_empty())
                .map(|record| record.to_string())
                .collect();
            let expected: Vec<String> = paths
                .iter()
                .map(|path| format!("{PATHSPEC_LITERAL}{}", path.display()))
                .collect();
            prop_assert_eq!(stripped, expected);
        }

        /// Invariants 1 + 2 on the restore side: paths never enter `restore`'s
        /// argv at all — in any revision- or option-shaped form, prefixed or not —
        /// and argv is the one measured fixed shape (hooks pin when off, subcommand,
        /// `--worktree`, `--source=<hex>`, and the two stdin-channel flags), with no
        /// bare `--` anywhere. Exactly what the existing
        /// `restore_uses_the_stdin_pathspec_channel_and_never_a_bare_dash_dash`
        /// asserts by hand for `a.txt`/`b.txt`; here for every generated selection,
        /// including the pathological single-file selection `["--"]`.
        #[test]
        fn restore_argv_is_paths_invariant_and_never_carries_a_pathspec(paths in hostile_repo_paths(), run_hooks in any::<bool>()) {
            let request = RestoreRequest {
                commit: oid(0xab),
                paths,
                run_hooks,
            };
            let argv = restore_argv(&request);
            let mut expected: Vec<String> = Vec::new();
            if !run_hooks {
                expected.push("-c".to_string());
                expected.push("core.hooksPath=".to_string());
            }
            expected.push("restore".to_string());
            expected.push("--worktree".to_string());
            expected.push("--source=ab00000000000000000000000000000000000000".to_string());
            expected.extend(PATHSPEC_FILE_OPTIONS.iter().map(|value| value.to_string()));
            prop_assert_eq!(&argv, &expected);
            // The vocabulary check independently of the shape check: no separator,
            // no magic prefix, so no path — however shaped — can be in argv.
            prop_assert!(!argv.iter().any(|value| value == "--"));
            prop_assert!(!argv.iter().any(|value| value.contains(PATHSPEC_LITERAL)));
        }
    }

    /// The record framing survives because [`RepoPath::new`] refuses NUL, and this is the
    /// one test that says so at the channel that would break.
    ///
    /// `pathspec_input` frames records by *appending* a real NUL delimiter, so an embedded
    /// NUL is structurally indistinguishable from the delimiter: one requested path would
    /// reach git as two queries, the first (`:(literal)we`) naming a path the user never
    /// selected. The argv channel is worse at the OS boundary — the same path inside
    /// `revert::pathspec_args` truncates at the NUL when converted to a C string for the
    /// spawn. `eol::build_attr_request` refuses the same input at its own payload
    /// (`AttrRequestError::NulInPath`); the guard now sits one level up, at the type, so
    /// every channel gets it without each one remembering.
    ///
    /// Written as a refusal *and* a framing count, because either half alone would pass if
    /// the other regressed: a constructor that rejects NUL but a payload builder that gains
    /// a second delimiter would keep this test green if it only asserted one.
    #[test]
    fn a_nul_path_is_refused_so_one_request_is_one_record() {
        assert_eq!(
            RepoPath::new("we\0ird.txt"),
            Err(RepoPathError::ContainsNul),
            "a path carrying the framing delimiter must not be constructible"
        );
        // The wire/cache door goes through the same check — `Deserialize` is hand-written
        // for exactly this, so a crafted cache entry cannot smuggle a live path with one.
        assert!(
            serde_json::from_str::<RepoPath>("\"we\\u0000ird.txt\"").is_err(),
            "the deserialization door must not be the second, unguarded one"
        );
        let path = RepoPath::new("weird.txt").expect("the same path without the NUL");
        let payload = pathspec_input(std::slice::from_ref(&path));
        let text = String::from_utf8(payload).expect("payload is utf-8");
        // One request, one record, one trailing empty fragment from the final terminator.
        let records: Vec<&str> = text.split('\0').collect();
        assert_eq!(
            records,
            vec![format!("{PATHSPEC_LITERAL}weird.txt").as_str(), ""]
        );
    }

    proptest! {
        /// The framing invariant the whole stdin channel rests on: the payload is exactly
        /// one terminator per request, so `split('\\0')` yields `paths.len() + 1`
        /// fragments. It holds because no `RepoPath` can hold the delimiter — which is
        /// what makes it a property worth generating rather than a single example, since
        /// the hostile pool covers every *other* byte that could confuse a parser.
        #[test]
        fn one_request_is_one_record_on_the_stdin_channel(paths in hostile_repo_paths()) {
            let payload = pathspec_input(&paths);
            let text = String::from_utf8(payload)
                .expect("pathspec payload is utf-8 by construction");
            let fragments: Vec<&str> = text.split('\0').collect();
            prop_assert_eq!(fragments.len(), paths.len() + 1);
            prop_assert_eq!(fragments.last(), Some(&""));
            for (index, path) in paths.iter().enumerate() {
                prop_assert_eq!(
                    fragments[index],
                    format!("{PATHSPEC_LITERAL}{}", path.display()),
                    "record {:?} is not one request",
                    fragments[index]
                );
            }
        }
    }
}
