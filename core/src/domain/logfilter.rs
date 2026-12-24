//! Log filter policy: what the `RUST_LOG` escape hatch actually means.
//!
//! Part of DESIGN.md 4.12.8 「每条命令一个 tracing span… 慢命令 >200ms 记 warn」
//! and 4.11 「诊断日志本地轮转」: the log is only useful if a user can turn more
//! of it on without a rebuild *and* if a typo in that request cannot switch the
//! log off.
//!
//! ## Why this lives in the domain layer
//!
//! The parsing itself belongs to `tracing-subscriber`. What does not belong to it
//! is the failure policy, and that is the part with a user-visible consequence:
//!
//! * `EnvFilter::try_from_env` errors when the variable is unset, so the caller
//!   must choose a fallback anyway.
//! * `EnvFilter::new(dirs)` is *lossy* — it keeps the directives that parse and
//!   prints `ignoring \`x\`: …` per bad one to **stderr**, which in a windowed
//!   Windows build nobody sees. A user who writes `RUST_LOG=git_core=informative`
//!   would silently end up with a filter that enables nothing, and the log — the
//!   artifact support asked them for — would be empty.
//!
//! Deciding "which directives survive, and what fills the gaps" is policy, so it
//! lives here where it can be unit-tested, and the shell is left with a string it
//! knows will parse. This module depends on `std` only, like the rest of the
//! domain layer (DESIGN.md 4.12.2).

/// Environment variable the user sets to raise the verbosity.
///
/// Deliberately `RUST_LOG` rather than an app-specific name: every support
/// article for a Rust program says "`RUST_LOG=debug`", and an app-specific name
/// would make the one recipe users already know wrong for this app.
pub const LOG_FILTER_ENV: &str = "RUST_LOG";

/// The filter used when the environment says nothing.
///
/// `info` because the per-command record *is* the log at this level: DESIGN.md
/// treats the diagnostic log as something a user can be asked to attach, and a
/// log containing only warnings cannot answer "what did you do before it broke".
/// Library crates stay at `warn` — their internal chatter is about our debugging
/// sessions, not the user's problem. The two app targets are listed explicitly so
/// that raising the app to `info` does not drag every transitive crate up with it.
///
/// The order is not cosmetic: the global directive comes first so a reader meets
/// the floor before the exceptions. See [`effective_filter`] for the ordering it
/// emits.
pub const DEFAULT_LOG_FILTER: &str = "warn,git_core=info,git_desktop_app=info";

/// One parsed directive: an optional target prefix plus a verbosity floor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directive {
    /// Module path prefix; `None` means "everything" — the global floor.
    pub target: Option<String>,
    /// Verbosity floor for that target.
    pub level: Level,
}

impl Directive {
    /// Canonical text, the only form [`effective_filter`] emits.
    ///
    /// Round-tripping through this form is what makes the shell's parse step a
    /// formality: the string we hand over contains exactly the directives we
    /// decided on, with nothing for a stray `[`, `=` or comma to reinterpret.
    pub fn to_canonical(&self) -> String {
        match &self.target {
            Some(target) => format!("{target}={}", self.level.as_str()),
            None => self.level.as_str().to_string(),
        }
    }
}

/// Verbosity floors, in increasing order of chattiness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Nothing at all. Reachable on purpose: `RUST_LOG=off` is how a user
    /// silences the log, and a policy that quietly ignored it would be lying.
    Off,
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl Level {
    /// Canonical spelling, matching `tracing`'s own `Display` for the equivalent
    /// type so the emitted string parses back identically.
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Off => "off",
            Level::Error => "error",
            Level::Warn => "warn",
            Level::Info => "info",
            Level::Debug => "debug",
            Level::Trace => "trace",
        }
    }
}

/// Parse one level, accepting the spellings `tracing` accepts.
///
/// Both the names (case-insensitively) and the numeric form `0..=5` are
/// documented syntax for `RUST_LOG`, so rejecting either would break a filter
/// string copied from any other Rust project's README.
pub fn parse_level(text: &str) -> Option<Level> {
    match text.trim() {
        "" => None,
        raw => match raw.parse::<u32>() {
            Ok(number) => match number {
                0 => Some(Level::Off),
                1 => Some(Level::Error),
                2 => Some(Level::Warn),
                3 => Some(Level::Info),
                4 => Some(Level::Debug),
                5 => Some(Level::Trace),
                _ => None,
            },
            Err(_) => Some(match raw.to_ascii_lowercase().as_str() {
                "off" => Level::Off,
                "error" => Level::Error,
                "warn" => Level::Warn,
                "info" => Level::Info,
                "debug" => Level::Debug,
                "trace" => Level::Trace,
                _ => return None,
            }),
        },
    }
}

/// Is `candidate` usable as a target prefix in a re-serialized directive?
///
/// Two constraints, both load-bearing:
///
/// * **Characters.** `tracing-subscriber` is laxer here — it only constrains the
///   first character. The stricter rule is ours because [`effective_filter`] joins
///   the surviving directives into one string: a target carrying `,`, `=` or a
///   bracket would change how that string splits, so a directive we "kept" could
///   turn into two directives we never chose. Underscore, dash, colon and dot
///   cover every Rust path and crate name in practice; `/` keeps directory-like
///   targets usable.
/// * **First character.** It must start like an identifier. This is the seam that
///   keeps the round trip closed: `tracing-subscriber`'s grammar rejects a
///   directive beginning with `.` or `/`, so emitting one would hand the caller a
///   string that its own parser refuses — turning a typo in `RUST_LOG` into a
///   filter we have to discard wholesale.
pub fn is_valid_target(candidate: &str) -> bool {
    let mut chars = candidate.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | ':' | '.' | '/'))
}

/// Parse one directive, `None` when it must be dropped.
///
/// Accepts the three shapes that are worth supporting and that a user can
/// plausibly type:
///
/// * `target=level` — the normal case;
/// * a bare level (`debug`, `3`) — the global floor;
/// * a bare target (`git_core`) — every level for that target, which is what
///   `tracing-subscriber` means by it, so the same string behaves the same here as
///   in any other Rust program.
///
/// Rejected: an empty segment, an unknown level after `=`, a malformed or
/// structurally unsafe target, and span/field selectors (`[span]{field}`) which
/// are a debugging feature whose grammar is easy to get half-right and whose
/// failure mode — an over-narrow filter — is invisible to the user.
pub fn parse_directive(text: &str) -> Option<Directive> {
    let segment = text.trim();
    if segment.is_empty() {
        return None;
    }
    if let Some((raw_target, raw_level)) = segment.split_once('=') {
        let target = raw_target.trim();
        if !is_valid_target(target) {
            return None;
        }
        let level = parse_level(raw_level)?;
        return Some(Directive {
            target: Some(target.to_string()),
            level,
        });
    }
    if segment.contains(['[', ']', '{', '}', '(', ')', ' ', '\t']) {
        return None;
    }
    if let Some(level) = parse_level(segment) {
        return Some(Directive {
            target: None,
            level,
        });
    }
    if !is_valid_target(segment) {
        return None;
    }
    // A bare number that is not a level (`6`) is a typo, not a module named `6`;
    // treating it as a target would add a directive that matches nothing and hide
    // the mistake.
    if segment.parse::<u32>().is_ok() {
        return None;
    }
    // Bare target: every level, matching upstream's documented meaning. `Trace`
    // is the top of the enum, so it is the floor that admits everything.
    Some(Directive {
        target: Some(segment.to_string()),
        level: Level::Trace,
    })
}

/// The filter string handed to the subscriber.
///
/// `raw` is the environment variable as read (`None` when unset). The returned
/// string always parses and always contains at least one directive, which is what
/// lets the caller treat a parse failure as a bug rather than as user input.
///
/// Two override rules, both chosen for the behaviour a user expects rather than
/// for parsing convenience:
///
/// 1. **A global level from the user replaces the defaults entirely.**
///    `RUST_LOG=off` must mean an empty log, not "empty except for our two
///    targets", or the one switch everybody reaches for does nothing. The same
///    rule makes `RUST_LOG=debug` mean exactly debug-everywhere.
/// 2. **A target the user names replaces our default for that target.** Otherwise
///    `RUST_LOG=git_core=trace` would sit next to `git_core=info` and leave the
///    winner to whatever order the directive sort happens to produce.
///
/// Within one directive set, a repeated target keeps the **last** mention: in
/// `RUST_LOG=git_core=info,git_core=off` the second one is the edit the user just
/// made.
///
/// Output order: global floor first, then targets from shortest prefix to longest
/// — the same most-general-to-most-specific reading order `tracing-subscriber`
/// uses internally, so the string in the startup line can be read top-down as the
/// resolution order.
pub fn effective_filter(raw: Option<&str>) -> String {
    let defaults = parse_set(DEFAULT_LOG_FILTER);
    let user = parse_set(raw.unwrap_or_default());

    let global = user.iter().find(|d| d.target.is_none()).cloned();
    let targets: Vec<Directive> = user.into_iter().filter(|d| d.target.is_some()).collect();

    let mut chosen: Vec<Directive> = Vec::new();
    match &global {
        Some(level) => chosen.push(level.clone()),
        None => {
            for default in defaults {
                let overridden = targets
                    .iter()
                    .any(|d| d.target.as_deref() == default.target.as_deref());
                if !overridden {
                    chosen.push(default);
                }
            }
        }
    }
    chosen.extend(targets);
    chosen.sort_by(|a, b| match (&a.target, &b.target) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) => std::cmp::Ordering::Greater,
        (Some(x), Some(y)) => x.len().cmp(&y.len()).then_with(|| x.cmp(y)),
    });
    chosen
        .iter()
        .map(Directive::to_canonical)
        .collect::<Vec<_>>()
        .join(",")
}

/// Parse a comma-separated filter string, dropping what cannot be honoured.
///
/// Later mentions of the same target win, which is what makes
/// [`effective_filter`] rule 3 hold for the defaults too.
fn parse_set(text: &str) -> Vec<Directive> {
    let mut out: Vec<Directive> = Vec::new();
    for segment in text.split(',') {
        let Some(directive) = parse_directive(segment) else {
            continue;
        };
        if let Some(existing) = out
            .iter_mut()
            .find(|d| d.target == directive.target && d.target.is_some())
        {
            *existing = directive;
        } else {
            out.push(directive);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default must be usable unconditionally: it is the last-resort filter,
    /// so a typo here means every install on earth logs nothing.
    #[test]
    fn every_default_directive_parses() {
        for segment in DEFAULT_LOG_FILTER.split(',') {
            let directive = parse_directive(segment);
            assert!(directive.is_some(), "`{segment}` must parse");
        }
    }

    /// The property the shell relies on: whatever the user writes, the result is
    /// a non-empty set of directives that all parse back.
    #[test]
    fn output_always_parses_and_is_never_empty() {
        let inputs = [
            None,
            Some(""),
            Some("   "),
            Some("git_core=informative"),
            Some("="),
            Some(",,,"),
            Some("not a filter at all!!"),
            Some("[span]{field}"),
            Some("off"),
            Some("trace"),
            Some("git_core"),
            Some("debug,git_core=trace,git_desktop_app=off"),
            Some("0"),
            Some("5"),
            Some("6"),
            Some("DEBUG"),
            Some("git_core = trace"),
        ];
        for input in inputs {
            let out = effective_filter(input);
            assert!(!out.is_empty(), "{input:?} produced an empty filter");
            for segment in out.split(',') {
                assert!(
                    parse_directive(segment).is_some(),
                    "{input:?} produced `{out}`, whose `{segment}` does not parse"
                );
            }
        }
    }

    #[test]
    fn unset_environment_falls_back_to_the_shipped_default() {
        assert_eq!(effective_filter(None), DEFAULT_LOG_FILTER);
        assert_eq!(effective_filter(Some("")), DEFAULT_LOG_FILTER);
    }

    /// The failure this module exists to prevent.
    #[test]
    fn a_typoed_level_cannot_silence_the_log() {
        let out = effective_filter(Some("git_core=informative"));
        assert_eq!(
            out, DEFAULT_LOG_FILTER,
            "bad directive dropped, defaults kept"
        );
    }

    #[test]
    fn one_bad_directive_does_not_discard_the_good_ones() {
        let out = effective_filter(Some("garbage!!=maybe,git_core=trace"));
        assert_eq!(out, "warn,git_core=trace,git_desktop_app=info");
    }

    /// Rule 1: `RUST_LOG=off` has to mean an empty log.
    #[test]
    fn a_global_level_replaces_the_defaults() {
        assert_eq!(effective_filter(Some("off")), "off");
        assert_eq!(effective_filter(Some("0")), "off");
        assert_eq!(effective_filter(Some("debug")), "debug");
        assert_eq!(effective_filter(Some("3")), "info");
    }

    /// Rule 2: naming a target replaces our floor for it, and nothing else.
    #[test]
    fn a_named_target_replaces_only_its_own_default() {
        assert_eq!(
            effective_filter(Some("git_core=trace")),
            "warn,git_core=trace,git_desktop_app=info"
        );
    }

    /// Rule 3: last mention wins, so editing an existing value behaves.
    #[test]
    fn repeated_target_keeps_the_last_mention() {
        assert_eq!(
            effective_filter(Some("git_core=info,git_core=off")),
            "warn,git_core=off,git_desktop_app=info"
        );
        assert_eq!(effective_filter(Some("debug,debug")), "debug");
    }

    /// A bare target is documented `tracing` syntax meaning "everything for that
    /// target"; keeping that meaning avoids a surprising difference between this
    /// app and every other Rust program.
    #[test]
    fn bare_target_means_every_level_for_that_target() {
        let out = effective_filter(Some("gix"));
        assert!(out.contains("gix=trace"), "{out}");
        assert!(out.contains("warn"), "{out}");
    }

    /// A bare number outside `0..=5` is a typo, not a module called `6`: keeping it
    /// as a target would add a directive matching nothing and hide the mistake.
    #[test]
    fn an_out_of_range_number_is_dropped_not_treated_as_a_target() {
        assert_eq!(effective_filter(Some("6")), DEFAULT_LOG_FILTER);
        assert!(!effective_filter(Some("git_core=trace,6")).contains(",6"));
    }

    /// Reading the startup line top-down must match how the filter resolves:
    /// global floor, then shortest prefix, then longest.
    #[test]
    fn output_is_ordered_global_then_shortest_target_first() {
        let out = effective_filter(Some("git_core::domain=trace,git_core=debug"));
        assert_eq!(
            out,
            "warn,git_core=debug,git_desktop_app=info,git_core::domain=trace"
        );
    }

    #[test]
    fn levels_accept_names_numbers_and_any_case() {
        assert_eq!(parse_level("DEBUG"), Some(Level::Debug));
        assert_eq!(parse_level(" debug "), Some(Level::Debug));
        assert_eq!(parse_level("4"), Some(Level::Debug));
        assert_eq!(parse_level("5"), Some(Level::Trace));
        assert_eq!(parse_level("6"), None, "only 0..=5 exist");
        assert_eq!(parse_level(""), None);
        assert_eq!(parse_level("warning"), None);
    }

    #[test]
    fn levels_are_ordered_by_chattiness() {
        assert!(Level::Info < Level::Debug);
        assert!(Level::Debug < Level::Trace);
        assert!(Level::Off < Level::Error, "off silences even errors");
    }

    /// Structural characters are the reason targets are validated before being
    /// re-joined into one string.
    /// Structural characters and a non-identifier start are both rejected: the
    /// first would split the joined string, the second would be refused by
    /// `tracing-subscriber`'s own grammar after we handed it over.
    #[test]
    fn targets_with_structural_characters_are_rejected() {
        for bad in [
            "git,core",
            "git=core",
            "git[0]",
            "git core",
            "",
            " ",
            "git\n",
            ".hidden",
            "/abs/path",
            "1abc",
        ] {
            assert!(!is_valid_target(bad), "`{bad}` must not be a target");
        }
        for good in [
            "git_core",
            "git_core::domain",
            "git-desktop-app",
            "git-core=info".split('=').next().unwrap(),
            "a/b",
            "_private",
        ] {
            assert!(is_valid_target(good), "`{good}` must be a target");
        }
    }

    /// Span and field selectors are dropped rather than half-honoured; the
    /// alternative is a filter that silently logs almost nothing.
    #[test]
    fn span_and_field_selectors_are_dropped() {
        assert!(parse_directive("[repo.dispatch]").is_none());
        assert!(parse_directive("git_core[span]{field}=debug").is_none());
        assert!(parse_directive("{command}").is_none());
    }

    /// The emitted string is canonical text, so `RUST_LOG=DEBUG` and
    /// `RUST_LOG=4` must produce the same log configuration — otherwise two users
    /// describing "my filter" to support would not be comparable.
    #[test]
    fn output_is_canonical_regardless_of_input_spelling() {
        let name = effective_filter(Some("DEBUG"));
        let number = effective_filter(Some("4"));
        let upper = effective_filter(Some("Debug"));
        assert_eq!(name, number);
        assert_eq!(name, upper);
        assert_eq!(name, "debug");
    }
}
