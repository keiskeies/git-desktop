//! Repository location for the open flow (DESIGN.md 2.13.4 「打开文件夹」).
//! The user drops a folder, types a path, or runs `git-desktop .`; this module
//! answers the one question that decides the whole flow: *what is this path*.
//!
//! The logic is deliberately pure filesystem work — no process spawn, no git
//! binary, no engine — for three reasons: the CLI entry point must be able to
//! call it before any engine or session exists (2.13.4 「命令行」), every branch
//! is unit-testable from a temporary directory tree, and the answer is cheap
//! enough that the UI can run it on every drop without a progress dialog.
//!
//! Order of answers, matching the spec order:
//! 1. **Upward search** for the nearest `.git` — a directory *or* a file. The
//!    `.git` file is git's worktree/submodule pointer (`gitdir: …`); the engine
//!    adapters open both forms (the gix and libgit2 discovery lanes resolve a
//!    `.git` file down to its admin directory), and the locator only needs the
//!    containing folder because that folder is the root every engine consumes.
//! 2. Otherwise a **bounded child scan** for repositories below the folder.
//! 3. Otherwise a typed [`FailureReason`] the UI maps to distinct error-card
//!    copy (5.10 「错误态」).
//!
//! Nothing is ever opened implicitly: a folder containing several repositories
//! yields the full candidate list plus an honesty flag, and the UI asks — the
//! spec's 「不自动全部打开」 rule is what keeps one drop from spawning ten
//! sessions, ten watchers and one trust banner each.

use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};

/// Directories the child scan never descends into, matched case-insensitively
/// (on Windows the namespace itself is case-insensitive, so `Target\` behaves
/// exactly like `target\` and must be treated identically).
///
/// Basis per entry is the open flow's question — "could a *repository* be
/// hiding under here" — which is not the module detector's question, so the
/// list in [`crate::adapters::modules`] is deliberately not reused (it is also
/// private to that adapter): `target` and `node_modules` are the two names the
/// spec fixes by hand (2.13.4 「忽略 target/node_modules」); `build` and `out` are
/// the IDE/Gradle output folders that same detector skips, kept here because a
/// build tree with vendored checkouts inside is exactly the flood this list
/// exists to suppress; `dist` is their bundler-era counterpart; `vendor` is the
/// Go/Ruby convention of copying whole repositories *with their `.git`
/// directories* next to the sources — without this entry every vendored
/// dependency would surface as an open candidate.
const SKIPPED_DIRS: &[&str] = &["target", "node_modules", "build", "out", "dist", "vendor"];

/// Suffix that marks a *bare* repository shape; see [`is_repository`].
const BARE_SUFFIX: &str = ".git";

/// Child-scan depth, counted in folders below the dropped path (direct
/// children are depth 1).
///
/// Basis: DESIGN.md 2.13.4 fixes the value at 3 (「扫描深度 3」). It is a *UX*
/// bound, not a walk bound — unlike `MAX_DEPTH = 32` in
/// [`crate::adapters::modules`], which exists to stop runaway output trees
/// during module detection and is a different concern on a different call
/// budget. Three levels cover the `group/team/repo` and `src/repo` layouts
/// people actually keep while keeping the scan's IO proportional to the folder
/// the user pointed at; a deeper layout means the user dropped a root the
/// chooser cannot flatten usefully, and the right advice is "open a narrower
/// folder", not a wider scan.
pub const DEFAULT_SCAN_DEPTH: usize = 3;

/// How many levels the upward search climbs out of the dropped folder.
///
/// Basis: Windows' legacy `MAX_PATH` (260) divided by a realistic path segment
/// (~16 characters including the separator) is ~16 levels, so this covers every
/// depth a person actually works at while refusing the pathological case: an
/// unbounded walk (what `git rev-parse` does) from a deep temp or build path
/// would happily discover some unrelated repository near the drive root and
/// open *that*. A wrong repository is worse than an error card, because the
/// card at least shows the path it examined (5.10).
pub const MAX_UPWARD_LEVELS: usize = 16;

/// Cap on the number of candidates one scan reports.
///
/// Basis: the chooser's own budget. A chooser row renders two lines of text,
/// and dialog lists cap at `--ag-menu-max-h` (560 px, tokens.css), so roughly
/// 12 rows are visible; at 50 rows the user scrolls four screens before "pick a
/// narrower folder" is unambiguously the faster action — a directory holding
/// more repositories than that was not a choice the dialog can present anyway.
/// The same number keeps the IPC payload far inside the 1 MB message budget
/// (4.10) and, because the scan *stops* here, bounds the filesystem walk over a
/// folder that turns out to be an archive of clones.
pub const MAX_CANDIDATES: usize = 50;

/// The scan bounds, public so a caller (or a test) can tighten them without
/// touching the algorithm. Defaults carry the documented constants above.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiscoverConfig {
    /// Child-scan depth; see [`DEFAULT_SCAN_DEPTH`].
    pub scan_depth: usize,
    /// Upward search bound; see [`MAX_UPWARD_LEVELS`].
    pub max_upward_levels: usize,
    /// Candidate cap; see [`MAX_CANDIDATES`].
    pub max_candidates: usize,
}

impl Default for DiscoverConfig {
    fn default() -> Self {
        Self {
            scan_depth: DEFAULT_SCAN_DEPTH,
            max_upward_levels: MAX_UPWARD_LEVELS,
            max_candidates: MAX_CANDIDATES,
        }
    }
}

/// Why the path yielded no repository, as a *type* rather than a string: each
/// variant needs different copy and a different follow-up (5.10 「错误态」
/// 统一组件), and inventing that mapping in the UI from an error string is how
/// "path too long" starts being reported as "not found".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureReason {
    /// Nothing exists at the path (or its lookup failed in a way no user
    /// action distinguishes from absence, e.g. a name the platform refuses).
    NotFound,
    /// The path exists but is not a directory — a dropped *file* is the common
    /// case, and it deserves different copy than a missing path.
    NotDirectory,
    /// The path itself cannot be read. The card can say so plainly; nothing
    /// was guessed.
    PermissionDenied,
    /// The folder is readable, holds no repository, and none was found below
    /// it within the scan depth. The advice is clone/init/choose elsewhere —
    /// not retry.
    NotFoundBelow,
}

/// One repository discovered below the dropped folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredRepo {
    /// Canonical filesystem path (symlink- and verbatim-resolved), which is
    /// what deduplication compares and what the engine should be asked to
    /// open.
    pub root: PathBuf,
    /// Slash-separated path relative to the dropped folder — the label the
    /// chooser shows. Falls back to the absolute display path for the rare
    /// Windows junction that survives [`SKIPPED_DIRS`] pointing outside the
    /// scan (see [`relative_path`]).
    pub relative_path: String,
    /// Levels below the dropped folder (always ≥ 1: the folder itself is
    /// answered by [`Discovery::Repository`], never by a candidate row).
    pub depth: usize,
}

/// What the dropped/typed path turned out to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Discovery {
    /// The path is (or sits inside) a repository. `levels_up` is 0 when the
    /// path itself is the root and ≥ 1 when the root was found in an ancestor,
    /// which is what lets the UI say "found in the parent directory".
    Repository { root: PathBuf, levels_up: usize },
    /// A plain folder containing repositories. `candidates` is sorted
    /// shallow-first, then case-insensitively by relative path, so the list
    /// never reorders between refreshes; `truncated` follows the
    /// `deviationTruncated` precedent
    /// ([`crate::api::advanced::SubmoduleListDto`]): `true` means the cap was
    /// reached and more may exist, so the UI must offer "refine the path"
    /// instead of claiming completeness.
    Container {
        candidates: Vec<DiscoveredRepo>,
        truncated: bool,
    },
    /// Nothing to open; the reason decides the card.
    Failure(FailureReason),
}

/// Locate what `path` means using the documented default bounds.
pub fn discover(path: &Path) -> Discovery {
    discover_with(path, &DiscoverConfig::default())
}

/// [`discover`] with explicit bounds (tests, and any future caller that wants
/// a cheaper or deeper scan).
pub fn discover_with(path: &Path, config: &DiscoverConfig) -> Discovery {
    // Canonicalizing once up front buys three things: `\\?\` extended paths
    // (long-path-safe IO for the rest of the walk), a stable dedup key, and a
    // single NotFound/PermissionDenied decision point. A trailing separator or
    // mixed slash style collapses here, which is also what makes the same
    // folder compare equal no matter how the caller spelled it.
    let canonical = match path.canonicalize() {
        Ok(canonical) => canonical,
        Err(error) => return Discovery::Failure(failure_from_io(&error)),
    };
    match canonical.metadata() {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return Discovery::Failure(FailureReason::NotDirectory),
        Err(error) => return Discovery::Failure(failure_from_io(&error)),
    }
    if let Some((root, levels_up)) = find_repository_upward(&canonical, config.max_upward_levels) {
        return Discovery::Repository { root, levels_up };
    }
    let (candidates, truncated) = scan_children(&canonical, config);
    if candidates.is_empty() && !truncated {
        return Discovery::Failure(FailureReason::NotFoundBelow);
    }
    // `candidates.is_empty() && truncated` stays a Container: the cap was 0
    // and a repository exists — answering NotFoundBelow would claim the
    // opposite of what the scan proved.
    Discovery::Container {
        candidates,
        truncated,
    }
}

/// Walk from `start` towards the filesystem root, returning the first
/// repository directory and how many `parent()` steps up it was (0 = `start`
/// itself). The parent chain strictly shrinks, so it terminates at the root
/// without a visited-set; [`MAX_UPWARD_LEVELS`] bounds it long before that for
/// the product reasons documented there. A directory that cannot be read is
/// simply not a repository ([`is_repository`] swallows the error) and the walk
/// continues — a protected ancestor must not mask a repository two levels down.
fn find_repository_upward(start: &Path, max_levels: usize) -> Option<(PathBuf, usize)> {
    let mut current = start.to_path_buf();
    for levels_up in 0..=max_levels {
        if is_repository(&current) {
            return Some((current, levels_up));
        }
        current = current.parent()?.to_path_buf();
    }
    None
}

/// Recognise a repository directory by its on-disk shape only.
///
/// Two shapes count:
/// * a `.git` entry — **directory or file**. The file is git's worktree /
///   submodule pointer (a `gitdir: …` line); both make the containing folder
///   the root the engine opens. A `.git` *symlink* is refused, the same
///   "never follow links" rule [`crate::adapters::modules`] applies: it would
///   point the UI at a root outside the path the user examined.
/// * the bare shape: a directory *named* `<something>.git` that holds both a
///   `HEAD` file and an `objects` directory. Basis: `git clone --bare` and
///   `git init --bare` produce exactly this convention, and requiring the name
///   suffix *and* both entries suppresses both failure directions — scratch
///   folders named `notes.git` without a repository, and ordinary folders that
///   merely contain a file called `HEAD`. The locator only routes; if the
///   heuristic ever misfires, the engine's own open reports the real error.
fn is_repository(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let bare_shape = dir
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.len() > BARE_SUFFIX.len() && name.to_ascii_lowercase().ends_with(BARE_SUFFIX)
        });
    let mut head = false;
    let mut objects = false;
    for entry in entries.flatten() {
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == ".git" {
            if file_type.is_dir() || file_type.is_file() {
                return true;
            }
            continue;
        }
        if bare_shape {
            if file_type.is_file() && name == "HEAD" {
                head = true;
            } else if file_type.is_dir() && name == "objects" {
                objects = true;
            }
            if head && objects {
                return true;
            }
        }
    }
    false
}

/// Breadth-first scan of the dropped folder's children.
///
/// BFS plus per-directory sorted children makes the discovery order — and
/// therefore *which* candidates survive [`MAX_CANDIDATES`] — deterministic
/// across refreshes; the final sort then pins the visible order exactly
/// (shallow first, case-insensitive path). The root itself is not re-checked
/// (the upward phase already answered for it), so only levels ≥ 1 can become
/// candidates. A directory that is itself a repository is recorded and never
/// descended into: nested `.git` folders under a repository are submodules and
/// worktrees the outer repository already represents, and opening the outer is
/// the spec's answer for them — this also keeps the walk off monorepo
/// checkouts, which can hold real depth.
fn scan_children(scan_root: &Path, config: &DiscoverConfig) -> (Vec<DiscoveredRepo>, bool) {
    let mut candidates: Vec<DiscoveredRepo> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut truncated = false;
    // (directory, depth below scan_root). The root enters at 0 and is only
    // ever used to seed its children.
    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    queue.push_back((scan_root.to_path_buf(), 0));
    while let Some((dir, depth)) = queue.pop_front() {
        if depth > 0 && is_repository(&dir) {
            if candidates.len() >= config.max_candidates {
                // The cap is reached *at* a repository: by construction more
                // candidates exist (this one), so `truncated` is exact here.
                truncated = true;
                break;
            }
            // Re-canonicalize per candidate rather than trusting the joined
            // path: two Windows junctions (which `file_type` does not always
            // report as links — see the [`crate::adapters::modules`] header)
            // can surface the same repository under two spellings, and the
            // chooser showing it twice is the dedup failure this set exists
            // for. A candidate that cannot be canonicalized vanished mid-scan
            // and is skipped, not fatal.
            let Ok(canonical) = dir.canonicalize() else {
                continue;
            };
            if seen.insert(canonical.clone()) {
                candidates.push(DiscoveredRepo {
                    relative_path: relative_path(scan_root, &canonical),
                    depth,
                    root: canonical,
                });
            }
            continue;
        }
        if depth >= config.scan_depth {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            // Permission denied, vanished mid-scan, or a flaky network share:
            // a subtree this process cannot read cannot yield a candidate —
            // and cannot yield one the user could act on either, because
            // opening that repository would need the same permission. So the
            // list stays complete *for everything openable*; `truncated`
            // stays reserved for the explicit cap, which is the only
            // incompleteness the UI has to apologize for.
            continue;
        };
        let mut children: Vec<(PathBuf, String)> = Vec::new();
        for entry in entries.flatten() {
            // `DirEntry::file_type` is lstat-based, so `is_dir` alone already
            // excludes symlinks/junctions to directories — links are never
            // followed, per the module rule this scan mirrors.
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            // `.`-prefixed directories are tool state (`.cache`, `.venv`,
            // `.Trash`), not source layouts, and the scan's `.git` detection
            // happens on the parent instead — so skipping them costs nothing
            // the flow needs. One blanket rule beats a curated denylist: any
            // dot-directory a tool invents tomorrow is skipped today.
            if name.starts_with('.')
                || SKIPPED_DIRS
                    .iter()
                    .any(|skip| name.eq_ignore_ascii_case(skip))
            {
                continue;
            }
            children.push((entry.path(), name));
        }
        children.sort_by(|left, right| {
            left.1
                .to_lowercase()
                .cmp(&right.1.to_lowercase())
                .then_with(|| left.1.cmp(&right.1))
        });
        queue.extend(children.into_iter().map(|(path, _)| (path, depth + 1)));
    }
    // UI-visible order: shallow first (a `repos/` drop should read top-down),
    // then case-insensitively by the label the row shows, then case-sensitively
    // as a total-order tiebreaker for case-sensitive filesystems. Sorting on
    // the *display* path rather than the raw one keeps the order identical to
    // what the list shows, which is what "must not reorder between refreshes"
    // promises the user.
    candidates.sort_by(|left, right| {
        left.depth
            .cmp(&right.depth)
            .then_with(|| {
                left.relative_path
                    .to_lowercase()
                    .cmp(&right.relative_path.to_lowercase())
            })
            .then_with(|| left.relative_path.cmp(&right.relative_path))
    });
    (candidates, truncated)
}

/// `canonical` relative to the scan root as a slash-separated label (the same
/// convention `RepoPath` uses).
fn relative_path(scan_root: &Path, canonical: &Path) -> String {
    let Ok(relative) = canonical.strip_prefix(scan_root) else {
        // Reachable only through a Windows junction that `file_type` did not
        // report as a link (the quirk [`crate::adapters::modules`] documents)
        // and whose target sits outside the scan root. The repository behind
        // it is still real, so the row shows the absolute display path rather
        // than a fabricated escape path.
        return display_path(canonical);
    };
    let mut joined = String::new();
    for component in relative.components() {
        if !joined.is_empty() {
            joined.push('/');
        }
        joined.push_str(&component.as_os_str().to_string_lossy());
    }
    joined
}

/// Strip the Windows verbatim prefix (`\\?\`) so the UI shows `D:\repo`
/// instead of the extended-length form `canonicalize` produces — the same
/// contract as [`crate::app::display_path`], copied rather than imported
/// because the domain layer must not depend on the app layer (the
/// [`crate::domain`] module header fixes that direction). Long-path handling
/// therefore ends here: the walk runs on canonical (`\\?\`-prefixed on
/// Windows) paths so deep trees are IO-safe, and every user-visible string is
/// un-prefixed at this boundary.
fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy().to_string();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text
    }
}

/// Map a failed path lookup onto a user-facing reason. `PermissionDenied`
/// stands alone because the card can say so and suggest elevation; every other
/// lookup failure (invalid name, name too long, symlink loop) means "no
/// readable directory here" with the same follow-up, so collapsing them into
/// `NotFound` is honest rather than lossy.
fn failure_from_io(error: &std::io::Error) -> FailureReason {
    match error.kind() {
        std::io::ErrorKind::PermissionDenied => FailureReason::PermissionDenied,
        _ => FailureReason::NotFound,
    }
}

/// Wire form of [`FailureReason`]; the UI maps each variant to its own
/// message key (5.10), so the card never guesses from a string.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryReasonDto {
    NotFound,
    NotDirectory,
    PermissionDenied,
    NotFoundBelow,
}

impl From<FailureReason> for DiscoveryReasonDto {
    fn from(reason: FailureReason) -> Self {
        match reason {
            FailureReason::NotFound => Self::NotFound,
            FailureReason::NotDirectory => Self::NotDirectory,
            FailureReason::PermissionDenied => Self::PermissionDenied,
            FailureReason::NotFoundBelow => Self::NotFoundBelow,
        }
    }
}

/// One chooser row: the absolute path to open plus the label to show.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RepoCandidateDto {
    /// Absolute path, verbatim-prefix-stripped for display and openable by
    /// `repo_open` unchanged.
    pub path: String,
    /// Path relative to the scanned folder, slash-separated — the row label.
    pub relative_path: String,
    /// Levels below the scanned folder (see [`DiscoveredRepo::depth`]).
    pub depth: u32,
}

/// Wire form of [`Discovery`] (DESIGN.md 2.13.4). A tagged union rather than
/// three nullable fields because the phases are exclusive: a response that
/// carried both a repository and candidates would let the UI render a
/// contradiction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum DiscoveryDto {
    Repository {
        root: String,
        levels_up: u32,
    },
    Container {
        candidates: Vec<RepoCandidateDto>,
        truncated: bool,
    },
    Failure {
        reason: DiscoveryReasonDto,
    },
}

impl From<Discovery> for DiscoveryDto {
    fn from(discovery: Discovery) -> Self {
        match discovery {
            Discovery::Repository { root, levels_up } => Self::Repository {
                root: display_path(&root),
                levels_up: levels_up as u32,
            },
            Discovery::Container {
                candidates,
                truncated,
            } => Self::Container {
                candidates: candidates
                    .into_iter()
                    .map(|candidate| RepoCandidateDto {
                        path: display_path(&candidate.root),
                        relative_path: candidate.relative_path,
                        depth: candidate.depth as u32,
                    })
                    .collect(),
                truncated,
            },
            Discovery::Failure(reason) => Self::Failure {
                reason: reason.into(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// Temporary-tree fixture in the style of [`crate::adapters::modules`]'
    /// tests: every test builds the exact on-disk shapes it asserts on, using
    /// the same fake-repository conventions the locator itself recognizes
    /// (a `.git` directory, a `.git` file, or the bare `<name>.git` shape).
    struct Tree {
        dir: TempDir,
    }

    impl Tree {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            // The upward search reads the temp directory's ancestors. If the
            // machine happens to keep a real repository above TEMP (some build
            // roots do), every `NotFoundBelow` expectation below turns false —
            // fail here with an environment explanation instead of inside an
            // unrelated assertion.
            let mut current = dir.path().parent();
            for _ in 0..MAX_UPWARD_LEVELS {
                let Some(ancestor) = current else { break };
                assert!(
                    !is_repository(ancestor),
                    "test environment: {} is a repository; the upward search would find it",
                    ancestor.display()
                );
                current = ancestor.parent();
            }
            Self { dir }
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }

        fn mkdir(&self, rel: &str) -> PathBuf {
            let path = self.path().join(rel);
            std::fs::create_dir_all(&path).expect("mkdir fixture");
            path
        }

        fn touch(&self, rel: &str) -> PathBuf {
            let path = self.path().join(rel);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("mkdir parent");
            }
            std::fs::write(&path, "").expect("write fixture file");
            path
        }

        /// A non-bare repository: a folder with a `.git` directory.
        fn repo(&self, rel: &str) -> PathBuf {
            let path = self.mkdir(rel);
            std::fs::create_dir_all(path.join(".git")).expect("mkdir .git");
            path
        }

        /// Worktree/submodule shape: a folder with a `.git` *file*. The
        /// pointer content is inert — the locator only inspects the shape.
        fn repo_file(&self, rel: &str) -> PathBuf {
            let path = self.mkdir(rel);
            std::fs::write(path.join(".git"), "gitdir: /elsewhere/.git/worktrees/x\n")
                .expect("write .git pointer");
            path
        }

        /// Bare repository shape: `<name>.git` holding `HEAD` and `objects/`.
        fn bare(&self, rel: &str) -> PathBuf {
            let path = self.mkdir(rel);
            std::fs::write(path.join("HEAD"), "ref: refs/heads/main\n").expect("write HEAD");
            std::fs::create_dir_all(path.join("objects")).expect("mkdir objects");
            path
        }
    }

    /// The exact key the locator dedups and returns on, computed the same way
    /// production does — fixtures compare against canonical paths, never the
    /// raw (possibly `\\?\`-less or differently spelled) join.
    fn canon(path: &Path) -> PathBuf {
        path.canonicalize().expect("canonicalize fixture path")
    }

    fn config(
        scan_depth: usize,
        max_upward_levels: usize,
        max_candidates: usize,
    ) -> DiscoverConfig {
        DiscoverConfig {
            scan_depth,
            max_upward_levels,
            max_candidates,
        }
    }

    fn expect_container(discovery: Discovery) -> (Vec<DiscoveredRepo>, bool) {
        match discovery {
            Discovery::Container {
                candidates,
                truncated,
            } => (candidates, truncated),
            other => panic!("expected Container, got {other:?}"),
        }
    }

    fn labels(candidates: &[DiscoveredRepo]) -> Vec<&str> {
        candidates
            .iter()
            .map(|candidate| candidate.relative_path.as_str())
            .collect()
    }

    #[test]
    fn path_that_is_itself_a_repository_answers_directly() {
        let tree = Tree::new();
        let root = tree.repo("work");
        assert_eq!(
            discover(&root),
            Discovery::Repository {
                root: canon(&root),
                levels_up: 0,
            }
        );
    }

    #[test]
    fn repository_in_an_ancestor_reports_levels_up() {
        let tree = Tree::new();
        let root = tree.repo("myrepo");
        let deep = tree.mkdir("myrepo/src/deep");
        assert_eq!(
            discover(&deep),
            Discovery::Repository {
                root: canon(&root),
                levels_up: 2,
            }
        );
    }

    #[test]
    fn upward_search_stops_at_its_bound() {
        let tree = Tree::new();
        tree.repo("myrepo");
        let deep = tree.mkdir("myrepo/a/b/c");
        // Bound 1 checks `c` and `b` only; the repository sits three levels
        // up, beyond it — and the empty folder below yields the error card
        // rather than a surprise repository found "somewhere above" (the
        // product reasoning documented on MAX_UPWARD_LEVELS).
        assert_eq!(
            discover_with(&deep, &config(DEFAULT_SCAN_DEPTH, 1, MAX_CANDIDATES)),
            Discovery::Failure(FailureReason::NotFoundBelow)
        );
    }

    #[test]
    fn git_file_pointer_counts_as_repository() {
        let tree = Tree::new();
        let worktree = tree.repo_file("wt/checkout");
        assert_eq!(
            discover(&worktree),
            Discovery::Repository {
                root: canon(&worktree),
                levels_up: 0,
            }
        );
    }

    #[test]
    fn bare_repository_shape_counts_as_repository() {
        let tree = Tree::new();
        let bare = tree.bare("srv/nested.git");
        assert_eq!(
            discover(&bare),
            Discovery::Repository {
                root: canon(&bare),
                levels_up: 0,
            }
        );
    }

    #[test]
    fn git_named_folder_without_repository_shape_is_not_a_repository() {
        let tree = Tree::new();
        // The name suffix alone must not count...
        tree.touch("notes.git/README.md");
        // ...nor either half of the bare shape on its own.
        tree.touch("half.git/HEAD");
        tree.mkdir("other.git/objects");
        assert_eq!(
            discover(tree.path()),
            Discovery::Failure(FailureReason::NotFoundBelow)
        );
    }

    #[test]
    fn child_scan_stops_at_its_depth_bound() {
        let tree = Tree::new();
        tree.repo("a/b/c/d");
        // Default depth 3 never opens `a/b/c`, so the depth-4 repository is
        // invisible — the error card's "choose a narrower folder" advice.
        assert_eq!(
            discover(tree.path()),
            Discovery::Failure(FailureReason::NotFoundBelow)
        );
        let (candidates, truncated) = expect_container(discover_with(
            tree.path(),
            &config(4, MAX_UPWARD_LEVELS, MAX_CANDIDATES),
        ));
        assert!(!truncated);
        assert_eq!(labels(&candidates), vec!["a/b/c/d"]);
        assert_eq!(candidates[0].depth, 4);
        assert_eq!(candidates[0].root, canon(&tree.path().join("a/b/c/d")));
    }

    #[test]
    fn child_scan_never_descends_into_build_and_dependency_dirs() {
        let tree = Tree::new();
        // Spec-named (`target`, `node_modules`), detector-derived (`build`,
        // `out`, `dist`) and vendoring (`vendor`) entries, plus the uppercase
        // spelling Windows must treat identically.
        for rel in [
            "node_modules/pkg",
            "TARGET/release",
            "build/gen",
            "out/artifacts",
            "dist/bundle",
            "vendor/dep",
        ] {
            tree.repo(&format!("{rel}/nested"));
        }
        assert_eq!(
            discover(tree.path()),
            Discovery::Failure(FailureReason::NotFoundBelow)
        );
    }

    #[test]
    fn child_scan_skips_hidden_directories() {
        let tree = Tree::new();
        tree.repo(".cache/clone");
        tree.repo(".venv/lib");
        assert_eq!(
            discover(tree.path()),
            Discovery::Failure(FailureReason::NotFoundBelow)
        );
    }

    #[test]
    fn candidate_cap_marks_truncation_exactly() {
        let tree = Tree::new();
        for name in ["r1", "r2", "r3"] {
            tree.repo(name);
        }
        // Exactly at the cap: complete list, no truncation flag.
        let (candidates, truncated) = expect_container(discover_with(
            tree.path(),
            &config(DEFAULT_SCAN_DEPTH, MAX_UPWARD_LEVELS, 3),
        ));
        assert!(!truncated, "a list that fit the cap is complete");
        assert_eq!(labels(&candidates), vec!["r1", "r2", "r3"]);
        // Past the cap: the list is shortened and says so — never presented
        // as complete (the `deviationTruncated` precedent).
        let (candidates, truncated) = expect_container(discover_with(
            tree.path(),
            &config(DEFAULT_SCAN_DEPTH, MAX_UPWARD_LEVELS, 2),
        ));
        assert!(truncated);
        assert_eq!(labels(&candidates), vec!["r1", "r2"]);
        // Degenerate cap 0 still proves *something* exists, so the answer
        // stays a Container rather than lying with NotFoundBelow.
        let (candidates, truncated) = expect_container(discover_with(
            tree.path(),
            &config(DEFAULT_SCAN_DEPTH, MAX_UPWARD_LEVELS, 0),
        ));
        assert!(truncated);
        assert!(candidates.is_empty());
    }

    #[test]
    fn candidates_sort_shallow_first_then_case_insensitively() {
        let tree = Tree::new();
        tree.repo("Zeta");
        tree.repo("alpha");
        tree.repo("mid/deep-repo");
        let (candidates, truncated) = expect_container(discover(tree.path()));
        assert!(!truncated);
        // Depth wins first; within a depth the case-insensitive label order
        // holds regardless of the on-disk casing ("alpha" before "Zeta").
        assert_eq!(labels(&candidates), vec!["alpha", "Zeta", "mid/deep-repo"]);
    }

    #[test]
    fn repository_directories_are_not_descended() {
        let tree = Tree::new();
        tree.repo("outer");
        tree.repo("outer/nested");
        // The nested `.git` is a submodule or worktree the outer repository
        // already represents — one row for the outer root (「不自动全部打开」).
        let (candidates, truncated) = expect_container(discover(tree.path()));
        assert!(!truncated);
        assert_eq!(labels(&candidates), vec!["outer"]);
    }

    #[test]
    fn trailing_separators_and_slash_styles_collapse_to_the_same_answer() {
        let tree = Tree::new();
        std::fs::create_dir_all(tree.path().join(".git")).expect("mkdir .git");
        let expected = Discovery::Repository {
            root: canon(tree.path()),
            levels_up: 0,
        };
        assert_eq!(discover(tree.path()), expected);
        let mut with_separator = tree.path().to_string_lossy().to_string();
        with_separator.push(std::path::MAIN_SEPARATOR);
        assert_eq!(discover(Path::new(&with_separator)), expected);
        #[cfg(windows)]
        {
            let forward_slashed = tree.path().to_string_lossy().replace('\\', "/");
            assert_eq!(discover(Path::new(&forward_slashed)), expected);
        }
    }

    #[test]
    fn links_yield_no_duplicate_and_no_foreign_candidates() {
        let tree = Tree::new();
        let zeta = tree.repo("zeta-repo");
        // Link-creation privileges differ across platforms and developer
        // modes, so each attempt is best-effort: when it fails the assertions
        // below reduce to the same code path (the link simply does not exist).
        // Windows junctions — the spelling `file_type` may report as a real
        // directory — cannot be created from std at all; the per-candidate
        // canonicalize + seen-set is the belt-and-braces against the duplicate
        // they could produce, and this test pins the user-visible invariant
        // (exactly one row, canonical root) under either link behaviour.
        #[cfg(windows)]
        let _ = std::os::windows::fs::symlink_dir(&zeta, tree.path().join("alpha-link"));
        #[cfg(unix)]
        let _ = std::os::unix::fs::symlink(&zeta, tree.path().join("alpha-link"));
        // A `.git` *symlink* is refused by the never-follow rule: `sub` keeps
        // its real-looking pointer but must not open.
        let outside = tree.mkdir("elsewhere-admin");
        tree.touch("elsewhere-admin/HEAD");
        tree.mkdir("sub");
        #[cfg(windows)]
        let _ = std::os::windows::fs::symlink_dir(&outside, tree.path().join("sub/.git"));
        #[cfg(unix)]
        let _ = std::os::unix::fs::symlink(&outside, tree.path().join("sub/.git"));
        let (candidates, truncated) = expect_container(discover(tree.path()));
        assert!(!truncated);
        assert_eq!(labels(&candidates), vec!["zeta-repo"]);
        assert_eq!(candidates[0].root, canon(&zeta));
    }

    #[test]
    fn missing_path_reports_not_found() {
        let tree = Tree::new();
        assert_eq!(
            discover(&tree.path().join("does-not-exist")),
            Discovery::Failure(FailureReason::NotFound)
        );
    }

    #[test]
    fn dropped_file_reports_not_a_directory() {
        let tree = Tree::new();
        let file = tree.touch("notes.txt");
        assert_eq!(
            discover(&file),
            Discovery::Failure(FailureReason::NotDirectory)
        );
    }

    #[test]
    fn readable_folder_without_repositories_reports_not_found_below() {
        let tree = Tree::new();
        tree.touch("readme.md");
        tree.mkdir("src/util");
        assert_eq!(
            discover(tree.path()),
            Discovery::Failure(FailureReason::NotFoundBelow)
        );
    }

    #[test]
    fn io_failures_map_onto_reasons() {
        // `PermissionDenied` gets its own card (elevate/ask); every other
        // lookup failure collapses to NotFound — the honest common advice.
        assert_eq!(
            failure_from_io(&std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
            FailureReason::PermissionDenied
        );
        assert_eq!(
            failure_from_io(&std::io::Error::new(std::io::ErrorKind::NotFound, "nope")),
            FailureReason::NotFound
        );
        assert_eq!(
            failure_from_io(&std::io::Error::other("weird")),
            FailureReason::NotFound
        );
    }

    #[test]
    fn dto_wire_shape_is_tagged_camel_case_with_snake_reasons() {
        let container = DiscoveryDto::from(Discovery::Container {
            candidates: vec![DiscoveredRepo {
                root: PathBuf::from("C:\\work\\repo"),
                relative_path: "repo".to_string(),
                depth: 1,
            }],
            truncated: true,
        });
        assert_eq!(
            serde_json::to_value(&container).expect("serialize container"),
            serde_json::json!({
                "type": "container",
                "candidates": [{ "path": "C:\\work\\repo", "relativePath": "repo", "depth": 1 }],
                "truncated": true,
            })
        );
        let repository = DiscoveryDto::from(Discovery::Repository {
            root: PathBuf::from("C:\\srv\\x.git"),
            levels_up: 2,
        });
        assert_eq!(
            serde_json::to_value(&repository).expect("serialize repository"),
            serde_json::json!({ "type": "repository", "root": "C:\\srv\\x.git", "levelsUp": 2 })
        );
        let failure = DiscoveryDto::from(Discovery::Failure(FailureReason::NotFoundBelow));
        assert_eq!(
            serde_json::to_value(&failure).expect("serialize failure"),
            serde_json::json!({ "type": "failure", "reason": "not_found_below" })
        );
    }

    #[test]
    fn dto_strings_never_leak_the_verbatim_prefix() {
        let tree = Tree::new();
        let root = tree.repo("work");
        let DiscoveryDto::Repository { root: dto_root, .. } = DiscoveryDto::from(discover(&root))
        else {
            panic!("expected repository answer");
        };
        assert!(
            !dto_root.starts_with(r"\\?\"),
            "verbatim prefix leaked into the DTO: {dto_root}"
        );
        assert_eq!(dto_root, display_path(&canon(&root)));
        tree.repo("other");
        let (candidates, _) = expect_container(discover(tree.path()));
        // The container DTO goes through the same strip; check it via the DTO.
        let DiscoveryDto::Container {
            candidates: dto_candidates,
            ..
        } = DiscoveryDto::from(Discovery::Container {
            candidates,
            truncated: false,
        })
        else {
            panic!("expected container answer");
        };
        for candidate in dto_candidates {
            assert!(
                !candidate.path.starts_with(r"\\?\"),
                "verbatim prefix leaked into a candidate: {}",
                candidate.path
            );
        }
    }
}
