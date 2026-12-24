//! Command-line contract (DESIGN.md 2.13.4 「命令行」).
//!
//! The documented surface is `git-desktop .`, `git-desktop <path>`, `git-desktop --new-window`
//! and `git-desktop clone <url>`, with the rule 「单实例默认在现有窗口开新标签」. Two
//! processes reach this code: a *second* launch, which the single-instance plugin
//! forwards here with its own argv and working directory, and the *first* launch,
//! which reads its own argv. Both must mean the same thing by the same words, so
//! the vocabulary is parsed in one place (`parse`) and only applied in two places
//! (`forward` for the second launch, `startup_request` for the first).
//!
//! Design rules this module enforces:
//!
//! * **Nothing here touches the filesystem or spawns a process.** Parsing decides
//!   the *intent*; the shell layer decides what to do about it, because only the
//!   shell layer knows whether a window exists, whether the path resolves, and
//!   whether the user is being asked to confirm a clone. That split is what makes
//!   the whole table below unit-testable on a machine with no display.
//! * **A bare word is a path, never a subcommand**, unless it is exactly `clone`.
//!   Git itself reserves its subcommand vocabulary this way, and a directory
//!   called `clone` is rare enough that the documented syntax wins over it; a
//!   user who really means that directory writes `./clone`, which is
//!   unambiguous and is what `git status ./clone` would ask for too.
//! * **Unknown flags are ignored, not rejected.** On Windows the executable can
//!   be launched by a shell extension, an editor's "open in external tool", or a
//!   file-manager handler that appends its own switches (`-u` for UTF-8,
//!   `--wait`, `%U`). Failing to start because a foreign flag was appended would
//!   make the integration unusable, whereas opening the requested path still
//!   does the one job the user asked for. A flag we do not know but which takes
//!   a value we would mistake for a path is the dangerous case, so
//!   [`VALUE_TAKING_UNKNOWN`] lists the switches from those integrations that do
//!   take one, and the parser skips their argument instead of opening it.
//! * **The last usable argument wins**, matching `git checkout a b`, where the
//!   user's intent is whatever they typed last; a mistyped earlier argument
//!   should not silently win.

use std::path::{Path, PathBuf};

/// Subcommand that opens a clone dialog instead of a repository (2.13.4).
pub const CLONE_SUBCOMMAND: &str = "clone";
/// Flag requesting an additional window instead of a new tab (2.13.4 窗口策略).
pub const NEW_WINDOW_FLAG: &str = "--new-window";
/// Conventional alias understood by every GUI tool on Windows (`notepad -n`,
/// `code -n`, `explorer -n`), accepted so the habit transfers.
pub const NEW_WINDOW_ALIAS: &str = "-n";

/// Switches that are *not* ours but do consume a following value. Without this
/// list `code --goto main.rs` or `tool -n 5 .`-style integrations would treat
/// `main.rs` / `5` as the repository to open. The entries are the value-taking
/// switches of the launchers that realistically invoke a registered file-handler
/// executable (Windows `explorer`/`cmd`, VS Code's `--goto`/`--add`/`--install-extension`,
/// the POSIX `sh -c` chain and the `%1`-substitution style of `.desktop` files);
/// an unknown switch that takes no value is simply dropped, which is harmless.
const VALUE_TAKING_UNKNOWN: [&str; 7] = [
    "--goto",
    "-g",
    "--add",
    "--install-extension",
    "--user-data-dir",
    "-u",
    "-c",
];

/// What a launch asks the application to do. Kept as data (no side effects) so
/// both entry points can be tested and so a future entry point — a second window
/// label, a `--diff <path>` switch, an OS "Open with" handler — extends the enum
/// instead of duplicating the parser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// Open a local path in an existing window (default, 2.13.4 单实例).
    OpenPath { path: PathBuf },
    /// Open a local path in a window of its own (2.13.4 逃生口).
    OpenPathNewWindow { path: PathBuf },
    /// Ask for a repository URL to clone (2.13.4).
    Clone { url: String },
    /// Ask for a repository URL to clone in a window of its own.
    CloneNewWindow { url: String },
    /// Open one Diff pane in a window of its own (DESIGN.md 缺口二 「在独立窗口中
    /// 打开」, D75 缺口二 对盘更正).
    ///
    /// Not reachable from argv: the target is a diff tab that exists only in a
    /// running webview, so no word a user could type names it. It joins this enum
    /// rather than becoming a second parked-payload type because the whole point of
    /// [`crate::launch::PendingLaunches`] is that a *starting* window has exactly one
    /// pending request — two stores would need a precedence rule no user could
    /// predict.
    Detach { detach: git_core::api::DetachDto },
    /// Nothing this application can act on: show a window and restore the
    /// session, which is what launching the icon does. Named for what the parse
    /// failed to find rather than for the enum it belongs to, because every call
    /// site branches on exactly that absence.
    NoTarget,
}

impl Launch {
    /// True when the request wants its own window rather than a new tab.
    pub fn wants_new_window(&self) -> bool {
        matches!(
            self,
            Launch::OpenPathNewWindow { .. }
                | Launch::CloneNewWindow { .. }
                | Launch::Detach { .. }
        )
    }
}

/// Parses one argv. `argv[0]` is the executable and is skipped, exactly as the
/// single-instance plugin hands the callback its own `argv`.
///
/// `cwd` resolves a relative path: a second launch inherits the *calling shell's*
/// working directory (that is what makes `git-desktop .` mean "the directory I am
/// standing in"), so relative arguments are always resolved against it.
pub fn parse<I, S>(argv: I, cwd: &Path) -> Launch
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let words: Vec<String> = argv.into_iter().map(Into::into).collect();
    let mut new_window = false;
    // Positional words in order; `words` already excludes the executable.
    let mut positional: Vec<String> = Vec::new();
    let mut skip_next = false;

    for word in words.into_iter().skip(1) {
        if skip_next {
            skip_next = false;
            continue;
        }
        if word == NEW_WINDOW_FLAG || word == NEW_WINDOW_ALIAS {
            new_window = true;
            continue;
        }
        // Only a leading `-` with more than one character is a switch: `-` alone
        // is a legal (if unusual) directory name on POSIX, and `cmd` passes `-`
        // for stdin in some handler configurations.
        if word.len() > 1 && word.starts_with('-') {
            if VALUE_TAKING_UNKNOWN.contains(&word.as_str()) {
                skip_next = true;
            }
            continue;
        }
        positional.push(word);
    }

    let Some(first) = positional.first() else {
        return Launch::NoTarget;
    };

    if first == CLONE_SUBCOMMAND {
        // `clone` with no URL is a usage error, not a request to clone a
        // directory named nothing; the shell shows the dialog empty instead of
        // opening a path, because the user's stated intent was to clone.
        return match positional.get(1) {
            Some(url) if !url.trim().is_empty() => build_clone(new_window, url.trim()),
            _ => Launch::NoTarget,
        };
    }

    // The last positional wins (module doc). A path is *not* validated here:
    // `OpenRepository` already reports an honest error card for a dead path
    // (2.13.4 无效路径), and validating here would double the rules.
    let last = positional.last().map(String::as_str).unwrap_or(first);
    build_open(new_window, cwd, last)
}

/// Turns a raw argument into an absolute path, treating `.`/`./x` and any other
/// relative form as relative to the calling shell.
fn build_open(new_window: bool, cwd: &Path, raw: &str) -> Launch {
    let path = resolve(cwd, raw);
    if new_window {
        Launch::OpenPathNewWindow { path }
    } else {
        Launch::OpenPath { path }
    }
}

fn build_clone(new_window: bool, url: &str) -> Launch {
    if new_window {
        Launch::CloneNewWindow {
            url: url.to_string(),
        }
    } else {
        Launch::Clone {
            url: url.to_string(),
        }
    }
}

/// Resolves a CLI path argument. `.` and `./` open the calling directory;
/// everything relative is joined onto `cwd`, which is the documented behaviour of
/// every CLI Git tool and the only interpretation a user can predict.
pub fn resolve(cwd: &Path, raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    let candidate = Path::new(if trimmed.is_empty() { "." } else { trimmed });
    if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        cwd.join(candidate)
    }
}

/// The directory a relative argument is resolved against when the *process itself*
/// was started from a shell. `current_dir` only fails if the working directory has
/// been deleted underneath the process; falling back to `.` keeps the launch
/// working (the resulting error card names the path it tried) instead of aborting
/// startup over a directory the user cannot see anyway.
pub fn startup_cwd() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Payload sent to the webview for a path request. The webview listens for a
/// string (`open-path`), so the request is flattened at this boundary; keeping the
/// mapping here means the event shape cannot drift from the parser.
pub fn path_event_payload(launch: &Launch) -> Option<String> {
    match launch {
        Launch::OpenPath { path } | Launch::OpenPathNewWindow { path } => {
            Some(path.to_string_lossy().to_string())
        }
        _ => None,
    }
}

/// Payload sent for a clone request (2.13.4 `git-desktop clone <url>`).
pub fn clone_event_payload(launch: &Launch) -> Option<String> {
    match launch {
        Launch::Clone { url } | Launch::CloneNewWindow { url } => Some(url.clone()),
        _ => None,
    }
}

/// Window labels (DESIGN.md 4.7 窗口策略 「每窗口 = 独立 webview」).
///
/// The label decides which capability set the window inherits.
/// `capabilities/default.json` grants the plugin permissions to `windows:
/// ["main"]` only, and that list is matched by glob, so an extra window must be
/// labelled `main-*` to keep the same permissions — including `dialog:default`,
/// without which the picker behind 「…」 in the open/clone dialogs silently does
/// nothing. Naming the extras `main-1`, `main-2`, … therefore is a security
/// requirement, not a style choice, and this function is the only place allowed
/// to say that shape.
pub const MAIN_WINDOW_LABEL: &str = "main";

/// Prefix of the labels a detached Diff pane lives under (缺口二 「在独立窗口中
/// 打开」).
///
/// Detached windows need their *own* namespace for two reasons, and neither is
/// cosmetic:
///
/// * The webview must know its role **before** its first effect runs. A detached
///   window has no menu, no repository tab strip and no persisted tab state, so
///   the session restore and the diff-tab restore that make the primary window
///   useful would — in that window — write a `ai-git.session` / `ai-git.diffTabs`
///   document describing a one-pane window back over the user's real session.
///   Those restores are driven by settings that resolve a tick after mount, so an
///   async "am I detached?" query is a race the loser loses silently. The label
///   is the only thing available synchronously to every module on the first
///   render, so it carries the role.
/// * It must be a label the *parser can never produce*: [`next_window_label`]
///   fills the lowest free index, so an idle detached pane would otherwise be
///   reused as a `--new-window` target and inherit a session it has no chrome to
///   show.
pub const DETACH_WINDOW_PREFIX: &str = "main-d";

/// Absolute ceiling of extra-window label indices, bounding how many windows one
/// process can open. This deliberately does **not** track the
/// `behavior.maxOpenRepos` setting, and the reason is a measured cost, not taste:
/// a repository *tab* costs a watcher and a status engine and is priced at <= 10MB
/// once suspended (5.6, `bench suspend`), while a *window* costs a whole webview —
/// the WebView2 share of the measured 141.8MB idle RSS is 114MB (D23 log), an order
/// of magnitude above the unit the setting re-prices. Letting the window budget
/// follow a setting whose derivation is priced in tab units would multiply a
/// tab-priced number by a webview-sized cost, which is precisely the 「控件与消费者
/// 脱节」 failure in its worst form: a bigger budget on paper and an OOM in the
/// memory the §3 空闲 RSS budget (< 150MB) says the app must not spend.
///
/// So the setting decides the tab budget and this constant stays the window
/// ceiling, taken from the count DESIGN.md 4.7 already sanctions for one window's
/// workspace — an upper bound to be *told about* (「超出按提示告知而非 OOM」) rather
/// than a target, since even one extra window is past the idle budget.
///
/// Shared by both extra-window namespaces ([`next_window_label`] and
/// [`next_detach_label`]) rather than duplicated, because the unit being bounded is
/// the same in both cases: one webview. Two constants would let one namespace grow
/// while the other silently inherited the whole memory envelope.
pub const MAX_EXTRA_WINDOWS: usize = git_core::app::router::MAX_OPEN_REPOS;

/// Labels already in use (lowercase, as Tauri compares them). Returns the label
/// to create, or `None` when the bound is reached.
///
/// Detached windows are excluded from this search *and* from the bound, which is
/// why the scan looks at the free indices of a namespace rather than at
/// `existing.len()`: a user with three detached panes and two `--new-window`
/// windows has five windows but has spent none of the other namespace's budget, and
/// counting them together would refuse a 「在新窗口打开」 click over panes the user
/// can see are unrelated. The shared ceiling is still honoured per namespace
/// because the OS will not notice which namespace asked for the webview — see
/// [`MAX_EXTRA_WINDOWS`] for why the total is a bound to be told about, not a
/// target.
pub fn next_window_label(existing: &[String]) -> Option<String> {
    // The dash belongs to the prefix (see [`next_label`]), and it is spelled from
    // [`MAIN_WINDOW_LABEL`] rather than written out so the two namespaces can never
    // drift away from the label the capability glob names.
    next_label(&format!("{MAIN_WINDOW_LABEL}-"), existing)
}

/// Next free detached-pane window label (`main-d1`, …), or `None` at the bound.
///
/// Same shape as [`next_window_label`] and deliberately a separate function rather
/// than a parameter: the two prefixes are a security contract (both must match the
/// capability glob in `capabilities/default.json`), so the set of spellings is
/// closed here and a caller cannot invent a third label shape that renders but has
/// no IPC permissions.
pub fn next_detach_label(existing: &[String]) -> Option<String> {
    next_label(DETACH_WINDOW_PREFIX, existing)
}

/// Lowest unused `<prefix><index>` for `index` in `1..=MAX_EXTRA_WINDOWS`.
///
/// The comparison is whole-label equality (with the case-insensitive compare Tauri
/// itself performs on labels), and that is what keeps the two namespaces apart:
/// one namespace's suffixes are digits, the other's start with `d`, so no index
/// either side can reach is ever spelled the same way. No prefix test is involved,
/// which matters — `main-d1` *is* a string-prefix match of `main-`, and a
/// starts-with scan would make a detached pane look like an occupied `--new-window`
/// index.
fn next_label(prefix: &str, existing: &[String]) -> Option<String> {
    (1..=MAX_EXTRA_WINDOWS)
        .map(|index| format!("{prefix}{index}"))
        .find(|candidate| {
            !existing
                .iter()
                .any(|label| label.eq_ignore_ascii_case(candidate))
        })
}

/// True when `label` names a detached Diff pane window.
///
/// The UI derives its whole role from this — see [`DETACH_WINDOW_PREFIX`] for why
/// the label, and not an IPC round-trip, has to be the carrier.
pub fn is_detach_label(label: &str) -> bool {
    label.len() > DETACH_WINDOW_PREFIX.len()
        && label[..DETACH_WINDOW_PREFIX.len()].eq_ignore_ascii_case(DETACH_WINDOW_PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cwd() -> PathBuf {
        PathBuf::from(if cfg!(windows) { "C:\\work" } else { "/work" })
    }

    fn abs(rest: &str) -> PathBuf {
        cwd().join(rest)
    }

    fn parse_words(words: &[&str]) -> Launch {
        parse(words.iter().copied(), &cwd())
    }

    #[test]
    fn executable_only_launches_without_a_target() {
        assert_eq!(parse_words(&["git-desktop"]), Launch::NoTarget);
        assert_eq!(parse_words(&[]), Launch::NoTarget);
    }

    #[test]
    fn bare_dot_opens_the_calling_directory() {
        assert_eq!(
            parse_words(&["git-desktop", "."]),
            Launch::OpenPath { path: cwd() }
        );
        assert_eq!(
            parse_words(&["git-desktop", "./"]),
            Launch::OpenPath { path: cwd() }
        );
    }

    #[test]
    fn relative_paths_resolve_against_the_calling_shell() {
        assert_eq!(
            parse_words(&["git-desktop", "repo"]),
            Launch::OpenPath { path: abs("repo") }
        );
        assert_eq!(
            parse_words(&["git-desktop", "../repo"]),
            Launch::OpenPath {
                path: cwd().join("../repo")
            }
        );
    }

    #[test]
    fn absolute_paths_are_left_alone() {
        let word = if cfg!(windows) {
            "D:\\src\\repo"
        } else {
            "/src/repo"
        };
        assert_eq!(
            parse_words(&["git-desktop", word]),
            Launch::OpenPath {
                path: PathBuf::from(word)
            }
        );
    }

    #[test]
    fn new_window_flag_works_in_both_spellings_and_either_order() {
        let expected = Launch::OpenPathNewWindow { path: abs("repo") };
        assert_eq!(
            parse_words(&["git-desktop", "--new-window", "repo"]),
            expected
        );
        assert_eq!(parse_words(&["git-desktop", "repo", "-n"]), expected);
    }

    #[test]
    fn clone_without_a_path_stays_a_clone() {
        assert_eq!(
            parse_words(&["git-desktop", "clone", "https://example.test/a/b.git"]),
            Launch::Clone {
                url: "https://example.test/a/b.git".into()
            }
        );
        assert_eq!(
            parse_words(&[
                "git-desktop",
                "--new-window",
                "clone",
                "git@example.test:a/b.git"
            ]),
            Launch::CloneNewWindow {
                url: "git@example.test:a/b.git".into()
            }
        );
    }

    #[test]
    fn clone_with_no_url_is_not_a_request_to_clone_anything() {
        assert_eq!(parse_words(&["git-desktop", "clone"]), Launch::NoTarget);
        assert_eq!(
            parse_words(&["git-desktop", "clone", "   "]),
            Launch::NoTarget
        );
    }

    #[test]
    fn a_directory_called_clone_is_still_reachable() {
        // The documented subcommand wins over a bare word, and `./clone` is the
        // unambiguous spelling the parser must honour.
        assert_eq!(
            parse_words(&["git-desktop", "./clone"]),
            Launch::OpenPath { path: abs("clone") }
        );
    }

    #[test]
    fn unknown_switches_are_dropped_but_their_values_are_not_paths() {
        // A foreign launcher's no-value switch: harmless, path still opens.
        assert_eq!(
            parse_words(&["git-desktop", "--wait", "repo"]),
            Launch::OpenPath { path: abs("repo") }
        );
        // A foreign launcher's value-taking switch: the value must not become a
        // repository, otherwise `code --goto main.rs` opens `main.rs`.
        assert_eq!(
            parse_words(&["git-desktop", "--goto", "main.rs", "repo"]),
            Launch::OpenPath { path: abs("repo") }
        );
        assert_eq!(
            parse_words(&["git-desktop", "--goto", "main.rs"]),
            Launch::NoTarget
        );
    }

    #[test]
    fn last_positional_wins() {
        assert_eq!(
            parse_words(&["git-desktop", "first", "repo"]),
            Launch::OpenPath { path: abs("repo") }
        );
    }

    #[test]
    fn a_lone_dash_is_treated_as_a_path() {
        assert_eq!(
            parse_words(&["git-desktop", "-"]),
            Launch::OpenPath {
                path: cwd().join("-")
            }
        );
    }

    #[test]
    fn events_are_routed_by_request_kind() {
        assert_eq!(
            path_event_payload(&parse_words(&["git-desktop", "repo"])).as_deref(),
            Some(abs("repo").to_string_lossy().as_ref())
        );
        assert_eq!(
            clone_event_payload(&parse_words(&["git-desktop", "repo"])),
            None
        );
        assert_eq!(
            clone_event_payload(&parse_words(&["git-desktop", "clone", "u"])).as_deref(),
            Some("u")
        );
        assert_eq!(path_event_payload(&Launch::NoTarget), None);
    }

    #[test]
    fn new_window_labels_stay_inside_the_main_capability_glob() {
        let first = next_window_label(&[]).expect("a first extra window");
        assert!(
            first.starts_with("main-"),
            "{first} would not match capabilities/default.json"
        );
        assert_eq!(first, "main-1");
        assert_eq!(
            next_window_label(&["main-1".into()]).as_deref(),
            Some("main-2")
        );
        // Case-insensitive: Tauri compares labels case-insensitively, so a window
        // labelled `Main-1` must not be recreated as `main-1`.
        assert_eq!(
            next_window_label(&["Main-1".into()]).as_deref(),
            Some("main-2")
        );
    }

    #[test]
    fn extra_windows_are_bounded() {
        let used: Vec<String> = (1..=MAX_EXTRA_WINDOWS)
            .map(|index| format!("main-{index}"))
            .collect();
        assert_eq!(next_window_label(&used), None);
    }

    /// Namespace isolation between the two extra-window prefixes is a correctness
    /// contract, not hygiene (DESIGN.md D75 缺口二 「在独立窗口中打开」): the webview
    /// classifies its role from `getCurrentWindow().label` synchronously at module
    /// load, before any IPC could answer "am I detached?". If the `main-d*` and
    /// `main-*` namespaces ever drifted or collided, a detached Diff pane would
    /// pass as a plain extra window, silently adopt the shared session, and write
    /// its one-pane state back over the user's real one. These tests pin the two
    /// namespaces apart at the shell end of that contract.
    #[test]
    fn detach_labels_live_in_a_namespace_of_their_own() {
        // The detach namespace starts fresh: occupied plain windows consume no
        // `main-d` index...
        assert_eq!(
            next_detach_label(&["main-1".into(), "main-2".into()]).as_deref(),
            Some("main-d1")
        );
        // ...and the reverse holds too: an idle detached pane is never spelled
        // like a free plain-window index, so a `--new-window` launch cannot
        // reuse it and hand it a session it has no chrome to show.
        assert_eq!(
            next_window_label(&["main-d1".into()]).as_deref(),
            Some("main-1")
        );
        assert_eq!(
            next_detach_label(&["main-d1".into()]).as_deref(),
            Some("main-d2")
        );
    }

    #[test]
    fn detach_labels_pick_the_lowest_free_index() {
        assert_eq!(
            next_detach_label(&["main-d1".into(), "main-d3".into()]).as_deref(),
            Some("main-d2")
        );
    }

    #[test]
    fn detached_windows_are_bounded() {
        let used: Vec<String> = (1..=MAX_EXTRA_WINDOWS)
            .map(|index| format!("main-d{index}"))
            .collect();
        assert_eq!(next_detach_label(&used), None);
    }

    /// Every label this shell can mint must still fit a request id when the webview
    /// joins one to its counter (DESIGN.md 4.12.4 「统一信封 `{ requestId, command }」).
    ///
    /// This is the cross-layer pin that lets [`git_core::domain::ids::REQUEST_ID_MAX_BYTES`]
    /// be an arithmetic bound instead of a guess: the domain layer may not `use` this
    /// module (4.12.2 「依赖方向只允许向内」), so the label alphabet and the index ceiling
    /// are cited over there and checked here, where both are visible. Raising
    /// [`MAX_EXTRA_WINDOWS`] past two digits, or lengthening either namespace, now fails
    /// a test rather than silently truncating the one field support greps by.
    #[test]
    fn mintable_labels_fit_a_request_id() {
        // `Number.MAX_SAFE_INTEGER`: the widest counter the webview's minter can still
        // produce exactly, so it is the only honest worst case (see `ids.rs`).
        let counter = 9_007_199_254_740_991u64.to_string();
        let mut labels = vec![MAIN_WINDOW_LABEL.to_string()];
        for index in 1..=MAX_EXTRA_WINDOWS {
            labels.push(format!("{MAIN_WINDOW_LABEL}-{index}"));
            labels.push(format!("{DETACH_WINDOW_PREFIX}{index}"));
        }
        for label in &labels {
            let id = format!("{label}-{counter}");
            assert!(
                git_core::domain::ids::is_well_formed_request_id(&id),
                "`{label}` + widest counter is a {}/{} B request id",
                id.len(),
                git_core::domain::ids::REQUEST_ID_MAX_BYTES
            );
        }
        // The bound is *tight at the widest label*, not loose everywhere: without this,
        // the loop above could pass because the constant was inflated, which is the
        // failure mode the derivation exists to prevent.
        let widest = format!("{DETACH_WINDOW_PREFIX}{MAX_EXTRA_WINDOWS}");
        assert_eq!(
            format!("{widest}-{counter}").len(),
            git_core::domain::ids::REQUEST_ID_MAX_BYTES,
            "`{widest}` is the longest mintable label; the bound must be exactly its id"
        );
    }

    #[test]
    fn detach_label_predicate_requires_more_than_the_prefix() {
        assert!(is_detach_label("main-d1"));
        assert!(!is_detach_label("main-1"));
        assert!(!is_detach_label("main-"));
        assert!(!is_detach_label("main"));
        // The length test is strict: a bare `main-d` is a namespace prefix, not
        // a window. The webview's `roleOfLabel("main-d")` answers "detached" for
        // it, so were the shell ever to assign that bare label, the window-state
        // filter (whole-label equality) and the role check would disagree. The
        // asymmetry is intentional; pin it.
        assert!(!is_detach_label("main-d"));
    }

    #[test]
    fn detach_label_predicate_ignores_case() {
        // Tauri compares labels case-insensitively, and the predicate follows
        // suit. A refactor from `eq_ignore_ascii_case` to `starts_with` would
        // silently drop this property; this assertion is here to catch it.
        assert!(is_detach_label("MAIN-D1"));
    }

    #[test]
    fn wants_new_window_tracks_the_flag_only() {
        assert!(Launch::OpenPathNewWindow { path: cwd() }.wants_new_window());
        assert!(Launch::CloneNewWindow { url: "u".into() }.wants_new_window());
        assert!(!Launch::OpenPath { path: cwd() }.wants_new_window());
        assert!(!Launch::NoTarget.wants_new_window());
    }
}
