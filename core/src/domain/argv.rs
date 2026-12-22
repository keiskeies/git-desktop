//! Git command-line vocabulary shared by more than one lane.
//!
//! These are not configuration values and not defaults: each one is a literal
//! string whose *exact spelling* is a safety property established by
//! measurement, so a second or third copy is a divergence risk rather than
//! convenience. Lanes that build argv (`adapters::cli`, and the request
//! builders in [`crate::domain::worktree`] and [`crate::domain::submodule`])
//! all read the same definition from here.

/// Pathspec magic that turns off git's wildcard handling (DESIGN.md D38).
///
/// **Load-bearing, not defence-in-depth.** Measured on git 2.56.0.windows.2
/// (`.tmp/verget/probe19.log` Z2/Z4): a request for the tracked file `a[1].txt` written
/// *without* this prefix restored **both** `a[1].txt` and `a1.txt`, because git read the
/// brackets as a character class; with the prefix it restored only `a[1].txt` — on the argv
/// channel and on the stdin pathspec channel alike. An earlier probe (probe7 A2) suggested
/// this git already treats such names literally, and was wrong twice over: its fixture held
/// a single file, so a widened match had nothing to widen into, and its `*` and `:` names
/// had been rewritten into the private-use area by `core.protectNTFS`, so they were not the
/// characters under test.
///
/// The names reaching a pathspec come from repository data — `a[1].txt` is an ordinary
/// filename someone can commit, and a path typed into a filter is user input — so widening
/// is a wrong write rather than an error: the user selects one file and silently loses
/// another. Two further reasons keep the prefix permanent rather than a workaround: the
/// native engine's prefix match and the CLI lane agree on `star*.txt` only while the CLI
/// lane means it literally, and a path supplied from a submodule or a filter can never
/// widen its own request. A directory prefix still expands to everything below it
/// (`:(literal)src` → `src/b.txt`), which is the segment-boundary rule
/// [`crate::domain::ids::RepoPath::starts_with_path`] implements, so both engines keep
/// agreeing.
///
/// Written as one constant so no call site can emit a half-prefixed pathspec.
pub const PATHSPEC_LITERAL: &str = ":(literal)";

/// Global `-c` override that keeps a git command from running the repository's
/// hooks.
///
/// Split out because the value's trailing `=` is load-bearing: `-c
/// core.hooksPath` without `=` is a syntax error, and `-c core.hooksPath=` sets
/// it to the empty string, which git resolves to "no hooks directory". Measured
/// on git 2.56 in the probe repositories: `worktree add` and `submodule update
/// --init --checkout` each fire hooks (the submodule case fires the *child's*
/// `post-checkout`, because the empty value propagates into the processes git
/// spawns), and with this override present the hooks stay silent while the
/// operation itself still succeeds at rc 0.
///
/// Like the trust audit (DESIGN.md 2.13.2) this is a *policy* control, not a
/// sandbox: a repository can still arrange execution through other keys, and
/// the audit is what gates the spawn. This closes the one channel — hooks —
/// that the global "Run Git hooks" setting (DESIGN.md 2.11.2, 2.11.2 「Git hooks 开关」) promises to close.
pub const DISABLE_HOOKS_OPTION: [&str; 2] = ["-c", "core.hooksPath="];

/// Property tests for the argv pathspec channel built on [`PATHSPEC_LITERAL`].
///
/// The [`pathspec_args`](crate::domain::revert::pathspec_args) under test lives in
/// [`crate::domain::revert`] (read, not edited, this round); its tests live here because
/// this module's constant is the primitive under test — the one spelling whose whole
/// purpose (module docs, probe7 A2 / probe19 Z2/Z4) is that no call site can emit a
/// half-prefixed or doubled pathspec. The strategies are `pub(crate)` so
/// [`crate::domain::restore`]'s property module drives the same hostile generator
/// against the stdin channel, and the two channels are then held to one vocabulary.
#[cfg(test)]
pub(crate) mod proptests {
    use super::PATHSPEC_LITERAL;
    use crate::domain::ids::RepoPath;
    use crate::domain::revert::pathspec_args;
    use proptest::prelude::*;
    use proptest::sample::select;
    use proptest::strategy::Union;

    /// Characters a generated path segment is assembled from: separators, glob
    /// metacharacters, magic pathspec leads, option leads, quotes, whitespace and
    /// CR/LF — everything that makes a name hostile to a *parser*, in one pool.
    ///
    /// NUL is deliberately absent: [`RepoPath`] is a plain `String` and
    /// [`RepoPath::new`] currently accepts NUL, yet a pathspec payload is
    /// NUL-delimited (stdin) and argv cannot carry NUL at all (the spawn would be
    /// rejected by the OS). A NUL inside a path therefore breaks both channels
    /// structurally; the current (buggy) behaviour is pinned as an `#[ignore]`d
    /// example in `restore::proptests` rather than papered over here.
    static HOSTILE_CHARS: [char; 30] = [
        'a', 'b', '1', '.', '/', '\\', ' ', '*', '?', '[', ']', '{', '}', '(', ')', '^', '~', ':',
        '!', '@', '-', '_', '\'', '"', '$', '%', '#', '&', '\t', '\n',
    ];

    /// The exact shapes the D38 discussion and the argv-safety review name: option
    /// leads (`-b`, `--force`, `--`, `--pathspec-from-file=-`), revisions and rev
    /// syntax (`HEAD`, `main..HEAD`, `^HEAD`, `@{u}`), magic-prefix lookalikes
    /// (`:/.git/config`, `:(literal)twice`), glob metacharacters (`*`, `?`, `*[?]`,
    /// `a[1].txt`) and Windows-awkward names (trailing space/dot, embedded newline,
    /// backslashes, quotes, spaces).
    const HOSTILE_NAMES: [&str; 21] = [
        "-b",
        "--force",
        "--",
        "HEAD",
        "main..HEAD",
        ":/.git/config",
        "^HEAD",
        "@{u}",
        "*",
        "?",
        "a[1].txt",
        "*[?]",
        "\"quoted\"",
        "'single'",
        "sp ace.txt",
        "nl\nname",
        "end.",
        "end. ",
        ":(literal)twice",
        "--pathspec-from-file=-",
        "back\\slash",
    ];

    fn hostile_segment() -> impl Strategy<Value = String> {
        prop::collection::vec(select(&HOSTILE_CHARS[..]), 1..12)
            .prop_map(|chars| chars.into_iter().collect())
    }

    fn hostile_name() -> impl Strategy<Value = String> {
        let constants: Vec<String> = HOSTILE_NAMES
            .iter()
            .map(|name| (*name).to_string())
            .collect();
        // Boxed and collected in one `Union` (`Strategy::prop_union` unifies on
        // `Self`, not on `Value`, so chained unions of *different* strategies would
        // not type-check).
        let named: BoxedStrategy<String> = select(constants).boxed();
        let flat: BoxedStrategy<String> = hostile_segment().boxed();
        let nested: BoxedStrategy<String> = (hostile_segment(), hostile_segment())
            .prop_map(|(parent, leaf)| format!("{parent}/{leaf}"))
            .boxed();
        Union::new(vec![named, flat, nested])
    }

    /// A [`RepoPath`] from the hostile pool, accepting [`RepoPath::new`]'s own
    /// normalisation (backslash → slash, outer-slash trim) and its own refusals
    /// (empty, `..` component). The properties then speak only about
    /// `display()`/`as_str()` — what the builders actually emit — so the type's
    /// guard is input space, never an assumed output.
    pub(crate) fn hostile_repo_path() -> impl Strategy<Value = RepoPath> {
        hostile_name().prop_filter_map("RepoPath::new guards empty and `..`", |name| {
            RepoPath::new(name).ok()
        })
    }

    pub(crate) fn hostile_repo_paths() -> impl Strategy<Value = Vec<RepoPath>> {
        prop::collection::vec(hostile_repo_path(), 0..8)
    }

    fn hostile_literal_path() -> impl Strategy<Value = RepoPath> {
        let constants: Vec<String> = HOSTILE_NAMES
            .iter()
            .map(|name| (*name).to_string())
            .collect();
        select(constants).prop_filter_map("RepoPath::new guards empty and `..`", |name| {
            RepoPath::new(name).ok()
        })
    }

    proptest! {
        /// Invariants 1 + 2 for the argv channel: non-empty selections are always
        /// separated by exactly one leading `--`, and every user path arrives as a
        /// record that is `PATHSPEC_LITERAL` concatenated with the path *exactly
        /// once* — so no path can surface as a `-`-led option or a bare `--`, and a
        /// path that itself starts with the magic (or with `-`) is carried as data
        /// behind the separator, never re-prefixed or doubled.
        #[test]
        fn every_path_reaches_argv_prefixed_exactly_once_behind_one_separator(paths in hostile_repo_paths()) {
            let args = pathspec_args(&paths);
            if paths.is_empty() {
                // Documented behaviour of the existing unit test
                // `empty_selection_produces_no_pathspec_separator`: no paths, no `--`.
                prop_assert!(args.is_empty());
            } else {
                prop_assert_eq!(&args[0], "--");
                prop_assert_eq!(args.iter().filter(|arg| arg.as_str() == "--").count(), 1);
                prop_assert_eq!(args.len(), paths.len() + 1);
                for (index, path) in paths.iter().enumerate() {
                    let record = &args[index + 1];
                    prop_assert!(
                        record.starts_with(PATHSPEC_LITERAL),
                        "record {record:?} lost its literal prefix (half-prefixed pathspec)"
                    );
                    prop_assert_eq!(
                        record.strip_prefix(PATHSPEC_LITERAL),
                        Some(path.display()),
                        // Positional, not inline-named: `prop_assert_eq!` rebuilds the
                        // message through `concat!`, where `format_args!` capture is off.
                        "record {:?} is not the literal plus the path exactly once",
                        record
                    );
                    prop_assert!(
                        !record.starts_with('-'),
                        "record {record:?} would parse as an option"
                    );
                }
            }
        }

        /// Invariant 4 for the argv channel: the record list is the caller's list,
        /// in order, one record per request — duplicates included, no silent
        /// dedup — mirroring the order the existing hand-written test
        /// (`every_path_gets_its_own_literal_prefix_terminated_record` on the stdin
        /// side) documents for the sibling builder.
        #[test]
        fn argv_channel_preserves_caller_order_and_duplicates(paths in hostile_repo_paths()) {
            let args = pathspec_args(&paths);
            let expected: Vec<String> = paths
                .iter()
                .map(|path| format!("{PATHSPEC_LITERAL}{}", path.display()))
                .collect();
            let got: Vec<String> = if paths.is_empty() {
                Vec::new()
            } else {
                args[1..].to_vec()
            };
            prop_assert_eq!(got, expected);
        }

        /// Invariant 2 as its own case: the *named* hostile shapes — revision
        /// lookalikes, option lookalikes, the separator itself, magic lookalikes —
        /// never appear in argv bare; the prefixed record is never the raw path.
        #[test]
        fn revision_or_option_shaped_names_stay_data(path in hostile_literal_path()) {
            let args = pathspec_args(std::slice::from_ref(&path));
            prop_assert_eq!(&args[0], "--");
            for record in &args[1..] {
                prop_assert!(record.starts_with(PATHSPEC_LITERAL));
                prop_assert!(!record.starts_with('-'), "record {record:?} parses as an option");
                prop_assert_ne!(record.as_str(), path.display(), "raw path reached argv unprefixed");
            }
        }
    }
}
