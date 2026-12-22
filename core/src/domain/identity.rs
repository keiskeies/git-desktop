//! Effective commit identity (DESIGN.md 2.10.3 / 2.11.1 / 4.10 安全).
//!
//! "Who is *me*" is a first-class fact in three surfaces: the identity wizard
//! shows what is currently configured, `User ▸ me` filters the Log by it (5.5),
//! and `My Commits` dimming highlights it. All three must agree, and none of
//! them may invent the answer — deriving "me" from e.g. the newest commit's
//! author is wrong the moment a foreign commit is on top, and a setting the
//! engine never reads is a trust defect (D32/D33).
//!
//! Resolution is layered, in two deliberately different policies:
//!
//! * **Committing** and *"what would git sign with"* use the **effective**
//!   identity — system, then global, then repo-local, then worktree, in git's own
//!   precedence ([`IdentityLayers::resolve_effective`]). That is what keeps a
//!   fresh clone commutable and what makes the identity wizard's 全局 target real
//!   (2.10.3 / 2.11.1: “全局或本仓库”). The security property 4.10 protects here is
//!   *not executing* untrusted repository config, and that is enforced by the
//!   trust gate in front of every write (`ensure_trusted`), not by reading a
//!   narrower file; `user.name` / `user.email` are not among 4.10's executable
//!   keys (`core.fsmonitor`, `core.sshCommand`, `core.hooksPath`,
//!   `diff.external`, `textconv`, `core.pager`, `filter.*`,
//!   `credential.helper`) and only string values are ever parsed.
//! * **"Who is the person"** uses the **user** identity — the machine-level
//!   layers the user configured once (system + global), excluding repository
//!   data ([`IdentityLayers::resolve_user`]). A borrowed repository's
//!   repo-local `user.name` must not rename the person, and the settings page must
//!   not offer a repository's value as the one to sign-off with.
//!
//! Scope within a policy is "last definition wins", exactly git's overlay order: a
//! later layer (or a later line, or a value pulled in by an `include.path` later in
//! the list) overrides an earlier one per key, and name and email may come from
//! different layers because git resolves each key independently.

/// Config layer an identity value was read from. The vocabulary is git's own
/// `--show-scope` output and therefore not identity's private vocabulary: it lives
/// in [`crate::domain::config`] next to the parser that produces it, so every
/// surface that quotes a config layer back to the user — identity, commit
/// template, and the settings page after them — answers with the same five labels
/// instead of maintaining parallel enums that drift (D31: the engine states a
/// fact once and consumers read it).
///
/// The name stays `IdentitySource` here because that is what the wire DTO and the
/// Log's "configured where?" tooltip call it; renaming the consumers to chase the
/// move would be churn without benefit.
///
/// Distinct from [`crate::ports::IdentityScope`], which is a *write* target
/// (`Repository` / `Global`): a read answer cannot be encoded as a two-value
/// write target, because "configured in the system config" and "not configured
/// at all" must not render the same way.
pub use super::config::ConfigScope as IdentitySource;

/// A config value plus the layer it is attributed to. `source: None` means the
/// value was read but its layer could not be attributed (unknown scope label):
/// showing a real identity without provenance beats hiding it, while the
/// "configured where?" affordance stays honest by omitting the layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentityValue {
    pub value: String,
    pub source: Option<IdentitySource>,
}

/// The effective commit identity: the name and email git would sign with, and
/// where each is configured. `None` means the key is set in no readable layer —
/// the state the UI must show as unset, because it is exactly where the first
/// commit fails with `E_AUTHOR_IDENTITY` (2.10.3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EffectiveIdentity {
    pub name: Option<IdentityValue>,
    pub email: Option<IdentityValue>,
}

impl EffectiveIdentity {
    /// Both halves present and non-blank: the state in which committing needs no
    /// identity wizard. Blank counts as unset because git refuses to commit
    /// with it, and the write lane enforces the same rule
    /// (`adapters/git2.rs::identity` rejects a blank `user.name`/`user.email`).
    pub fn is_complete(&self) -> bool {
        self.display_name().is_some() && self.display_email().is_some()
    }

    /// Name to label "me" with. Trimming is load-bearing: `LogFilter.user`
    /// compares against the author name git renders in the log (5.5), and a
    /// config value can carry stray whitespace, which would otherwise produce a
    /// filter that matches nothing while looking selected.
    pub fn display_name(&self) -> Option<&str> {
        trimmed(self.name.as_ref())
    }

    /// Email for the email-side match, same trimming rule as
    /// [`EffectiveIdentity::display_name`]. The engine switches to email
    /// comparison when the needle contains `@` (`domain::logwalk`), which is how
    /// an identity whose `user.name` differs from the commits' author name still
    /// filters correctly.
    pub fn display_email(&self) -> Option<&str> {
        trimmed(self.email.as_ref())
    }

    /// The needle to hand to `LogFilter.user` for "my commits", plus the commit
    /// field that needle matches — see [`EffectiveIdentity::filter_needle`] and
    /// [`EffectiveIdentity::filter_field`] for the rules. `None` for both when
    /// nothing usable is configured (the point at which the menu item is disabled
    /// rather than filtering everything away).
    ///
    /// Returned as a pair because the two halves are one decision: shipping the
    /// field alongside the needle is what stops the shell's row dimming from
    /// re-deriving the rule and drifting from the engine's row filtering (D31 —
    /// the engine is the contract, the shell renders its answer).
    pub fn filter_match(&self) -> Option<(&str, AuthorField)> {
        let email = self
            .display_email()
            // An `@` is what makes a string usable as an email *needle*:
            // `domain::logwalk` switches to email comparison exactly when the
            // needle contains `@`, so an `@`-less configured email would be
            // compared against the author *name* and match nothing. The app
            // validates the address when it writes one (`identity.email_invalid`,
            // `session::set_identity`), so this only guards a hand-edited config.
            .filter(|value| value.contains('@'));
        match email {
            Some(value) => Some((value, AuthorField::Email)),
            None => self.display_name().map(|value| (value, AuthorField::Name)),
        }
    }

    /// The needle to hand to `LogFilter.user` for "my commits", or `None` when
    /// nothing usable is configured.
    ///
    /// Email is preferred whenever one is usable, name only as a fallback:
    /// people commit under many spellings of a name (`Ada`, `Ada L.`, `ada`) but
    /// normally under one address, and the address is the only one of the two
    /// that git itself treats as the account. Falling back to the name keeps "me"
    /// working for the commits a person made from a machine where only
    /// `user.name` was configured.
    ///
    /// This is a *needle*, not a label: the menu shows
    /// [`EffectiveIdentity::display_name`] so the row reads like a person, while
    /// matching happens on this value.
    pub fn filter_needle(&self) -> Option<&str> {
        self.filter_match().map(|(needle, _)| needle)
    }

    /// Which commit field [`EffectiveIdentity::filter_needle`] compares against.
    pub fn filter_field(&self) -> Option<AuthorField> {
        self.filter_match().map(|(_, field)| field)
    }
}

/// The half of an author identity a `LogFilter.user` needle is compared against,
/// mirroring `domain::logwalk::PreparedFilter::matches` (email when the needle
/// contains `@`, name otherwise). A separate type because it is part of the wire
/// contract, not just an internal branch: the shell dims *my* rows and must use
/// the same field the engine filtered on, or the Log shows a highlighted "me"
/// filter over rows the filter itself rejects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorField {
    Name,
    Email,
}

fn trimmed(value: Option<&IdentityValue>) -> Option<&str> {
    let value = value?.value.trim();
    (!value.is_empty()).then_some(value)
}

/// The raw per-layer identity entries, in git's resolution order. Public with a
/// deliberately small surface: tests and the settings page ("this value comes
/// from your global config") assert on the layers, not only on the answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdentityLayers {
    entries: Vec<(String, String, Option<IdentitySource>)>,
}

impl IdentityLayers {
    /// The identity git would sign with in this repository: every layer it
    /// reported, resolved independently per key, last definition wins — git's rule
    /// (git-config(1): "the value … will be the last one that was set"). The
    /// winning layer is whichever layer defined the winning value and nothing
    /// else: an override from a layer this build cannot name yields an
    /// unattributed value rather than inheriting the previous layer's claim,
    /// because "configured in your global config" would then describe a value
    /// that no longer comes from there.
    ///
    /// Use this for anything that must agree with the command line: the
    /// write-lane signature of a trusted repository (2.10.3) and the fallback
    /// that keeps `User ▸ me` working when the user identity is unset.
    pub fn resolve_effective(&self) -> EffectiveIdentity {
        self.resolve_including(&[])
    }

    /// The *person's* identity: the layers the user configured once, on this
    /// machine, as opposed to the identity a checked-out repository brings along
    /// (DESIGN.md 2.11.1 身份配置 writes exactly these two targets, 全局 or
    /// 本仓库).
    ///
    /// `local` and `worktree` are excluded because they are repository data: a
    /// borrowed repository must not rename the person, and without this rule a
    /// coworker's clone-specific `user.name` would both become "me" and be
    /// offered as *the* value to sign-off with (2.14.x Sign-off). `system` and
    /// `global` are included because they are machine-level choices — and system
    /// stays in even though `GitWrite::set_identity` cannot write it, because a
    /// fleet-provisioned `/etc/gitconfig` identity really is that person's
    /// identity.
    ///
    /// Returns both halves unset when the person configured nothing, which is the
    /// state the identity wizard and the sign-off path must handle.
    pub fn resolve_user(&self) -> EffectiveIdentity {
        self.resolve_including(&[IdentitySource::System, IdentitySource::Global])
    }

    /// Shared resolution: entries whose layer is listed in `person_layers` (or
    /// every entry, when `person_layers` is empty) win per key, last definition
    /// wins. An entry with no attributable layer takes part in both policies:
    /// refusing to use a value because a future git named its layer in a way this
    /// build does not know would turn a working identity into "unset".
    fn resolve_including(&self, person_layers: &[IdentitySource]) -> EffectiveIdentity {
        let mut name: Option<IdentityValue> = None;
        let mut email: Option<IdentityValue> = None;
        for (key, value, source) in &self.entries {
            if !person_layers.is_empty()
                && source.is_some_and(|layer| !person_layers.contains(&layer))
            {
                continue;
            }
            let slot = match normalize_key(key).as_deref() {
                Some("user.name") => &mut name,
                Some("user.email") => &mut email,
                _ => continue,
            };
            *slot = Some(IdentityValue {
                value: value.clone(),
                source: *source,
            });
        }
        EffectiveIdentity { name, email }
    }

    /// Entries collected by [`parse_config_list_scoped`]: `(key, value, layer)`
    /// in git's print order, identity keys only.
    pub fn entries(&self) -> &[(String, String, Option<IdentitySource>)] {
        &self.entries
    }
}

/// `Some(lowercased key)` when the key is one of the two identity keys, `None`
/// for everything else.
///
/// Only these two keys are recognised on purpose: everything else in the config
/// — including the `include.path` lines that create the layers — is noise for
/// identity, and filtering here keeps the resolution free of ever-growing
/// config-key knowledge. Case is normalised because gitconfig section and
/// variable names are case-insensitive (git-config(1)), so `[USER] Name` is the
/// same key as `user.name`; `--list` prints the key as configured.
fn normalize_key(key: &str) -> Option<String> {
    let lower = key.to_ascii_lowercase();
    matches!(lower.as_str(), "user.name" | "user.email").then_some(lower)
}

/// Parses the NUL-separated output of `git config --list --show-scope -z`.
///
/// The measured field layout (git 2.56.0, `git config --list --show-scope -z`)
/// is a *pair* of fields per entry: the scope label alone, then `key\nvalue` —
/// `local\0user.name\nAda\0global\0user.email\nada@x.io\0`. The label repeats for
/// every entry, so each value is attributed to the label directly above it and a
/// label this build does not know clears the attribution rather than leaking the
/// previous layer's claim onto it.
///
/// The older line-oriented shape — `scope\nkey=value` inside a single field —
/// is accepted too, because the supported floor is git 2.30 (4.10) and the
/// `-z` field split is newer than that. The two shapes cannot be confused: a
/// git config key always contains a `.` (section.variable), so a field whose
/// first line is exactly `local` / `global` / `system` / `worktree` is a scope,
/// never a key.
///
/// NUL separation is what makes the value unambiguous, which is exactly why the
/// adapter asks for `-z`: a value containing a newline or an `=` is not
/// representable in the line-oriented form, and here it survives verbatim
/// because the key is split at the *first* newline of the entry field only.
///
/// Total and lossy-tolerant by design: a field that matches neither shape
/// contributes no entry rather than failing the read, because an identity that
/// cannot be displayed must degrade to "me is unset" — never to an error dialog
/// while loading the Log.
///
/// Field order is git's resolution order, so [`IdentityLayers::resolve_effective`]
/// reproduces git's own precedence without re-deriving config file paths.
pub fn parse_config_list_scoped(output: &str) -> IdentityLayers {
    let mut entries: Vec<(String, String, Option<IdentitySource>)> = Vec::new();
    let mut pending: Option<IdentitySource> = None;
    for field in output.split('\0') {
        if field.is_empty() {
            continue;
        }
        let Some((head, tail)) = field.split_once('\n') else {
            // Label-position field: git's `-z` scope label never contains a
            // newline and precedes every entry (verified on git 2.56.0 —
            // `--show-scope -z` repeats the label for each key rather than
            // printing it once per layer), and a Shape A entry field always has
            // a newline because `key` and `value` are separated by one. So a
            // field without a newline is exactly the label. An unrecognised
            // label is a layer this build cannot name, so it *clears* the
            // attribution: carrying the previous label onto this value would put
            // the value in a config file it does not come from.
            pending = IdentitySource::from_git_label(field);
            continue;
        };
        if let Some(source) = IdentitySource::from_git_label(head) {
            // Shape B (line-oriented shape, `scope\nkey=value`). Unreachable on
            // the adapter path — the adapter always passes `-z` — but kept
            // because parsing it costs one branch and a misread here would only
            // ever under-report identity, never invent one. The terminator that
            // form appends is stripped from the value.
            pending = Some(source);
            let value = tail.strip_suffix('\n').unwrap_or(tail);
            if let Some((key, value)) = value.split_once('=') {
                push_identity(&mut entries, key, value, Some(source));
            }
            continue;
        }
        // Shape A entry field: `key\nvalue`, attributed to the label above it.
        // The value is taken byte-for-byte: `user.name\n` is git reporting an
        // explicitly empty value, and an empty local value overrides the global
        // one for `git commit` too (which then refuses to run), so a blank is
        // information and must not be dropped. Trimming happens at the display
        // and matching boundary ([`EffectiveIdentity::display_name`]), not here.
        push_identity(&mut entries, head, tail, pending);
    }
    IdentityLayers { entries }
}

/// Appends the entry when `key` is an identity key; other keys are dropped here
/// so [`IdentityLayers`] only ever holds what resolution can use.
fn push_identity(
    entries: &mut Vec<(String, String, Option<IdentitySource>)>,
    key: &str,
    value: &str,
    source: Option<IdentitySource>,
) {
    if normalize_key(key).is_some() {
        entries.push((key.to_string(), value.to_string(), source));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// git ≥ 2.46 field stream: `scope\0` then `key\nvalue\0` (measured on git
    /// 2.56.0 — the label is its own field and precedes the entry it labels).
    fn modern(items: &[(&str, &str, &str)]) -> String {
        let mut out = String::new();
        for (scope, key, value) in items {
            out.push_str(scope);
            out.push('\0');
            out.push_str(key);
            out.push('\n');
            out.push_str(value);
            out.push('\0');
        }
        out
    }

    /// git 2.26–2.45 field stream: `scope\nkey=value\0`.
    fn legacy(items: &[(&str, &str, &str)]) -> String {
        let mut out = String::new();
        for (scope, key, value) in items {
            out.push_str(scope);
            out.push('\n');
            out.push_str(key);
            out.push('=');
            out.push_str(value);
            out.push('\0');
        }
        out
    }

    fn name_source(identity: &EffectiveIdentity) -> Option<IdentitySource> {
        identity.name.as_ref().and_then(|value| value.source)
    }

    #[test]
    fn modern_layers_resolve_last_defined_wins() {
        let out = modern(&[
            ("system", "user.name", "System Name"),
            ("system", "user.email", "system@x.io"),
            ("global", "user.name", "Global Name"),
            ("global", "user.email", "global@x.io"),
            ("local", "user.name", "Local Name"),
        ]);
        let identity = parse_config_list_scoped(&out).resolve_effective();
        assert_eq!(identity.display_name(), Some("Local Name"));
        assert_eq!(name_source(&identity), Some(IdentitySource::Local));
        // Email stays attributed to the layer that actually defines it.
        assert_eq!(identity.display_email(), Some("global@x.io"));
        assert_eq!(
            identity.email,
            Some(IdentityValue {
                value: "global@x.io".into(),
                source: Some(IdentitySource::Global)
            })
        );
        assert!(identity.is_complete());
    }

    #[test]
    fn legacy_layers_resolve_identically() {
        let out = legacy(&[
            ("system", "user.name", "System Name"),
            ("global", "user.name", "Global Name"),
            ("local", "user.name", "Local Name"),
            ("global", "user.email", "global@x.io"),
        ]);
        let identity = parse_config_list_scoped(&out).resolve_effective();
        assert_eq!(identity.display_name(), Some("Local Name"));
        assert_eq!(name_source(&identity), Some(IdentitySource::Local));
        assert_eq!(identity.display_email(), Some("global@x.io"));
    }

    #[test]
    fn multiline_value_survives_nul_separation() {
        // The exact payload that is unparsable without `-z`: a value containing
        // a newline plus an `=` would otherwise read as a legacy record.
        let out = modern(&[("local", "user.name", "line1\nuser.email=fake@x.io")]);
        let identity = parse_config_list_scoped(&out).resolve_effective();
        assert_eq!(
            identity.name.as_ref().map(|value| value.value.as_str()),
            Some("line1\nuser.email=fake@x.io")
        );
        // The embedded text must not leak into the email key.
        assert_eq!(identity.email, None);
    }

    #[test]
    fn keys_are_case_insensitive_like_git() {
        let out = modern(&[("local", "USER.Name", "Mixed")]);
        assert_eq!(
            parse_config_list_scoped(&out)
                .resolve_effective()
                .display_name(),
            Some("Mixed")
        );
        let out = legacy(&[("local", "User.Email", "mixed@x.io")]);
        assert_eq!(
            parse_config_list_scoped(&out)
                .resolve_effective()
                .display_email(),
            Some("mixed@x.io")
        );
    }

    #[test]
    fn unknown_scope_keeps_value_without_provenance() {
        let out = modern(&[
            ("future", "user.name", "Named"),
            ("future", "user.email", "w@x.io"),
        ]);
        let identity = parse_config_list_scoped(&out).resolve_effective();
        assert_eq!(identity.display_name(), Some("Named"));
        assert_eq!(name_source(&identity), None);
        assert_eq!(identity.display_email(), Some("w@x.io"));
    }

    #[test]
    fn unattributed_override_does_not_claim_the_overridden_layer() {
        // The value moves (last wins) but the provenance claim does not: saying
        // "from your global config" about a value that no longer comes from
        // there would be a false statement in the UI, so the winner is simply
        // reported without a layer.
        let out = modern(&[
            ("global", "user.name", "Global"),
            ("future", "user.name", "Renamed"),
        ]);
        let identity = parse_config_list_scoped(&out).resolve_effective();
        assert_eq!(identity.display_name(), Some("Renamed"));
        assert_eq!(name_source(&identity), None);
    }

    #[test]
    fn known_scope_after_unknown_one_repairs_provenance() {
        // `pending` is per-entry, so an unlabellable record only costs its own
        // provenance; the next labelled record is attributed normally.
        let out = modern(&[
            ("future", "user.name", "Ghost"),
            ("local", "user.name", "Local Name"),
        ]);
        let identity = parse_config_list_scoped(&out).resolve_effective();
        assert_eq!(identity.display_name(), Some("Local Name"));
        assert_eq!(name_source(&identity), Some(IdentitySource::Local));
    }

    #[test]
    fn missing_keys_resolve_to_unset() {
        let identity = parse_config_list_scoped("").resolve_effective();
        assert_eq!(identity, EffectiveIdentity::default());
        assert!(!identity.is_complete());
    }

    #[test]
    fn blank_values_count_as_unset() {
        let out = modern(&[
            ("local", "user.name", "   "),
            ("local", "user.email", "a@b.c"),
        ]);
        let identity = parse_config_list_scoped(&out).resolve_effective();
        assert!(!identity.is_complete());
        // Honest display: a blank name is shown as nothing, never as a filter.
        assert_eq!(identity.display_name(), None);
        assert_eq!(identity.display_email(), Some("a@b.c"));
    }

    #[test]
    fn explicitly_empty_local_value_overrides_a_usable_global_one() {
        // Measured: `git config user.name ""` still lists the key, as
        // `user.name\n` (empty value), and `git commit` then refuses to run —
        // the empty value really does shadow the global one. Dropping the entry
        // would show a name the command line cannot use, so the blank wins.
        let out = modern(&[("global", "user.name", "Global Name")]);
        assert_eq!(
            parse_config_list_scoped(&out)
                .resolve_effective()
                .display_name(),
            Some("Global Name")
        );
        let identity =
            parse_config_list_scoped(&format!("{out}local\0user.name\n\0")).resolve_effective();
        assert_eq!(
            identity
                .name
                .as_ref()
                .map(|value| (value.value.as_str(), value.source)),
            Some((String::new().as_str(), Some(IdentitySource::Local)))
        );
        assert_eq!(identity.display_name(), None);
        assert!(!identity.is_complete());
    }

    #[test]
    fn whitespace_only_identity_is_never_sent_as_a_filter() {
        // Guards the invariant `User ▸ me` relies on: whatever display_name
        // returns is non-empty, so the engine never receives "" as a user
        // needle (which logwalk would treat as "no filter").
        for value in ["", " ", "\t", "\n"] {
            let out = modern(&[("local", "user.name", value)]);
            assert!(parse_config_list_scoped(&out)
                .resolve_effective()
                .display_name()
                .is_none());
        }
    }

    #[test]
    fn legacy_terminator_newline_is_stripped_from_the_value() {
        // The line-oriented form ends each record with a newline before the
        // NUL; that terminator is data-free and must not become part of a name
        // (a trailing space in a name would otherwise break exact matching).
        let identity = parse_config_list_scoped("local\nuser.name=Local\n\0").resolve_effective();
        assert_eq!(
            identity.name.as_ref().map(|value| value.value.as_str()),
            Some("Local")
        );
    }

    #[test]
    fn unrelated_config_is_ignored() {
        let out = modern(&[
            ("local", "core.repositoryformatversion", "0"),
            ("local", "include.path", "./other.gitconfig"),
            ("local", "user.name", "Real"),
        ]);
        let layers = parse_config_list_scoped(&out);
        assert_eq!(layers.entries().len(), 1);
        assert_eq!(layers.resolve_effective().display_name(), Some("Real"));
    }

    #[test]
    fn malformed_records_are_skipped_without_failing() {
        // Hostile fields before a good one: a scope label followed by a key with
        // no value separator, a legacy body with no `=`, and a legacy body with
        // an unknown key. None may poison the records that follow.
        let out = concat!(
            "user.name\0",
            "global\nuser.name\0",
            "system\nnot-a-key\0",
            "local\0",
            "user.name\nReal\0",
            "user.email\nreal@x.io\0",
        );
        let identity = parse_config_list_scoped(out).resolve_effective();
        assert_eq!(identity.display_name(), Some("Real"));
        assert_eq!(identity.display_email(), Some("real@x.io"));
    }

    /// A repo-local value is *repository data*: a project can and legitimately
    /// does set `user.email` to a shared bot address, and a person who clones six
    /// repositories must not have the first one's address presented as their own
    /// machine-level identity. The `local` layer is excluded so a settings page
    /// built on this cannot write a borrowed value back into five other repos.
    #[test]
    fn resolve_user_ignores_repository_layers() {
        let layers = parse_config_list_scoped(&modern(&[
            ("global", "user.name", "Global Name"),
            ("global", "user.email", "global@example.com"),
            ("local", "user.name", "Repo Bot"),
            ("local", "user.email", "bot@repo.example"),
        ]));

        let user = layers.resolve_user();
        assert_eq!(user.display_name(), Some("Global Name"));
        assert_eq!(user.display_email(), Some("global@example.com"));
        // …while the identity that must match the command line does not.
        let effective = layers.resolve_effective();
        assert_eq!(effective.display_name(), Some("Repo Bot"));
        assert_eq!(effective.display_email(), Some("bot@repo.example"));
    }

    /// A fleet-provisioned `/etc/gitconfig` identity is the person's identity on
    /// a managed machine: there is no per-user config at all, and reporting "me:
    /// unset" there would push a user to configure an identity that already
    /// exists (and then shadow it).
    #[test]
    fn resolve_user_includes_the_system_layer() {
        let layers = parse_config_list_scoped(&modern(&[
            ("system", "user.name", "Provisioned User"),
            ("system", "user.email", "provisioned@corp.example"),
            ("local", "user.name", "Repo Bot"),
        ]));

        let user = layers.resolve_user();
        assert_eq!(user.display_name(), Some("Provisioned User"));
        assert_eq!(user.filter_needle(), Some("provisioned@corp.example"));
        assert!(user.is_complete());
    }

    /// An unattributed value still counts as the person's. Refusing it would mean
    /// a future git naming its layers differently turns every managed identity
    /// into "unset" — the failure this module exists to prevent.
    #[test]
    fn resolve_user_keeps_values_it_cannot_attribute() {
        let layers = parse_config_list_scoped(&modern(&[
            ("programdata", "user.name", "Managed Name"),
            ("programdata", "user.email", "managed@corp.example"),
        ]));

        let user = layers.resolve_user();
        assert_eq!(user.display_name(), Some("Managed Name"));
        assert_eq!(user.filter_needle(), Some("managed@corp.example"));
        assert_eq!(
            user.name.as_ref().and_then(|value| value.source),
            None,
            "the value is used but no layer is claimed for it"
        );
    }

    /// The state the identity wizard exists for: nothing configured anywhere on
    /// the machine, even though the repository itself may carry a full identity.
    #[test]
    fn resolve_user_can_be_empty_while_effective_is_complete() {
        let layers = parse_config_list_scoped(&modern(&[
            ("local", "user.name", "Repo Bot"),
            ("local", "user.email", "bot@repo.example"),
        ]));

        let user = layers.resolve_user();
        assert!(!user.is_complete());
        assert_eq!(user.filter_needle(), None);
        assert!(layers.resolve_effective().is_complete());
    }

    /// `LogFilter.user` compares the needle verbatim against the author email
    /// when it contains `@` and against the author name otherwise
    /// (`domain::logwalk`). The email is therefore the stronger key — one address
    /// covers `Ada`, `Ada L.` and `ada` spellings — so it wins whenever present.
    #[test]
    fn filter_needle_prefers_email_but_falls_back_to_name() {
        let both = parse_config_list_scoped(&modern(&[
            ("global", "user.name", "Ada Lovelace"),
            ("global", "user.email", "ada@example.com"),
        ]));
        assert_eq!(
            both.resolve_effective().filter_needle(),
            Some("ada@example.com")
        );

        let name_only =
            parse_config_list_scoped(&modern(&[("global", "user.name", "Ada Lovelace")]));
        assert_eq!(
            name_only.resolve_effective().filter_needle(),
            Some("Ada Lovelace"),
            "commits made before an email was configured stay reachable as me"
        );

        // A blank email is unset, not a needle of `""` (which would match no
        // author and make `User ▸ me` look selected while hiding every row).
        let blank_email = parse_config_list_scoped(&modern(&[
            ("global", "user.name", "Ada Lovelace"),
            ("global", "user.email", "   "),
        ]));
        assert_eq!(
            blank_email.resolve_effective().filter_needle(),
            Some("Ada Lovelace")
        );

        assert_eq!(
            IdentityLayers::default()
                .resolve_effective()
                .filter_needle(),
            None
        );
    }

    /// The layer a value is attributed to is what the settings page shows as
    /// "configured where", so it must be the layer that actually won — including
    /// across a name/email split, which git resolves per key (git-config(1)).
    #[test]
    fn resolution_keeps_the_winning_layer_per_key() {
        let layers = parse_config_list_scoped(&modern(&[
            ("global", "user.name", "Global Name"),
            ("global", "user.email", "global@example.com"),
            ("local", "user.name", "Repo Name"),
        ]));

        let effective = layers.resolve_effective();
        assert_eq!(
            effective.name.as_ref().map(|value| value.source),
            Some(Some(IdentitySource::Local))
        );
        assert_eq!(
            effective.email.as_ref().map(|value| value.source),
            Some(Some(IdentitySource::Global)),
            "the email was never overridden, so its own layer still owns it"
        );
    }

    #[test]
    fn scope_labels_round_trip() {
        for label in ["local", "global", "system", "worktree"] {
            let source = IdentitySource::from_git_label(label).expect("known label");
            assert_eq!(source.as_str(), label);
        }
        assert_eq!(IdentitySource::from_git_label("Local"), None);
        assert_eq!(IdentitySource::from_git_label(""), None);
    }
}
