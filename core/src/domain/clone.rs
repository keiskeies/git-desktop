//! The clone lane's argument construction and the security question attached to it.
//!
//! Two things live here, and they are related rather than merely adjacent. The first is
//! the argv for `git clone` (DESIGN.md 2.11.1), which used to be assembled inside
//! [`crate::adapters::cli`] — see [`crate::domain::worktree::worktree_add_args`] for why
//! this project builds argv in the domain layer instead: the measured *ordering* is the
//! safety property, and an adapter cannot be unit-tested without a repository and a
//! spawn. The second is the question "is this source a local path", which exists only
//! because of D53③: recursive submodule cloning needs `-c protocol.file.allow=always`,
//! and that override is safe to inject for a folder the user named and unsafe to inject
//! for a repository someone else published.

use crate::domain::hostkey::{parse_ssh_remote, SshRemoteParse};
use std::path::Path;

/// `--recurse-submodules`: clone the recorded submodules too (DESIGN.md 2.11.1
/// 「子模块自动克隆」).
///
/// Named because its *absence* is the default the user gets when the dialog's Submodules
/// checkbox is off, and a test has to be able to say so without repeating the literal.
pub const RECURSE_OPTION: &str = "--recurse-submodules";

/// `--shallow-submodules`: truncate the history of submodules cloned in the same command.
///
/// Not the same switch as a clone depth, and the distinction is load-bearing (D53⑤,
/// measured in the D53 round): `--recurse-submodules` alone clones children **in full**,
/// so a dialog that ticks "shallow" and "submodules" and sends only `--depth` delivers a
/// repository whose children carry the entire history the user just asked not to download.
/// The converse is why this is never sent without [`RECURSE_OPTION`]: git documents it as
/// a modifier of `--recurse-submodules`, so there is nothing for it to modify otherwise.
pub const SHALLOW_SUBMODULES_OPTION: &str = "--shallow-submodules";

/// `-c protocol.file.allow=always`, as one pre-subcommand override.
///
/// This is [`crate::domain::submodule::LOCAL_TRANSPORT_OPTION`] with the same value, and
/// it deliberately *is* that constant rather than a copy: the clone lane and the submodule
/// lane are two entry points to one policy, and two spellings drift the moment one of them
/// is narrowed. See the submodule lane's doc comment for the CVE-2022-39253 posture this
/// overrides and for the measurement showing the value never reaches a config file.
pub use crate::domain::submodule::LOCAL_TRANSPORT_OPTION;

/// What the user pointed the clone at.
///
/// The enum exists to answer one question — may this clone inject
/// [`LOCAL_TRANSPORT_OPTION`]? — and it answers it by *class* rather than by pattern list,
/// because the dangerous case is the one that looks convenient: an http or ssh repository
/// whose `.gitmodules` names a local folder. Injecting the override there lets a
/// repository author instruct this application to copy an arbitrary directory off the
/// user's machine (D53③), and the copy arrives looking like source code the user then
/// commits or shares. A folder the user typed themselves cannot do that: they already
/// named the directory, so the clone discloses nothing they did not already point at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoSource {
    /// A path on this machine: absolute, relative, `~`, a drive letter, a UNC share, or a
    /// `file://` URL.
    Local,
    /// A URL or scp-style endpoint that reaches the network: `http(s)://`, `ssh://`,
    /// `git://`, `rsync://`, or `user@host:path`.
    Network,
}

/// Classify a clone source.
///
/// The rule is git's own rule, which is the only defensible one here: an argument that is
/// not a URL is a path. So instead of enumerating path spellings — which on Windows means
/// drive letters, UNC, forward slashes, backslashes, drive-relative `D:foo` and more, with
/// a false "network" classification costing a silently refused clone — this asks the one
/// question that has an already-tested answer. [`parse_ssh_remote`] was written to decide
/// "will this spawn ssh", and it already handles the two cases that make a colon ambiguous
/// on Windows (`C:\repo` and `git@github.com:org/repo.git`, hostkey.rs:195-219). Anything
/// it calls an ssh endpoint is network; any other `scheme://` is network; everything else
/// is a path.
///
/// Fail-safe direction: an unclassified source is `Network`, which refuses the transport
/// override. The cost is one actionable `transport 'file' not allowed` on an exotic local
/// spelling, which the submodule lane already turns into `E_SUBMODULE_TRANSPORT_BLOCKED`;
/// the cost of the opposite mistake is the D53③ injection.
pub fn classify_source(url: &str) -> RepoSource {
    let url = url.trim();
    // An empty source names nothing, and "not a URL" does not make it a path: no path is the empty
    // string, and classifying it as one would hand the file-transport override to a command that
    // cannot clone anything at all. Callers refuse an empty URL upstream (the dialog validates the
    // field), so this arm exists only to decide what happens if a future caller forgets to — and
    // the fail-safe direction documented above is the one that takes no risk.
    if url.is_empty() {
        return RepoSource::Network;
    }
    if let Some(scheme_end) = url.find("://") {
        // Scheme is case-insensitive per RFC 3986 and git lowercases it when parsing.
        let scheme = url[..scheme_end].to_ascii_lowercase();
        return if scheme == "file" {
            RepoSource::Local
        } else {
            RepoSource::Network
        };
    }
    // No scheme: scp-style endpoints are network, and `parse_ssh_remote` is the tested
    // arbiter of that. Its `NotSsh` arm explicitly rejects the path-looking starts
    // (`/x`, `./x`, `../x`, `~`) and single-letter drive hosts, so falling through to
    // `Local` cannot swallow `git@host:path`.
    if matches!(parse_ssh_remote(url), SshRemoteParse::Endpoint(_)) {
        return RepoSource::Network;
    }
    RepoSource::Local
}

/// Whether one clone may carry [`LOCAL_TRANSPORT_OPTION`].
///
/// `true` only when the user asked for submodules **and** the source is local
/// ([`classify_source`]). Both halves are required: without the first there are no
/// submodules to fetch and the override is pure risk with no function; without the second
/// the override serves a remote repository's `.gitmodules` rather than the user's own
/// directory (D53③). The submodule write lane reaches the same value by the opposite road
/// — an explicit user click after reading the blocked URL — because there the parent is
/// usually a network repository and its folder could not be justified from the URL alone.
///
/// The override is still required *after* [`normalize_source`] rewrites a path into a
/// `file` URL — measured, because the rewrite looks like it could be the whole answer:
/// `git clone --depth 1 --recurse-submodules file:///D:/…/parent` with an isolated config
/// exits 1 with `fatal: transport 'file' not allowed` on every child while leaving the
/// parent fully usable (probe53 `N3.clone-fileurl`). The check is on the transport, not on
/// how the path was spelled.
pub fn allow_local_transport(url: &str, recurse_submodules: bool) -> bool {
    recurse_submodules && matches!(classify_source(url), RepoSource::Local)
}

/// The source string for one clone, given the options it will run with.
///
/// Two measured failures are the only reasons this function exists, and each rewrites a
/// case it can prove rather than "all local paths":
///
/// 1. **A shallow promise does not survive a path-form local clone of the children.**
///    `--no-local` — which is what keeps the *parent* shallow (see [`clone_args`]) — is a
///    per-clone flag with no submodule equivalent, so the children git spawns for
///    `--recurse-submodules` fall back to implicit local clones. Measured on identical
///    fixtures: path form + `--no-local --depth 1 --recurse-submodules --shallow-submodules`
///    leaves the parent shallow and every child at full history, printing
///    `warning: --depth is ignored in local clones; use file:// instead.` once per child;
///    the `file://` spelling of the same source gives parent *and* children *and* the
///    grandchild one commit each with no warning at all (probe52 `U1` vs `U4`, probe50 `F1`
///    vs `F3`). So a depth *with* the shallow-submodules promise is rewritten: otherwise
///    the dialog's checkbox is a lie about the part of the clone the user cannot see.
/// 2. **A UNC path cannot reach the children at all.** `\\localhost\D$\…\parent` with
///    recursion exits 1 with `fatal: detected dubious ownership in repository at
///    '\\localhost\D$\…/up/childA/.git'` for each child — git treats the UNC spelling of a
///    child as a *remote* repository it has no business reading, and the workaround it
///    prints is a `safe.directory` entry in the user's global config, which this
///    application will not write. The same source as `file://localhost/D$/…` clones with
///    rc=0, shallow throughout, and reports every child healthy in the status oracle
///    (probe53 `N1` vs `N2`; the share-name case is covered by `N2b`, and `N0` shows
///    `ls-remote` resolving both spellings). UNC is therefore normalized whenever the clone
///    is going to read children or make a shallow promise.
///
/// Everything else is passed through unchanged: a plain path clone without a depth keeps
/// git's hardlink/copy fast path, a depth without the submodule promise keeps `--no-local`
/// and full-history children (D53⑤'s documented behaviour, which is what the user asked
/// for), and a network URL is never touched. Rewriting costs one visible difference —
/// `remote.origin.url` holds the URL rather than the typed text, which is exactly the "one
/// identity for one folder" posture D53③ already chose for UNC — and it buys a promise the
/// UI has already made out loud.
///
/// No filesystem access: the rewrite is purely textual, so a path that does not exist still
/// reaches git and still produces git's own error. A relative path is deliberately **not**
/// rewritten either — turning `../repo` into a URL would mean resolving it against *this
/// process's* working directory, and the clone adapter runs with no `cwd` on purpose
/// (adapters/cli.rs, "a relative destination would mean a different directory"), so the
/// resolved URL could name a folder the user did not mean. Such a clone degrades the way the
/// measurement says it does — git's warning in the job log, children in full — which is an
/// honest partial rather than a wrong absolute path.
#[must_use]
pub fn clone_source(url: &str, options: &CloneOptions) -> String {
    let trimmed = url.trim();
    if matches!(classify_source(trimmed), RepoSource::Network) {
        return trimmed.to_string();
    }
    let depth = options.depth.unwrap_or(0);
    let is_unc = trimmed.starts_with("\\\\");
    let makes_promise = options.recurse_submodules || depth > 0;
    let shallow_children = options.recurse_submodules && options.shallow_submodules && depth > 0;
    let absolute = is_unc || absolute_local_path(trimmed);
    if (is_unc && makes_promise) || (shallow_children && absolute) {
        if let Some(url) = to_file_url(trimmed) {
            return url;
        }
    }
    trimmed.to_string()
}

/// Whether a local path spelling is absolute, i.e. resolvable without knowing a cwd.
///
/// `\\server\share` (UNC), `C:\…`/`C:/…` (drive-absolute) and `/…` (POSIX-rooted, which git
/// for Windows also accepts as an msys-style path) are absolute. Drive-relative `C:repo` and
/// every relative spelling are not, and the caller refuses to guess their base.
fn absolute_local_path(path: &str) -> bool {
    if path.starts_with("\\\\") || path.starts_with('/') {
        return true;
    }
    is_drive_absolute(path)
}

/// The `X:\…` / `X:/…` spelling, and only that one.
///
/// `X:repo` is drive-**relative** — it resolves against the current directory *of that drive*,
/// a piece of per-process state this application does not own — and bare `X:` means the same
/// thing for the drive root. Rewriting either into a URL would produce `file:///D:repo`, which
/// is a path under the URL root rather than the folder git clones, i.e. a silently different
/// source; the honest answer for these shapes is the pass-through in [`clone_source`]. A
/// single letter before a colon is the Windows drive spelling hostkey.rs:215-219 also refuses
/// to read as a hostname.
fn is_drive_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

/// Textual `file` URL for a Windows-style local path, `None` when the shape is not
/// recognized.
///
/// The exact spellings matter more than they look, so they are the measured ones: a
/// drive path becomes `file:///D:/dir/repo` (probe50 `F3`, probe52 `U1`, probe53 `N0`
/// `ls-remote` rc=0 for both drive-letter cases) and a UNC share becomes
/// `file://localhost/D$/dir/repo` (probe53 `N0`, `N2`, `N2b`). `localhost` is spelled out
/// rather than left as the empty-authority `file://` shorthand because that is the form the
/// measurement used, and the authority survives verbatim into `remote.origin.url` where a
/// human will read it.
///
/// Backslashes become forward slashes because git's own advice in the warning this rewrite
/// implements says `use file:// instead`, and the only URL form it was verified against
/// carries slashes. The drive letter keeps its case: probe59 `Y5` cloned
/// `file:///d:/…/parent` rc=0 with the parent *and* both children at one commit each, and
/// probe53 `N2b` measured a mixed-case share name (`D$`) arriving intact, so no case
/// normalization is invented here. (An earlier revision of this comment credited probe51
/// `U1`/`U3` for "both drive cases"; those two arms compared `file:///D:/…` against
/// `file:///d…`, a lowercase spelling with the drive colon removed, so they never tested a
/// lowercase drive letter at all. `Y5` does.)
///
/// Every path portion goes through [`encode_url_path`] on the way out, which is what makes
/// this function total over real folder names instead of over the folder names the probes
/// happened to use.
fn to_file_url(path: &str) -> Option<String> {
    let forward = path.replace('\\', "/");
    if let Some(rest) = forward.strip_prefix("//") {
        // UNC: the first segment is the host, the second the share.
        let (host, remainder) = rest.split_once('/')?;
        // The share is exactly one segment. Taking the whole remainder as "the share" is the trap
        // this line used to fall into: `//localhost/D$/item/repos/parent` then rebuilt its tail
        // twice over, producing a URL that names a folder that does not exist — a wrong clone
        // rather than a refused one, which is the one outcome this function promises never to
        // produce. probe53 `N2b` and probe59 `Y8e` both carry a tail after the share.
        let (share, tail) = match remainder.split_once('/') {
            Some((name, tail)) => (name, tail),
            None => (remainder, ""),
        };
        if host.is_empty() || share.is_empty() {
            return None;
        }
        let path_part = if tail.is_empty() {
            format!("/{}", encode_url_path(share))
        } else {
            format!("/{}/{}", encode_url_path(share), encode_url_path(tail))
        };
        // An explicit host is required by the measurement above, so `localhost` replaces
        // whatever machine the user named only when they pointed at this one.
        let authority = if host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" {
            "localhost".to_string()
        } else {
            encode_url_path(host)
        };
        return Some(format!("file://{authority}{path_part}"));
    }
    if is_drive_absolute(&forward) {
        return Some(format!("file:///{}", encode_url_path(&forward)));
    }
    if forward.starts_with('/') {
        return Some(format!("file://{}", encode_url_path(&forward)));
    }
    None
}

/// Percent-encode the path of a `file` URL, leaving the characters a path may carry raw.
///
/// The keep-set is not chosen by taste: it is RFC 3986 §3.3's `pchar` plus the `/`
/// separator this module emits, i.e. the unreserved set, the sub-delims, `:`, `@` and `/`.
/// Everything else becomes a `%XX` octet of its UTF-8 encoding, exactly as the RFC requires
/// of a URI. The measured facts that make this load-bearing rather than tidy:
///
/// - **A literal `%` in a folder name is a retargeting hazard, not a cosmetic one.** git
///   percent-*unescapes* the path before touching the filesystem: a directory actually named
///   `50%25` cannot be cloned through `file:///…/50%25/parent` — git reports
///   `'…/50%/parent' does not appear to be a git repository` and exits 128 — while
///   `file:///…/50%2525/parent` clones it (probe59 `Y4` vs `Y4e`). A path whose `%` happens
///   to be followed by two hex digits therefore names some *other* string, which is a wrong
///   clone rather than a failed one whenever that other folder exists.
/// - **Encoding costs nothing measurable.** A space (`Y1` raw vs `Y2` `%20`), a `#` (`Y3` vs
///   `Y3e`) and a non-ASCII name (`Y6` raw vs `Y6e` percent-encoded) all clone rc=0 with the
///   parent and children shallow in both spellings. Raw was already accepted, so the encoded
///   form cannot regress a working clone; it is chosen because the string is also written
///   into `remote.origin.url` and may be pasted elsewhere, where a well-formed URL is the
///   contract. The `#` case is the one that would otherwise be a trap: an unencoded `#`
///   reads as a fragment to any consumer that is not git.
///
/// The `:` of a drive letter and a `D$`-style share name stay raw because they are measured
/// *inside* working URLs (`Y5`, probe53 `N2b`, probe59 `Y8e`) — and both are `pchar`
/// anyway, so the rule and the measurement agree.
fn encode_url_path(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let keep = match ch {
            // RFC 3986 §2.3 unreserved.
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '.' | '_' | '~' => true,
            // RFC 3986 §2.2 sub-delims, plus the `:`/`@`/`/` that §3.3 allows in a path.
            '!' | '$' | '&' | '\'' | '(' | ')' | '*' | '+' | ',' | ';' | '=' | ':' | '@' | '/' => {
                true
            }
            _ => false,
        };
        if keep {
            out.push(ch);
        } else {
            for byte in ch.encode_utf8(&mut [0u8; 4]).as_bytes() {
                // Uppercase hex digits: the form RFC 3986 §2.1 shows and the form the probe
                // used (`%E4%B8%AD`, probe59 `Y6e`), so the produced string can be compared
                // against a measured one.
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

/// The dialog's clone options, as the command line understands them.
///
/// `depth` and `recurse_submodules` stay separate fields because the dialog keeps them as
/// separate checkboxes (D53⑤): one must never imply the other, and a struct that merged
/// them into an enum of "clone kinds" would make the combination `depth + no recursion` —
/// the shape that produces full-history children — impossible to express, which is how
/// such a bug starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CloneOptions {
    /// Shallow depth; `None` or `Some(0)` means "no limit".
    pub depth: Option<u32>,
    /// Clone recorded submodules as part of this one command.
    pub recurse_submodules: bool,
    /// Truncate submodule history too. Only meaningful with `recurse_submodules`, and
    /// [`clone_args`] drops it when recursion is off rather than passing a no-op flag.
    pub shallow_submodules: bool,
}

impl CloneOptions {
    /// The plain clone the Clone dialog performs when neither extra option is set.
    pub const PLAIN: Self = Self {
        depth: None,
        recurse_submodules: false,
        shallow_submodules: false,
    };

    /// The clone behind the Clone dialog's Shallow switch, before the user narrows the
    /// depth. One commit is the narrowest history that still yields a checkoutable tree,
    /// which is what "shallow" means to the user; the dialog exposes the number as an
    /// editable field, so this is a default, not a promise.
    pub const SHALLOW: Self = Self {
        depth: Some(1),
        recurse_submodules: false,
        shallow_submodules: false,
    };

    /// Translate the Clone dialog's two switches into the flags git is actually given.
    ///
    /// The dialog has **one** shallow switch and **one** submodule switch, so the wire carries a
    /// depth and a recursion bool and this is where the third flag is decided. The rule is
    /// "children are truncated exactly when the user asked for a truncated history":
    /// `shallow_submodules` follows `recurse_submodules && depth.is_some()`, never recursion
    /// alone. Measured reason (probe53 `N4`): git applies `--shallow-submodules` even with no
    /// `--depth`, truncating every child to one commit while leaving the parent whole — so a
    /// dialog that paired the flag with recursion would give the user's children a history
    /// depth they never entered and never saw stated. Paired with a depth instead, the promise
    /// is one number: the depth the user typed applies to the children too.
    ///
    /// A `depth` of `Some(0)` is passed through unchanged rather than normalised here; it means
    /// "no limit" and [`clone_args`] is the single place that decides not to send it, so the
    /// gate stays in one function.
    pub fn for_request(depth: Option<u32>, recurse_submodules: bool) -> Self {
        Self {
            depth,
            recurse_submodules,
            shallow_submodules: recurse_submodules && depth.unwrap_or(0) > 0,
        }
    }
}

/// Builds the argument vector for one `git clone`, **without** the leading `clone`
/// subcommand or the credential/config `-c` overrides.
///
/// Pure for the reason stated in this module's comment: the order of `--no-local`,
/// `--depth` and the `--` separator is a measured safety property, and it must be
/// assertable without a spawn. The caller prepends `clone` and any `-c` options (which
/// git requires *before* the subcommand, the same rule as
/// [`crate::domain::argv::DISABLE_HOOKS_OPTION`]) and appends nothing. Clone is deliberately
/// not one of the callers that *uses* that option: see
/// [`crate::domain::hooks::HOOK_EXEMPT_VERBS`] for what a clone can and cannot execute.
///
/// `url` and `destination` are appended after a `--` separator: an argument beginning with
/// `-` is otherwise a flag to git, and both of these strings are user input — the
/// destination especially, since it comes from a file picker whose default name the user
/// can edit.
///
/// ## The `--no-local` rule
///
/// Sent only together with a positive depth, and the reason is measured, recorded in the
/// adapter this function came from and reproduced here because it is the kind of thing an
/// optimiser "cleans up": git treats a local path as an implicit `--local` clone (a
/// filesystem copy that bypasses the transport), and on git 2.56
/// `git clone --depth 1 -- <path>` prints
/// `warning: --depth is ignored in local clones; use file:// instead.` and then **exits 0
/// with the full history**. Without the flag the Shallow checkbox is a silent lie for
/// exactly the local sources this lane now cares about. It is not sent for a full clone,
/// where the local hardlink path is the fast answer and no shallow promise is being made.
pub fn clone_args(options: &CloneOptions, url: &str, destination: &str) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    let depth = options.depth.unwrap_or(0);
    // 0 is git's own "unlimited", so a caller that means "no limit" must not get a
    // `--depth 0` argv — and must not get `--no-local` either, since there is no
    // shallow promise to keep.
    if depth > 0 {
        args.push("--no-local".to_string());
        args.push("--depth".to_string());
        args.push(depth.to_string());
    }
    if options.recurse_submodules {
        args.push(RECURSE_OPTION.to_string());
        // Measured, and the reason the guard is a depth rather than recursion: with
        // `--recurse-submodules --shallow-submodules` and **no** `--depth`, git keeps the
        // parent whole and truncates every child to one commit anyway (probe53 `N4`:
        // parent 2 commits / children 1). "Shallow" without a depth therefore cannot mean
        // "no shallow" to git, and a dialog that leaves the depth empty while recursion is
        // on would silently truncate children to a depth the user never entered — a
        // different depth from the parent's on top of that. Dropping the modifier keeps one
        // promise coherent: history is truncated only when a depth was asked for.
        if options.shallow_submodules && depth > 0 {
            args.push(SHALLOW_SUBMODULES_OPTION.to_string());
        }
    }
    args.push("--".to_string());
    args.push(url.to_string());
    args.push(destination.to_string());
    args
}

/// One submodule whose clone git reported as failed, read out of git's own words.
///
/// ## Why there are two path fields
///
/// git prints the same failure twice, in two different path bases, and only one of them is
/// usable from the clone's destination:
///
/// * `fatal: clone of '<url>' into submodule path '<absolute destination>' failed` — an
///   **absolute** destination, printed by the same line that names the URL.
/// * `Failed to clone '<path>'. Retry scheduled` — a path **relative to the repository git was
///   cloning at that moment**, not to the clone destination.
///
/// The second is the one a UI would naturally read, and it is wrong one level down. Measured
/// (probe60 `A1`, a parent whose child has its own unreachable submodule): the summary line says
/// `Failed to clone 'deep'`, not `child/deep` — so a list built from it points the user at a
/// `deep` folder in the repository root that does not exist, and its "repair" argv would address
/// nothing. The absolute line is the trustworthy one, so [`parse_failed_submodule_clones`] keys
/// on it and derives [`Self::super_path`] by stripping the destination it handed to git.
///
/// `path` is kept anyway because it is git's own string, which is what the user would type if
/// they ran the command by hand inside the container. Neither field is a [`RepoPath`]: the strip
/// is a string operation on a path git re-spelled (forward slashes, its own casing), so an
/// unproven strip must not be able to masquerade as a validated repository path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedSubmoduleClone {
    /// git's own quoted path from `Failed to clone '<path>'` — container-relative. `None` when
    /// only the absolute detail line appeared, which is reported rather than guessed around.
    pub path: Option<String>,
    /// The path from the repository the user is about to open, derived from git's absolute
    /// submodule path. `Some` whenever the absolute line was present **and** the strip could be
    /// proven; the UI shows this one and only offers per-path actions for it.
    pub super_path: Option<String>,
    /// git's absolute submodule destination, kept verbatim because it is the only key that
    /// identifies a row across the two lines and across git's retry. Not displayed: it is a
    /// filesystem path git spelled, and the user asked for a repository, not for a report on
    /// git's path canonicalisation.
    pub destination: Option<String>,
    /// The source git tried, from the `fatal: clone of '<url>' …` line. `None` when only the
    /// summary line was present, which is the honest answer rather than a guess: the URL is
    /// what the user needs in order to fix a moved upstream, so showing a plausible one
    /// would be worse than showing none.
    pub url: Option<String>,
    /// `true` when git printed its second attempt too (`… a second time, aborting`), i.e.
    /// the failure is permanent for this run rather than a retry that has not happened yet.
    pub aborted: bool,
}

impl FailedSubmoduleClone {
    /// The string to show a human: the path inside the repository they are about to open when
    /// it could be proven, otherwise git's own word for the child.
    ///
    /// Order matters. `super_path` is what the user sees in their file manager; `path` is what
    /// they would type if they cd'd into the containing repository by hand. Showing the second
    /// for a nested child reads as an instruction to open a folder that is not there
    /// (probe60 `A1`: `deep` for `child/deep`). `None` means git gave us only an absolute
    /// destination whose relationship to the user's destination cannot be proven; the caller
    /// shows the URL instead of inventing a path.
    pub fn label(&self) -> Option<&str> {
        self.super_path.as_deref().or(self.path.as_deref())
    }

    /// Whether a per-path command may be built from [`Self::label`].
    ///
    /// Deliberately stricter than [`Self::label`]: a repair argv needs a path in *this*
    /// repository, and git's container-relative word is not one for a nested child. Making the
    /// UI ask this question instead of inferring "a non-empty string is enough" is the point —
    /// the difference is invisible to the eye and decides whether the fix button addresses the
    /// right folder or nothing.
    pub fn is_actionable(&self) -> bool {
        self.super_path.is_some()
    }
}

/// The displayable names of a failure list, in git's own order, with unnameable rows dropped.
///
/// One helper because two surfaces need the same answer — the failure dialog's 「显示详情」
/// line and the toast that appends to its sentence — and a row with no proven path must drop out
/// of both rather than print an empty segment or the word `None` between commas.
pub fn failure_labels(failed: &[FailedSubmoduleClone]) -> Vec<String> {
    failed
        .iter()
        .filter_map(|row| row.label().map(str::to_string))
        .collect()
}

/// Prefix of git's per-path summary line, anchored at the start of a line as this project's
/// rules require when matching git output (`.tmp/AGENT-RULES.md`: match a fixed prefix, not a
/// substring — the stderr also carries remote-side text the user may have pushed into a
/// repository, and an unanchored `Failed to clone` inside it would fabricate a failure).
const FAILED_TO_CLONE_PREFIX: &str = "Failed to clone '";

/// Prefix of git's detail line, which is the only place the URL appears.
const CLONE_OF_PREFIX: &str = "fatal: clone of '";

/// The text that distinguishes git's final attempt from its first.
///
/// Starts with the space that follows the closing quote because [`parse_failed_submodule_clones`]
/// consumes that quote when it splits the quoted name off the line, so this is compared against
/// what is left *after* it. Measured wording, both arms of the pair, verbatim from probe58
/// `X2.clone` (`.tmp/probe58.log:150`) and probe54 `M`: `Failed to clone 'child-gone'. Retry
/// scheduled` then `Failed to clone 'child-gone' a second time, aborting`. Only the second means
/// git stopped, which is why the first leaves [`FailedSubmoduleClone::aborted`] false.
const SECOND_TIME_MARKER: &str = " a second time, aborting";

/// Extract the failed submodule clones from a `git clone --recurse-submodules` stderr.
///
/// Exists because of the shape D53②/D53④ measured: a recursive clone whose child is
/// unreachable exits **1** while leaving a fully usable parent checkout on disk, so "rc != 0"
/// cannot be reported as "the clone failed" — the repository really did arrive and the user
/// can open it. The honest sentence is "the repository is here, these children are not", and
/// this function supplies the list that makes it specific.
///
/// `destination` is the directory that was handed to git. It is required because the two lines
/// git prints name the same child in two different bases (see [`FailedSubmoduleClone`]) and only
/// the absolute one can be turned into a path inside the repository the user is about to open.
///
/// The measured shape, verbatim from probe58 `X2.clone` (git 2.56.0.windows.2, `-q`, an
/// unreachable child), two attempts each:
///
/// ```text
/// fatal: 'D:/…/relocated/gone' does not appear to be a git repository
/// fatal: Could not read from remote repository.
///
/// Please make sure you have the correct access rights
/// and the repository exists.
/// fatal: clone of 'file:///D:/…/relocated/gone' into submodule path 'D:/…/X2/child-gone' failed
/// Failed to clone 'child-gone'. Retry scheduled
/// … the same lines again …
/// Failed to clone 'child-gone' a second time, aborting
/// ```
///
/// and the nested shape from probe60 `A1`, where the child itself cloned and only *its* child
/// failed — note that the summary line names the grandchild without its parent:
///
/// ```text
/// fatal: clone of 'file:///…/Pn/up/gone' into submodule path 'D:/…/A/child/deep' failed
/// Failed to clone 'deep'. Retry scheduled
/// fatal: clone of 'file:///…/Pn/up/gone' into submodule path 'D:/…/A/child/deep' failed
/// Failed to clone 'deep' a second time, aborting
/// fatal: Failed to recurse into submodule path 'child'
/// ```
///
/// Two blocks are deliberately not turned into rows. The `fatal: … does not appear to be a git
/// repository` block is transport-specific wording that git already shows in the job log, while
/// the two prefixes above are emitted by git's submodule driver whatever the transport (the
/// `dubious ownership` failure in probe53 `N1` produced the same pair around a different fatal
/// block). `fatal: Failed to recurse into submodule path 'child'` names an **ancestor**, not a
/// failed clone: in probe60 `A1` that very child checked out successfully (its stdout line is
/// `Submodule path 'child': checked out …`), so a row for it would double-report one failure and
/// tell the user a directory is missing that is present.
///
/// Unpaired lines are not an error. This function reports what git said and never infers a
/// failure it did not see: an empty result from a non-zero exit means "the clone failed for a
/// reason that is not a submodule checkout", which the caller must surface as the raw error
/// rather than as an empty submodule list.
pub fn parse_failed_submodule_clones(
    stderr: &str,
    destination: &Path,
) -> Vec<FailedSubmoduleClone> {
    let mut failed: Vec<FailedSubmoduleClone> = Vec::new();
    for line in stderr.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix(CLONE_OF_PREFIX) {
            // `fatal: clone of '<url>' into submodule path '<absolute destination>' failed`
            let Some((url, tail)) = rest.split_once('\'') else {
                continue;
            };
            let Some(rest) = tail.strip_prefix(" into submodule path '") else {
                continue;
            };
            let Some((dest, _)) = rest.split_once('\'') else {
                continue;
            };
            // git prints this line again before its retry, so the second sighting updates the
            // row it already described rather than becoming a second missing submodule.
            if failed
                .iter()
                .any(|row| row.destination.as_deref() == Some(dest))
            {
                continue;
            }
            failed.push(FailedSubmoduleClone {
                path: None,
                super_path: None,
                destination: Some(dest.to_string()),
                url: Some(url.to_string()),
                aborted: false,
            });
            continue;
        }
        let Some(rest) = line.strip_prefix(FAILED_TO_CLONE_PREFIX) else {
            continue;
        };
        let Some((path, tail)) = rest.split_once('\'') else {
            continue;
        };
        let aborted = tail.starts_with(SECOND_TIME_MARKER);
        // Credit the summary line to the newest absolute line it can describe: git's absolute
        // destination always ends with the container-relative path it summarizes, and the
        // separator check is what stops a child named `above` from claiming `child-a`.
        let target = failed
            .iter()
            .rposition(|row| ends_inside(&row.destination, path))
            // With no absolute line to attach to, git's own word is the only identity available —
            // and two lines naming the same word are git naming one child twice (its retry
            // re-prints the summary; probe54 `M` lines 560–570 show the pair, and `X2` shows the
            // absolute line repeated between them). Merging keeps the row count what the user can
            // check, which is the same reason the absolute rows dedupe by destination above.
            //
            // The merge therefore treats git's word as an identity, which has one cost: two
            // children in *different* containers that git happens to name with the same word
            // collapse into one row. That is the lesser error — with no absolute line there is
            // nothing to tell them apart, so two rows would be two copies of the same
            // unlocatable name, and a notice that over-counts is the failure mode D53④ exists to
            // avoid. The exhaustive count remains the Submodules panel's, which reads the tree.
            .or_else(|| {
                failed
                    .iter()
                    .rposition(|row| row.destination.is_none() && row.path.as_deref() == Some(path))
            });
        match target.and_then(|index| failed.get_mut(index)) {
            Some(row) => {
                // The retry re-prints both lines, so a row that already has its summary keeps
                // that summary and only gains the stronger verdict.
                if row.path.is_none() {
                    row.path = Some(path.to_string());
                }
                row.aborted |= aborted;
            }
            None => {
                // A summary with no absolute line above it: git said a child failed and gave no
                // way to locate it. Reported with `super_path: None` so the UI names it as git
                // did and offers no action, rather than the function inventing a base.
                failed.push(FailedSubmoduleClone {
                    path: Some(path.to_string()),
                    super_path: None,
                    destination: None,
                    url: None,
                    aborted,
                });
            }
        }
    }
    for row in &mut failed {
        row.super_path = super_relative_path(row.destination.as_deref(), destination);
    }
    failed
}

/// `true` when `destination` — git's own absolute submodule destination — sits at `path`
/// inside it, where `path` is git's container-relative summary string.
///
/// A separator is required before the match, not merely a suffix match: without it a summary of
/// `deep` would credit a row whose real destination is `…/A/child-a/deep`… which is in fact the
/// same child, but the same rule must not credit `deep` to `…/A/undeep`.
fn ends_inside(destination: &Option<String>, path: &str) -> bool {
    let Some(destination) = destination.as_deref() else {
        return false;
    };
    destination.len() > path.len()
        && destination.ends_with(path)
        && destination
            .as_bytes()
            .get(destination.len() - path.len() - 1)
            == Some(&b'/')
}

/// Turn git's absolute submodule destination into a path inside the clone destination.
///
/// Returns `None` rather than a guess whenever the strip cannot be proven, because this is the
/// path a per-submodule repair is later addressed by. The two spellings come from different
/// producers — the caller's [`Path`] and git's own re-printed string — and git is measured to
/// re-spell: probe60 `A1` was handed the POSIX-style argument `/d/item/…/probe60/A` and printed
/// `D:/item/…/probe60/A/child/deep`, changing both the separators and the drive letter's case.
/// So separators are normalised unconditionally, and case is folded only on Windows, where the
/// filesystem is case-insensitive and a case difference can only be git's re-spelling (probe59
/// `Y5` shows a lowercase drive letter is accepted, so a user's own typing may differ in case
/// from git's output). Elsewhere an inexact prefix is refused outright: there, two directories
/// differing only in case can both exist, and returning the wrong one would point an action at a
/// directory the user never cloned.
fn super_relative_path(git_destination: Option<&str>, destination: &Path) -> Option<String> {
    let git_destination = git_destination?;
    let given = destination.to_str()?.replace('\\', "/");
    let given = given.trim_end_matches('/');
    let git_destination = git_destination.replace('\\', "/");
    let git_destination = git_destination.trim_end_matches('/');
    if git_destination.len() <= given.len() {
        // Either the same directory (git would not name the destination as its own submodule)
        // or unrelated; the boundary check below cannot run without a byte to check.
        return None;
    }
    // The boundary check runs first and as a byte. `given.len()` counts bytes
    // while git re-prints the destination in its own spelling, so that index
    // can land inside a multi-byte character, where `split_at` panics. A `/`
    // at the boundary is itself a char boundary, which makes the split below
    // provably safe; any other byte, continuation bytes included, is exactly
    // the "not a separator" answer this already refuses (`…/repo-backup/child`
    // must not be reported as `child` of a clone into `…/repo`).
    if git_destination.as_bytes().get(given.len()) != Some(&b'/') {
        return None;
    }
    let (prefix, rest) = git_destination.split_at(given.len());
    let prefix_ok = if cfg!(windows) {
        prefix.eq_ignore_ascii_case(given)
    } else {
        prefix == given
    };
    if !prefix_ok {
        return None;
    }
    Some(rest[1..].to_string())
}

/// Where a failed submodule can be fetched from, given the repository the clone left behind.
///
/// The three arms exist because the answer is a property of the tree, and every alternative that
/// is cheaper was measured to be wrong. The obvious test — "does the path contain a separator?" —
/// fails the common monorepo case: `vendor/a` is a **direct** submodule of the super project, so
/// it is a Submodules-panel row and a valid `submodule update -- <path>` pathspec, separator
/// included (probe61 `F2`/`C`/`R`: the manifest names it `a` at path `vendor/a`, `ls-files -s -z`
/// lists it as a 160000 entry, `submodule status` lists it, and
/// `submodule update --init --force -- vendor/a` returns 0 and refills it). The other cheap test
/// — "git mentioned it, so the panel must show it" — fails the other way: a recursion that aborts
/// blames `child/deep`, which lives in the child's index and is not a row of this panel at all
/// (probe60 `A2`: non-recursive `submodule status` answers `child` only).
///
/// So [`CloneOutcome::repair_route`] compares against what the panel actually lists (see
/// [`crate::ports::GitRead::submodule_listing`]: rows are joined onto the super index's gitlink
/// entries, and `ls-files -s -z` without `--recurse-submodules` is exactly the direct gitlinks).
/// A route nobody selected is never offered, which is why [`Self::Mixed`] is a separate arm rather
/// than a synonym for either half: "open the panel and select these" is wrong advice the moment one
/// of the paths is nested, and a notice that is wrong about one folder teaches the user to
/// disbelieve it about the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloneRepairRoute {
    /// Every named child is a row of this repository's Submodules panel.
    Panel,
    /// None of them is: they live inside another submodule, where a separate repository must be
    /// opened to fetch them.
    Nested,
    /// Some are panel rows and some are not.
    Mixed,
}

/// What a clone actually produced, as opposed to whether the process exited zero.
///
/// The type exists because of the shape D53②/D53④ measured on git 2.56: a recursive clone
/// with an unreachable child exits **1** and leaves a complete, openable parent checkout —
/// with children that are *hollow* (present on disk, empty inside, reported healthy by
/// `submodule status`; probe54 `H1`) rather than absent. "It failed" is false and "it
/// succeeded" is false, so the lane returns this struct instead of a bool and the dialog says
/// which of the two half-truths applies.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloneOutcome {
    /// The children git itself said it could not clone, deduplicated, with the source it
    /// tried. Empty for a clean clone and for a failure that is not about submodules — which
    /// is reported as `Err`, never as an empty list here.
    pub failed_submodules: Vec<FailedSubmoduleClone>,
    /// The direct gitlink paths read back from the destination's index, or `None` when that read
    /// itself failed.
    ///
    /// `None` is load-bearing and is not the same as an empty list: an empty list is the answer to
    /// "this repository has no direct submodules in its index", while `None` means the question
    /// was never answered. Telling those apart is what lets [`Self::repair_route`] stay silent
    /// instead of sending the user to a panel it has not confirmed exists.
    pub panel_paths: Option<Vec<String>>,
}

impl CloneOutcome {
    /// A clone where git reported nothing it could not fetch.
    pub const COMPLETE: Self = Self {
        failed_submodules: Vec::new(),
        panel_paths: None,
    };

    /// `true` when the repository arrived whole, so the caller may show an unqualified
    /// success (D44③: a green signal must not overstate what the engine saw).
    pub fn is_complete(&self) -> bool {
        self.failed_submodules.is_empty()
    }

    /// Which "how do I fetch these" sentence the notice may show, or `None` when no sentence is
    /// safe.
    ///
    /// Silence is a designed outcome rather than a gap, and it covers two situations:
    ///
    /// * a row whose path git never let us place inside the destination
    ///   ([`FailedSubmoduleClone::super_path`] is `None`). Such a row is not a panel row and is not
    ///   nested — it is unnamed, and either sentence would assert a fact we do not have.
    /// * `panel_paths` `None`: the index could not be read, so panel membership is unknown for
    ///   every row.
    ///
    /// A partial clone whose notice has no guidance line is still a complete notice: it names the
    /// folders and the source git tried. The Submodules panel remains available in every case —
    /// it reads the tree rather than git's stderr, so it is the exhaustive lane even here.
    #[must_use]
    pub fn repair_route(&self) -> Option<CloneRepairRoute> {
        let panel_paths = self.panel_paths.as_deref()?;
        if self.failed_submodules.is_empty() {
            return None;
        }
        let mut in_panel = 0usize;
        let mut named = 0usize;
        for row in &self.failed_submodules {
            // Only a path we can prove sits inside the destination can be routed at all. `path`
            // (git's container-relative word) is deliberately not consulted: for a nested child it
            // names a folder of the *container*, and matching it against the super index would
            // turn probe60's `deep` into a panel row for a `deep` folder that does not exist.
            let super_path = row.super_path.as_deref()?;
            named += 1;
            if panel_paths.iter().any(|candidate| candidate == super_path) {
                in_panel += 1;
            }
        }
        match (in_panel, named) {
            (0, _) => Some(CloneRepairRoute::Nested),
            (n, total) if n == total => Some(CloneRepairRoute::Panel),
            _ => Some(CloneRepairRoute::Mixed),
        }
    }

    /// Catalog key for the toast the Clone dialog shows after this outcome.
    ///
    /// Chosen here rather than in the UI for the same reason as
    /// [`crate::domain::sync::FetchOutcome::summary_key`]: a translation must not be able to
    /// turn "some of it is missing" into an unqualified success, and the check the UI would
    /// otherwise have to write (`failed.length === 0`) is exactly the one place a future
    /// caller could get wrong.
    ///
    /// There is no `clone.cancelled` arm on purpose: a Stop press never produces an outcome at
    /// all — the lane returns the cancellation error and the task centre shows the cancelled
    /// state (DESIGN.md 2.13.1). Inventing a third sentence here would describe a state the
    /// clone lane cannot return.
    pub fn summary_key(&self) -> &'static str {
        if self.is_complete() {
            "clone.done"
        } else {
            "clone.partial"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_clone_is_the_separator_url_destination_triple() {
        assert_eq!(
            clone_args(&CloneOptions::PLAIN, "https://example.test/x.git", "/tmp/x"),
            vec![
                "--".to_string(),
                "https://example.test/x.git".to_string(),
                "/tmp/x".to_string()
            ]
        );
    }

    #[test]
    fn depth_arrives_with_no_local_and_zero_depth_is_not_sent() {
        let shallow = clone_args(
            &CloneOptions {
                depth: Some(1),
                ..CloneOptions::PLAIN
            },
            "/srv/parent",
            "/tmp/parent",
        );
        assert_eq!(
            shallow,
            vec![
                "--no-local".to_string(),
                "--depth".to_string(),
                "1".to_string(),
                "--".to_string(),
                "/srv/parent".to_string(),
                "/tmp/parent".to_string()
            ]
        );
        // `Some(0)` is git's "unlimited": neither the depth nor the transport-forcing
        // `--no-local` may appear, or a full clone becomes a slow transport clone.
        let unlimited = clone_args(
            &CloneOptions {
                depth: Some(0),
                ..CloneOptions::PLAIN
            },
            "/srv/parent",
            "/tmp/parent",
        );
        assert_eq!(unlimited[0], "--");
        assert!(!unlimited.iter().any(|a| a == "--no-local"));
        assert!(!unlimited.iter().any(|a| a == "--depth"));
    }

    #[test]
    fn recursion_is_one_flag_and_shallow_submodules_only_modifies_it() {
        let both = clone_args(
            &CloneOptions {
                depth: Some(1),
                recurse_submodules: true,
                shallow_submodules: true,
            },
            "https://example.test/x.git",
            "/tmp/x",
        );
        let flags: Vec<&str> = both.iter().map(String::as_str).collect();
        // Ordering that must not regress: every option precedes the `--` separator, and the
        // submodule pair stays adjacent so a reader of the process list sees one intent.
        assert!(flags[..flags.iter().position(|a| *a == "--").unwrap()].contains(&RECURSE_OPTION));

        // The measured reason this flag exists (D53⑤): recursion without it clones children
        // in full, so "shallow + submodules" is not shallow at all.
        let recursed = clone_args(
            &CloneOptions {
                recurse_submodules: true,
                ..CloneOptions::PLAIN
            },
            "/srv/parent",
            "/tmp/parent",
        );
        assert!(recursed.iter().any(|a| a == RECURSE_OPTION));
        assert!(!recursed.iter().any(|a| a == SHALLOW_SUBMODULES_OPTION));

        // Shallow submodules without recursion is a flag git has nothing to apply it to.
        let dangling = clone_args(
            &CloneOptions {
                recurse_submodules: false,
                shallow_submodules: true,
                ..CloneOptions::PLAIN
            },
            "/srv/parent",
            "/tmp/parent",
        );
        assert!(!dangling.iter().any(|a| a == SHALLOW_SUBMODULES_OPTION));
        assert!(!dangling.iter().any(|a| a == RECURSE_OPTION));
    }

    #[test]
    fn the_dialogs_two_switches_decide_the_child_depth_by_depth_not_recursion() {
        // The wire has no "shallow the children" field, so this is the only place the third
        // flag is chosen — and the case that matters is recursion **without** a depth: git
        // would truncate every child to one commit (probe53 `N4`) behind a dialog that never
        // stated a child depth.
        let recursed_only = CloneOptions::for_request(None, true);
        assert!(recursed_only.recurse_submodules);
        assert!(!recursed_only.shallow_submodules);
        let args = clone_args(&recursed_only, "/srv/parent", "/tmp/parent");
        assert!(!args.iter().any(|a| a == SHALLOW_SUBMODULES_OPTION));

        let shallow_recursed = CloneOptions::for_request(Some(5), true);
        assert!(shallow_recursed.shallow_submodules);
        let args = clone_args(&shallow_recursed, "/srv/parent", "/tmp/parent");
        assert!(args.iter().any(|a| a == SHALLOW_SUBMODULES_OPTION));
        // One number, applied to both: the depth the user typed is the child depth too.
        assert!(args.windows(2).any(|w| w[0] == "--depth" && w[1] == "5"));

        // Shallow without recursion: the depth applies, there is just nothing to recurse into.
        let shallow_only = CloneOptions::for_request(Some(1), false);
        assert!(!shallow_only.recurse_submodules);
        assert!(!shallow_only.shallow_submodules);

        // `Some(0)` is git's own "no limit": the modifier is dropped and no `--depth` is sent.
        let zero = CloneOptions::for_request(Some(0), true);
        let args = clone_args(&zero, "/srv/parent", "/tmp/parent");
        assert!(!args.iter().any(|a| a == SHALLOW_SUBMODULES_OPTION));
        assert!(!args.iter().any(|a| a == "--depth"));
    }

    #[test]
    fn an_incomplete_clone_never_borrows_the_complete_sentence() {
        assert_eq!(CloneOutcome::COMPLETE.summary_key(), "clone.done");
        let partial = CloneOutcome {
            failed_submodules: vec![FailedSubmoduleClone {
                path: Some("child-gone".to_string()),
                super_path: Some("child-gone".to_string()),
                destination: Some("/clone/child-gone".to_string()),
                url: Some("file:///srv/gone".to_string()),
                aborted: true,
            }],
            panel_paths: None,
        };
        assert_eq!(partial.summary_key(), "clone.partial");
        assert!(!partial.is_complete());
    }

    /// A failed row carrying a proven `super_path`, for the routing tests. The field combinations
    /// that matter are `super_path` against `panel_paths`, so the other four fields stay at the
    /// values a real clone would produce for them and never enter the assertions.
    fn row(super_path: Option<&str>) -> FailedSubmoduleClone {
        FailedSubmoduleClone {
            path: super_path.map(str::to_string),
            super_path: super_path.map(str::to_string),
            destination: Some("/clone/child".to_string()),
            url: Some("file:///srv/child".to_string()),
            aborted: true,
        }
    }

    fn outcome(rows: &[Option<&str>], panel_paths: Option<&[&str]>) -> CloneOutcome {
        CloneOutcome {
            failed_submodules: rows.iter().copied().map(row).collect(),
            panel_paths: panel_paths.map(|paths| paths.iter().map(|p| (*p).to_string()).collect()),
        }
    }

    #[test]
    fn panel_membership_decides_the_repair_sentence_and_a_separator_does_not() {
        // probe61 `F2`/`C`/`R`: the manifest names this child `a` at path `vendor/a`, the super
        // index lists it as a 160000 gitlink, and `submodule update --init --force -- vendor/a`
        // refills it. A "contains a `/`" test would route it to the nested sentence, which is the
        // common monorepo layout (`packages/…`, `vendor/…`) and the whole reason this function
        // reads the index instead of the spelling.
        assert_eq!(
            outcome(&[Some("vendor/a")], Some(&["vendor/a", "vendor/b"])).repair_route(),
            Some(CloneRepairRoute::Panel)
        );

        // probe60 `A2`: git blames `child/deep`, but non-recursive `submodule status` answers
        // `child` only — `deep` is in the *child's* index. Not a row of this panel, and the update
        // port has no recursive switch, so the panel sentence would point at a row that is absent.
        assert_eq!(
            outcome(&[Some("child/deep")], Some(&["child"])).repair_route(),
            Some(CloneRepairRoute::Nested)
        );

        // Both kinds at once gets its own arm: either single sentence is wrong about one folder,
        // and a notice wrong about one folder teaches the user to disbelieve it about the rest.
        assert_eq!(
            outcome(
                &[Some("vendor/a"), Some("child/deep")],
                Some(&["vendor/a", "child"])
            )
            .repair_route(),
            Some(CloneRepairRoute::Mixed)
        );
    }

    #[test]
    fn an_unanswerable_routing_question_stays_silent_rather_than_guessing() {
        // An index that could not be read is not an index with no submodules: `Some(&[])` below
        // means "read it, nothing there", which routes every row to Nested, while `None` means the
        // question was never asked and no sentence may claim membership either way.
        assert_eq!(outcome(&[Some("vendor/a")], None).repair_route(), None);
        assert_eq!(
            outcome(&[Some("vendor/a")], Some(&[])).repair_route(),
            Some(CloneRepairRoute::Nested)
        );

        // A row git named only by an absolute path this app could not tie to the destination has no
        // proven location at all. Counting it as "nested" would tell the user to open a folder that
        // may not be under the clone; counting it as "not nested" would imply the panel lists it.
        // One such row is enough to silence the whole notice — the per-folder lines above the hint
        // still name it, and the panel remains reachable because it reads the tree.
        assert_eq!(
            outcome(&[Some("vendor/a"), None], Some(&["vendor/a"])).repair_route(),
            None
        );
        assert_eq!(outcome(&[None], Some(&["vendor/a"])).repair_route(), None);

        // Nothing is missing, so there is nothing to route. The `None` is not a missing answer: the
        // caller shows `clone.done` and the guidance line would be advice about folders that arrived.
        assert_eq!(CloneOutcome::COMPLETE.repair_route(), None);
        assert_eq!(
            CloneOutcome {
                failed_submodules: Vec::new(),
                panel_paths: Some(vec!["vendor/a".to_string()]),
            }
            .repair_route(),
            None
        );
    }

    #[test]
    fn user_supplied_strings_are_never_parsed_as_options() {
        let args = clone_args(&CloneOptions::PLAIN, "--upload-pack=evil", "--depth");
        assert_eq!(args[0], "--");
        assert_eq!(args[1], "--upload-pack=evil");
        assert_eq!(args[2], "--depth");
    }

    #[test]
    fn local_spellings_classify_as_local() {
        for url in [
            "/srv/repo",
            "./repo",
            "../repo",
            "~/repo",
            "repo",
            "D:/item/ai-git",
            r"D:\item\ai-git",
            r"\\server\share\repo",
            "file:///srv/repo",
            "FILE:///srv/repo",
            // Drive-relative and bare-drive spellings are paths to git.
            "D:repo",
        ] {
            assert_eq!(classify_source(url), RepoSource::Local, "{url}");
        }
    }

    #[test]
    fn network_spellings_classify_as_network() {
        for url in [
            "https://example.test/x.git",
            "http://example.test/x.git",
            "git://example.test/x.git",
            "ssh://git@example.test:2222/x",
            "rsync://example.test/x",
            "git@github.com:org/repo.git",
            // A remote-looking host with no scheme is still scp-style to git.
            "build-server:/srv/repo.git",
        ] {
            assert_eq!(classify_source(url), RepoSource::Network, "{url}");
        }
    }

    #[test]
    fn a_windows_drive_is_not_a_hostname() {
        // The one shape where a colon is genuinely ambiguous, and the case that would
        // silently refuse the transport override for the commonest local clone on Windows.
        // hostkey.rs:215-219 solves it the same way, for the same reason.
        assert_eq!(classify_source(r"C:\repos\parent"), RepoSource::Local);
        assert_eq!(classify_source("d:/repos/parent"), RepoSource::Local);
    }

    #[test]
    fn transport_override_needs_recursion_and_a_local_source_together() {
        assert!(allow_local_transport("/srv/parent", true));
        assert!(allow_local_transport("file:///srv/parent", true));
        // Recursion off: nothing to fetch over the file transport, so no risk to take.
        assert!(!allow_local_transport("/srv/parent", false));
        // D53③'s case: a published repository whose .gitmodules names a local folder.
        assert!(!allow_local_transport(
            "https://example.test/parent.git",
            true
        ));
        assert!(!allow_local_transport(
            "git@github.com:org/parent.git",
            true
        ));
        assert!(!allow_local_transport(
            "ssh://git@example.test/parent",
            true
        ));
    }

    #[test]
    fn blank_and_unclassifiable_sources_fail_closed() {
        // Whitespace-padded input arrives from a form field. Trimming must not turn a
        // network URL into a path by accident.
        assert_eq!(
            classify_source("  https://example.test/x.git  "),
            RepoSource::Network
        );
        // An empty source is refused upstream by the dialog; classifying it as Network
        // keeps this function total and fail-safe rather than inventing a third answer.
        assert_eq!(classify_source(""), RepoSource::Network);
        assert!(!allow_local_transport("", true));
    }

    /// The option set that makes the `file://` rewrite fire for a drive path: recursion plus
    /// the shallow-submodules promise plus a depth (probe52 `U1` vs `U4`).
    const SHALLOW_CHILDREN: CloneOptions = CloneOptions {
        depth: Some(1),
        recurse_submodules: true,
        shallow_submodules: true,
    };

    #[test]
    fn a_shallow_promise_for_children_rewrites_an_absolute_path_to_a_file_url() {
        // The whole reason `clone_source` exists: with the path form, `--no-local` does not
        // reach the children git clones for them, so the dialog's shallow checkbox is true
        // for the parent and false for every child (probe52 `U4`: parent count=1 shallow,
        // childA count=4 / childB count=3 not shallow, plus one
        // `warning: --depth is ignored in local clones` per child). The `file://` form of the
        // same source is shallow all the way down (probe52 `U1`, probe59 `Y1`).
        assert_eq!(
            clone_source(r"D:\item\repos\parent", &SHALLOW_CHILDREN),
            "file:///D:/item/repos/parent"
        );
        // probe59 `Y5`: a lowercase drive letter clones rc=0 and stays shallow through both
        // children, so the case is carried through rather than "normalized".
        assert_eq!(
            clone_source(r"d:\item\repos\parent", &SHALLOW_CHILDREN),
            "file:///d:/item/repos/parent"
        );
        // A POSIX-absolute source (the shape the adapter's own tests and CI use).
        assert_eq!(
            clone_source("/srv/repos/parent", &SHALLOW_CHILDREN),
            "file:///srv/repos/parent"
        );
    }

    #[test]
    fn a_plain_local_clone_keeps_the_path_and_its_hardlink_fast_path() {
        // No shallow promise means nothing to protect, and rewriting would trade git's local
        // copy for a transport clone on a large repository for no benefit the user asked for.
        for options in [
            CloneOptions::PLAIN,
            CloneOptions {
                recurse_submodules: true,
                ..CloneOptions::PLAIN
            },
        ] {
            assert_eq!(
                clone_source("/srv/repos/parent", &options),
                "/srv/repos/parent"
            );
            assert_eq!(
                clone_source(r"D:\item\repos\parent", &options),
                r"D:\item\repos\parent"
            );
        }
        // Depth *without* the shallow-submodules promise keeps the path: git then documents
        // full-history children (D53⑤), which is what the user asked for, so there is no
        // broken promise to repair — and `--no-local` already covers the parent.
        assert_eq!(
            clone_source(
                "/srv/repos/parent",
                &CloneOptions {
                    depth: Some(1),
                    ..CloneOptions::PLAIN
                }
            ),
            "/srv/repos/parent"
        );
    }

    #[test]
    fn unc_is_rewritten_whenever_children_or_a_depth_are_promised() {
        // A UNC path does not merely lose the shallow promise: with recursion every child
        // fails with `fatal: detected dubious ownership in repository at
        // '\\localhost\D$\…/up/childA/.git'`, and the only fix git suggests is a
        // `safe.directory` entry in the user's global config, which this app will not write
        // (probe53 `N1`). The `file://localhost/D$/…` spelling of the identical source is
        // rc=0 and shallow throughout (probe53 `N2`/`N2b`, probe59 `Y8e`).
        let recurse_only = CloneOptions {
            recurse_submodules: true,
            ..CloneOptions::PLAIN
        };
        assert_eq!(
            clone_source(r"\\localhost\D$\item\repos\parent", &recurse_only),
            "file://localhost/D$/item/repos/parent"
        );
        // Recursion off but a depth asked for: the parent alone still gets a shallow promise,
        // and `N1` shows the UNC shape is the one git refuses to treat as local, so the
        // rewrite stands on the depth alone.
        let depth_only = CloneOptions {
            depth: Some(1),
            ..CloneOptions::PLAIN
        };
        assert_eq!(
            clone_source(r"\\fileserver\share\repos\parent", &depth_only),
            "file://fileserver/share/repos/parent"
        );
        // A full clone of a UNC path with no options at all is left exactly as typed — no
        // promise exists to keep, and rewriting would change `remote.origin.url` for nothing.
        assert_eq!(
            clone_source(r"\\localhost\D$\item\repos\parent", &CloneOptions::PLAIN),
            r"\\localhost\D$\item\repos\parent"
        );
    }

    #[test]
    fn relative_and_network_sources_are_never_rewritten() {
        // Resolving `../repo` against *this process's* cwd would name a directory the user did
        // not point at; the clone adapter deliberately runs with no cwd (see the doc comment).
        for source in ["../repo", "./repo", "repo", "D:repo"] {
            assert_eq!(clone_source(source, &SHALLOW_CHILDREN), source, "{source}");
        }
        for source in [
            "https://example.test/parent.git",
            "git@github.com:org/parent.git",
            "ssh://git@example.test/parent",
            // An already-`file://` source is a URL: classify_source calls it local, but it is
            // already in the target spelling and must not be double-encoded.
            "file:///D:/item/repos/parent",
        ] {
            assert_eq!(clone_source(source, &SHALLOW_CHILDREN), source, "{source}");
        }
    }

    #[test]
    fn to_file_url_refuses_shapes_it_cannot_prove() {
        // `\\server` names no share, so there is no path to build and guessing one would
        // clone somewhere other than what the user typed.
        assert_eq!(to_file_url(r"\\server"), None);
        assert_eq!(to_file_url(r"\\server\"), None);
        // Drive-relative and bare relative spellings have no base to resolve against.
        assert_eq!(to_file_url("D:repo"), None);
        assert_eq!(to_file_url("repos/parent"), None);
        // Shapes that *are* provable, including the case-preserved ones.
        assert_eq!(to_file_url(r"C:\x\y"), Some("file:///C:/x/y".to_string()));
        assert_eq!(to_file_url("/x/y"), Some("file:///x/y".to_string()));
        assert_eq!(to_file_url(r"\\h\s"), Some("file://h/s".to_string()));
        // `127.0.0.1` is this machine under a second spelling, and the measured authority form
        // is the word (probe53 `N2`).
        assert_eq!(
            to_file_url(r"\\127.0.0.1\D$\x"),
            Some("file://localhost/D$/x".to_string())
        );
    }

    #[test]
    fn path_bytes_that_change_what_a_url_means_are_percent_encoded() {
        // The keep-set is RFC 3986 §3.3's pchar plus `/`, so these assertions are the RFC's
        // answer applied to four measured folder-name cases rather than a hand-listed set.
        //
        // `%` is the dangerous one: git percent-*unescapes* the path before opening it, so the
        // literal directory `50%25` cannot be reached through `…/50%25/parent` (git reports
        // `'…/50%/parent' does not appear to be a git repository`, rc=128) while `…/50%2525/`
        // clones it — probe59 `Y4` vs `Y4e`. A silent mis-target is worse than a failure, so
        // this is the assertion that must not be relaxed.
        assert_eq!(
            clone_source(r"D:\repos\50%25\parent", &SHALLOW_CHILDREN),
            "file:///D:/repos/50%2525/parent"
        );
        // A space is legal in a Windows folder name and illegal in a URL; both spellings
        // cloned shallow-through-children (probe59 `Y1`/`Y2`), so the encoded form is chosen
        // for the string that also lands in `remote.origin.url`.
        assert_eq!(
            clone_source(r"D:\My Repo\parent", &SHALLOW_CHILDREN),
            "file:///D:/My%20Repo/parent"
        );
        // `#` raw parses as the start of a fragment for every consumer but git, which would
        // point at the parent *directory* of the intended repository; measured both ways in
        // probe59 `Y3`/`Y3e`.
        assert_eq!(
            clone_source(r"D:\a#b\parent", &SHALLOW_CHILDREN),
            "file:///D:/a%23b/parent"
        );
        // Non-ASCII is carried as UTF-8 octets, the form the probe verified (`%E4%B8%AD`,
        // probe59 `Y6e`), with uppercase hex digits.
        assert_eq!(
            clone_source("/repos/中文/parent", &SHALLOW_CHILDREN),
            "file:///repos/%E4%B8%AD%E6%96%87/parent"
        );
        // Characters a real path legitimately contains that must NOT be mangled, each because
        // a measured working URL carries it: the drive colon (`Y5`), the `$` of an admin share
        // (probe53 `N2b`, probe59 `Y8e`), and the `+`/`(`/`)` that appear in release folder
        // names and are pchar. The space in the same folder name *is* encoded — it is not pchar,
        // and the assertion above already fixes that behaviour; a name mixing both kinds is the
        // realistic case, so it is asserted as one string rather than hoped to follow from the two.
        assert_eq!(
            clone_source(r"D:\a+b (x)\parent", &SHALLOW_CHILDREN),
            "file:///D:/a+b%20(x)/parent"
        );
    }

    /// probe58 `X2.clone`, verbatim except for the elided absolute directory prefix, which is
    /// the point: the summary carries a short path while the detail line carries an absolute
    /// destination, and the two must still be joined.
    const MEASURED_HALF_FAILED_STDERR: &str = concat!(
        "fatal: 'D:/…/Hh/relocated/gone' does not appear to be a git repository\n",
        "fatal: Could not read from remote repository.\n",
        "\n",
        "Please make sure you have the correct access rights\n",
        "and the repository exists.\n",
        "fatal: clone of 'file:///D:/…/Hh/relocated/gone' into submodule path \
         'D:/…/X2/child-gone' failed\n",
        "Failed to clone 'child-gone'. Retry scheduled\n",
        "fatal: 'D:/…/Hh/relocated/gone' does not appear to be a git repository\n",
        "fatal: Could not read from remote repository.\n",
        "\n",
        "Please make sure you have the correct access rights\n",
        "and the repository exists.\n",
        "fatal: clone of 'file:///D:/…/Hh/relocated/gone' into submodule path \
         'D:/…/X2/child-gone' failed\n",
        "Failed to clone 'child-gone' a second time, aborting\n",
    );

    /// probe60 `A1`, the nested shape: the parent and the child both cloned, only the
    /// grandchild's source was unreachable. Verbatim except for the elided prefix.
    const MEASURED_NESTED_FAILED_STDERR: &str = concat!(
        "Cloning into 'D:/…/probe60/A'...\n",
        "Submodule 'child' (file:///…/Pn/up/mid) registered for path 'child'\n",
        "Cloning into 'D:/…/probe60/A/child'...\n",
        "Submodule 'deep' (file:///…/Pn/up/gone) registered for path 'child/deep'\n",
        "Cloning into 'D:/…/probe60/A/child/deep'...\n",
        "fatal: 'D:/…/Pn/up/gone' does not appear to be a git repository\n",
        "fatal: Could not read from remote repository.\n",
        "\n",
        "Please make sure you have the correct access rights\n",
        "and the repository exists.\n",
        "fatal: clone of 'file:///…/Pn/up/gone' into submodule path \
         'D:/…/probe60/A/child/deep' failed\n",
        "Failed to clone 'deep'. Retry scheduled\n",
        "Cloning into 'D:/…/probe60/A/child/deep'...\n",
        "fatal: 'D:/…/Pn/up/gone' does not appear to be a git repository\n",
        "fatal: Could not read from remote repository.\n",
        "\n",
        "Please make sure you have the correct access rights\n",
        "and the repository exists.\n",
        "fatal: clone of 'file:///…/Pn/up/gone' into submodule path \
         'D:/…/probe60/A/child/deep' failed\n",
        "Failed to clone 'deep' a second time, aborting\n",
        "fatal: Failed to recurse into submodule path 'child'\n",
    );

    #[test]
    fn a_half_failed_recursive_clone_yields_one_row_per_child_with_its_url() {
        let failed =
            parse_failed_submodule_clones(MEASURED_HALF_FAILED_STDERR, Path::new("D:/…/X2"));
        // Two attempts at one child must not read as two failures (the report says "1 of 2
        // submodules", and "2 of 2" from this stderr would be a lie the user can disprove).
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert_eq!(failed[0].path.as_deref(), Some("child-gone"));
        assert_eq!(
            failed[0].url.as_deref(),
            Some("file:///D:/…/Hh/relocated/gone"),
            "the URL is the only thing the user can act on"
        );
        assert!(
            failed[0].aborted,
            "git printed its second attempt, so this run is over"
        );
    }

    #[test]
    fn a_nested_failure_is_located_from_the_absolute_line_not_git_summary() {
        // The reason this parser keys on the `fatal: clone of` line: probe60 `A1` proves git's
        // own summary names a grandchild as `deep`, which inside the freshly cloned repository
        // is not a path at all. A list built from the summary would offer to repair a folder
        // that does not exist.
        let failed = parse_failed_submodule_clones(
            MEASURED_NESTED_FAILED_STDERR,
            Path::new("D:/…/probe60/A"),
        );
        // One row, not two: `fatal: Failed to recurse into submodule path 'child'` names the
        // ancestor that *succeeded* in cloning (its own stdout line checked it out), so a row
        // for it would double-report one failure and accuse a present directory of being absent.
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert_eq!(failed[0].path.as_deref(), Some("deep"));
        assert_eq!(
            failed[0].super_path.as_deref(),
            Some("child/deep"),
            "git's summary is container-relative; the actionable path comes from the absolute one"
        );
        assert_eq!(
            failed[0].url.as_deref(),
            Some("file:///…/Pn/up/gone"),
            "the URL git tried, which is also what it recorded in the child's local config"
        );
        assert!(failed[0].aborted);
    }

    #[test]
    fn an_unprovable_prefix_yields_no_actionable_path_rather_than_a_guess() {
        // git re-spells the destination (probe60 `A1`: argument `/d/…/A`, output
        // `D:/…/A/child/deep`), so the strip must be tolerant of exactly that and nothing more.
        let stderr = "fatal: clone of 'https://a.test/x' into submodule path \
                      'D:/Repo/child' failed\nFailed to clone 'child' a second time, aborting\n";
        let failed = parse_failed_submodule_clones(stderr, Path::new("d:\\repo"));
        if cfg!(windows) {
            assert_eq!(
                failed[0].super_path.as_deref(),
                Some("child"),
                "a re-cased and re-separated drive prefix is still the same directory on Windows"
            );
        } else {
            // The tolerance is deliberately Windows-only: on a POSIX host `D:/Repo/child` is one
            // filename component, `/` is not a separator and case is significant, so the honest
            // answer is that the relationship cannot be proven.
            assert_eq!(failed[0].super_path, None);
        }

        // A sibling whose name merely starts with the destination is a different directory.
        let failed = parse_failed_submodule_clones(stderr, Path::new("D:/Repo-backup"));
        assert_eq!(failed[0].super_path, None);
        assert_eq!(
            failed[0].path.as_deref(),
            Some("child"),
            "the failure is still reported, it just cannot be addressed by path"
        );
        assert_eq!(failed[0].label().unwrap(), "child");
        assert!(
            !failed[0].is_actionable(),
            "a bare container-relative word is not a path here"
        );

        // git's path is not inside the destination at all (a relative destination resolved
        // against a cwd this process did not choose): refuse rather than attribute.
        let failed = parse_failed_submodule_clones(stderr, Path::new("/elsewhere/Repo"));
        assert_eq!(failed[0].super_path, None);
    }

    #[test]
    fn a_multibyte_prefix_boundary_refuses_rather_than_panicking() {
        // `given.len()` counts bytes while git re-prints the destination in
        // its own spelling, so the byte at that index can be a UTF-8
        // continuation byte — the same panic class as the blame header probe.
        // `/dest/签名测a` is 16 bytes; in `/dest/签名测试/child` byte 16 is
        // inside 试 (15..18), not a separator, so the strip is unprovable.
        // One byte shorter, the boundary is the real separator and the
        // relative path is proven.
        assert_eq!(
            super_relative_path(Some("/dest/签名测试/child"), Path::new("/dest/签名测a")),
            None
        );
        assert_eq!(
            super_relative_path(Some("/dest/签名测试/child"), Path::new("/dest/签名测试"))
                .as_deref(),
            Some("child")
        );
    }

    #[test]
    fn failure_rows_are_deduplicated_and_anchored_to_the_line_start() {
        let two_children = format!(
            "{}{}\n{}\n",
            "fatal: clone of 'https://a.test/x' into submodule path '/dest/deep/a' failed\n",
            "Failed to clone 'deep/a' a second time, aborting\n",
            "Failed to clone 'other' a second time, aborting\n",
        );
        let failed = parse_failed_submodule_clones(&two_children, Path::new("/dest"));
        assert_eq!(failed.len(), 2);
        assert_eq!(failed[0].path.as_deref(), Some("deep/a"));
        assert_eq!(failed[0].super_path.as_deref(), Some("deep/a"));
        assert_eq!(failed[0].url.as_deref(), Some("https://a.test/x"));
        assert_eq!(failed[1].path.as_deref(), Some("other"));
        // No detail line for `other`: the URL stays absent rather than inheriting the only
        // URL in scope, which would blame the wrong source.
        assert_eq!(failed[1].url, None);
        assert_eq!(failed[1].super_path, None);

        // Anchoring: a repository can push arbitrary text into a remote's output, and an
        // unanchored match would turn that into a fabricated failure row.
        let injected = "remote: Failed to clone 'lied-about' a second time, aborting\n";
        assert!(parse_failed_submodule_clones(injected, Path::new("/dest")).is_empty());
        assert!(parse_failed_submodule_clones("", Path::new("/dest")).is_empty());
        // A clone that failed for a non-submodule reason must not produce an empty submodule
        // report dressed up as one.
        let plain = "fatal: repository 'https://a.test/x' not found\n";
        assert!(parse_failed_submodule_clones(plain, Path::new("/dest")).is_empty());
    }

    #[test]
    fn first_attempt_without_the_abort_line_is_not_yet_aborted() {
        // probe54 `M` captured both summary shapes; only the second one means git gave up.
        let stderr = "Failed to clone 'child'. Retry scheduled\n";
        let failed = parse_failed_submodule_clones(stderr, Path::new("/dest"));
        assert_eq!(failed.len(), 1);
        assert!(!failed[0].aborted);
        // And the pair collapses with `aborted` winning, whichever order they arrive in. One row,
        // because the report counts children: this stderr names one child twice, and the recursion
        // in probe54 `M` prints the absolute line between the two (so they merge by destination)
        // while a bare pair must merge by git's word — otherwise the notice says "2 submodules
        // missing" about one folder.
        let both = format!("{stderr}Failed to clone 'child' a second time, aborting\n");
        let merged = parse_failed_submodule_clones(&both, Path::new("/dest"));
        assert_eq!(merged.len(), 1, "{merged:?}");
        assert!(merged[0].aborted);

        // Reversed order arrives from a stderr that interleaves another child's lines; the verdict
        // must not depend on which of git's two lines happens to land first.
        let reversed = format!("Failed to clone 'child' a second time, aborting\n{stderr}");
        let reversed = parse_failed_submodule_clones(&reversed, Path::new("/dest"));
        assert_eq!(reversed.len(), 1, "{reversed:?}");
        assert!(reversed[0].aborted);

        // A different word is a different child, and stays a second row: the merge keys on git's
        // identity for the folder, not on "there is already a row".
        let two = format!("{}Failed to clone 'other'. Retry scheduled\n", &both);
        assert_eq!(
            parse_failed_submodule_clones(&two, Path::new("/dest")).len(),
            2
        );
    }
}
