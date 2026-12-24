//! Policy for the application's own update channel (DESIGN.md 4.11 「更新与集成」,
//! Q8, closed as D86).
//!
//! Distinct from [`crate::domain::update`], which is the *repository* operation
//! Update Project. This module is about updating the installed binary.
//!
//! **Nothing here touches the network and nothing installs anything.** Fetching a
//! manifest, verifying a minisign signature and running an installer are the three
//! steps where a mistake becomes remote code execution, so they belong to the
//! platform updater plugin — the component that has been audited for exactly that.
//! What lives here is the decisions that are ours alone (whether to ask, which
//! candidate is worth showing, when to stop asking) plus the compile-time checks
//! that stop a provisioned endpoint from being wrong in a way that fails silently.
//!
//! The rule this module exists to enforce (DESIGN.md 4.11 called the updater
//! 「一个未审计的远程代码通道」 while its hosting location was undecided):
//! runtime configuration may only ever *narrow* the update lane. A user, a
//! settings file or a repository can choose a check policy, a channel or silence.
//! Nothing outside the compiled build can add or redirect an endpoint, because
//! without that asymmetry writing a settings file would be equivalent to
//! publishing software.

use semver::{BuildMetadata, Version};

/// How often the app may ask the endpoint on its own initiative, in seconds.
///
/// The background check is a request the user did not ask for, so its budget is
/// set by what the hosting location can absorb, not by how often the user would
/// like to know. Gating one request per install per day makes outbound traffic
/// proportional to *installs active on a given day* rather than to launches:
/// restarts are common (updates, reboots, crashes) and a launch-scoped check
/// multiplies the endpoint's load by that factor for no extra information, since
/// releases are published on a human cadence measured in days. It is also the
/// cadence users already accept from an OS updater, so "checked today" needs no
/// explanation in the UI.
///
/// A check the user starts from the settings page bypasses this: user intent is
/// not background noise.
pub const CHECK_THROTTLE_SECS: i64 = 24 * 60 * 60;

/// Release channel, and therefore which manifest this build may read.
///
/// Which channels *exist* is a property of the build: an endpoint list is compiled
/// in per channel, so a build that was never given a beta host cannot offer one no
/// matter what the setting says — the shell reports that as part of its provision
/// status rather than sending a request to a URL that does not exist. Which channel
/// is *active* is the user's choice among those (DESIGN.md 4.11 「stable / beta
/// 通道」), and the default is [`Stable`](Self::Stable): a Git client is a daily
/// driver, and a beta that mishandles a working tree costs more than the feedback
/// it was meant to collect. What stays impossible either way is a runtime-visible
/// endpoint, so "opt into beta" can never become "point at somebody else's
/// manifest".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Channel {
    /// The release everyone gets. Never offered a pre-release.
    #[default]
    Stable,
    /// Early builds, offered only to installs shipped on this channel.
    Beta,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "stable" => Some(Self::Stable),
            "beta" => Some(Self::Beta),
            _ => None,
        }
    }
}

/// When the app may contact the update endpoint.
///
/// Three states rather than the spec's 「可关」 on/off, because a paid desktop
/// product is also sold into environments where the rule is "this machine makes
/// no outbound request unless somebody asked", and those environments still want
/// to be able to update. The only other option — turning the channel off entirely
/// — would force those users to reinstall for every patch, which is how a security
/// fix ends up not shipping.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CheckPolicy {
    /// Silent check, throttled to [`CHECK_THROTTLE_SECS`].
    #[default]
    Automatic,
    /// No request unless the user opens the update panel and clicks.
    ManualOnly,
    /// Channel off: no request on any automatic path.
    Disabled,
}

impl CheckPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::ManualOnly => "manual_only",
            Self::Disabled => "disabled",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "automatic" => Some(Self::Automatic),
            "manual_only" => Some(Self::ManualOnly),
            "disabled" => Some(Self::Disabled),
            _ => None,
        }
    }
}

/// Whether this install may update itself at all.
///
/// Split from [`CheckPolicy`] because it is not a preference. A package manager
/// owns the binary it installed, and replacing a dpkg-managed file out from under
/// the package database breaks that package (DESIGN.md 4.11). A build compiled
/// without a signing key has nothing verifiable to install either, so offering an
/// update would be offering to fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// Self-update is available through the platform updater.
    InApp,
    /// A package manager owns this binary; tell the user to use it.
    SystemPackage,
    /// No in-app path exists on this platform. Windows self-update supports only
    /// the installer bundles, so a portable build lands here.
    PlatformUnsupported,
    /// Compiled without a signing key or endpoint, so the updater plugin was
    /// never registered. The honest state of every development build.
    NotProvisioned,
}

impl Delivery {
    /// Why self-update is unavailable, or `None` when it is. Kept in the domain
    /// so the settings page and the startup banner cannot each invent their own
    /// wording for the same fact.
    pub fn unavailable_reason(self) -> Option<&'static str> {
        match self {
            Self::InApp => None,
            Self::SystemPackage => Some("system_package"),
            Self::PlatformUnsupported => Some("platform_unsupported"),
            Self::NotProvisioned => Some("not_provisioned"),
        }
    }
}

/// Why an automatic check is not happening right now — carried as data so the
/// settings page can explain itself instead of showing a spinner that never ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// [`CheckPolicy::Disabled`]: the user asked for no contact at all, so even a
    /// press is refused.
    PolicyDisabled,
    /// [`CheckPolicy::ManualOnly`] with no user request in flight — the settings
    /// page says this in the same words the setting uses.
    ManualOnly,
    /// The delivery mode cannot install an update, so nothing is asked. Kept apart
    /// from [`Hold::PolicyDisabled`] because the fix is not in the settings page:
    /// the user is on a package-managed or unsigned install.
    DeliveryUnavailable,
    /// The last attempt is too recent; carries the seconds still to wait.
    Throttled { remaining_secs: i64 },
}

/// Who asked the question the gate is answering.
///
/// Not a detail: the two policies this distinguishes are promises in opposite
/// directions. [`CheckPolicy::ManualOnly`] is a promise about *our* initiative —
/// "do not contact the update server because you decided to" — so a press of the
/// panel's button satisfies it rather than violating it; a gate that treated a
/// press as automatic turned that setting into a button that answers 「仅手动」 and
/// does nothing. [`CheckPolicy::Disabled`] is a promise in the other direction —
/// "never contact the server" — so a press must not bypass it either: a privacy
/// choice that a stray click can undo is not a choice. Keeping both rules here,
/// next to each other, is the point; a shell that inferred them would get one of
/// them wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Initiated {
    /// A startup or scheduled path, on the application's own initiative.
    Automatic,
    /// The user pressed 「检查更新」.
    User,
}

/// The question the startup path asks, and the only entry point for it.
///
/// `last_attempt` is when the previous check *started*, not when one last
/// succeeded. Measuring success instead would turn a network outage or a
/// misconfigured endpoint into a request on every launch — a self-inflicted
/// denial of service against our own infrastructure, invisible because each
/// individual request looks reasonable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckGate {
    pub policy: CheckPolicy,
    pub delivery: Delivery,
    pub now: i64,
    pub last_attempt: Option<i64>,
    /// Whether the ask is ours or the user's, see [`Initiated`].
    pub initiated: Initiated,
}

/// Outcome of [`CheckGate::decide`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    /// Ask the endpoint now.
    Check,
    /// Do not ask, for this recorded reason.
    Held(Hold),
}

impl CheckGate {
    pub fn decide(self) -> Permission {
        // A build that cannot install anything must not ask whether there is
        // something to install: the answer would be a button that cannot work.
        // Reported apart from a disabled policy because the two need different
        // sentences — one is "you turned this off", the other is "this install
        // cannot be updated by the app", and blaming the user's setting for the
        // second is the kind of wrong explanation that sends people hunting
        // through the settings page for a switch that is already correct.
        if self.delivery != Delivery::InApp {
            return Permission::Held(Hold::DeliveryUnavailable);
        }
        match self.policy {
            CheckPolicy::Disabled => Permission::Held(Hold::PolicyDisabled),
            CheckPolicy::ManualOnly => match self.initiated {
                Initiated::Automatic => Permission::Held(Hold::ManualOnly),
                Initiated::User => Permission::Check,
            },
            CheckPolicy::Automatic => match self.last_attempt {
                None => Permission::Check,
                Some(attempt) => {
                    // A clock that went backwards (NTP correction, a user fixing a
                    // wrong date) must neither wedge the channel forever nor spin
                    // the loop: a future stamp is treated as "just checked".
                    let elapsed = self.now.saturating_sub(attempt);
                    let remaining = if elapsed < 0 {
                        CHECK_THROTTLE_SECS
                    } else if elapsed >= CHECK_THROTTLE_SECS {
                        return Permission::Check;
                    } else {
                        CHECK_THROTTLE_SECS - elapsed
                    };
                    // A press bypasses the wait but not the stamp: the attempt is
                    // still recorded by the caller, so the next startup is held
                    // again. Making a click reset the interval would let a curious
                    // user convert the daily check into a per-click check while
                    // looking like they were being careful. Same rule for a skewed
                    // clock, or a machine with a wrong date would ship a dead button
                    // until its owner noticed the calendar.
                    if self.initiated == Initiated::User {
                        return Permission::Check;
                    }
                    Permission::Held(Hold::Throttled {
                        remaining_secs: remaining,
                    })
                }
            },
        }
    }
}

/// A published release, reduced to what a decision depends on.
///
/// Deliberately not a mirror of the wire manifest: the plugin parses and verifies
/// that document, and re-declaring its fields here would create a second contract
/// to keep in step. A download URL and a signature never reach this type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// Version as published, e.g. `1.4.0` or `1.5.0-beta.2`.
    pub version: String,
    /// Whether this is pre-release quality. Derived from the version string and
    /// never trusted as a separate manifest flag: a document reading
    /// `1.5.0-beta.1` while claiming "not a prerelease" would otherwise let a beta
    /// reach stable users by editing one boolean.
    pub is_prerelease: bool,
}

impl Candidate {
    pub fn parse(version: &str) -> Option<Self> {
        let parsed = Version::parse(version.trim()).ok()?;
        Some(Self {
            version: version.trim().to_string(),
            is_prerelease: !parsed.pre.is_empty(),
        })
    }
}

/// Reason a published candidate is not being offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Suppressed {
    /// The version string is unparseable. Reported rather than swallowed: a
    /// version we cannot read is a release we cannot reason about.
    Unparsable,
    /// Not newer than what is running.
    NotNewer,
    /// A pre-release reaching the stable channel.
    PrereleaseOnStable,
    /// The user dismissed exactly this version.
    Skipped,
}

/// Should a candidate be shown to this user?
///
/// `skipped` is matched by equality with the dismissed version rather than by
/// "anything not newer", because a user who dismissed `1.3.0` must still hear
/// about `1.2.4` — patch releases on a prior line are exactly where a security fix
/// tends to land, and suppressing by recency would hide it behind an unrelated
/// dismissal.
pub fn offer(
    channel: Channel,
    current: &str,
    candidate: &Candidate,
    skipped: Option<&str>,
) -> Result<(), Suppressed> {
    let current_version = Version::parse(current.trim()).map_err(|_| Suppressed::Unparsable)?;
    let candidate_version =
        Version::parse(candidate.version.trim()).map_err(|_| Suppressed::Unparsable)?;

    if channel == Channel::Stable && !candidate_version.pre.is_empty() {
        return Err(Suppressed::PrereleaseOnStable);
    }
    // `semver` orders a pre-release below its release, which is the property that
    // keeps a beta from ever replacing the stable build it was cut from.
    if candidate_version <= current_version {
        return Err(Suppressed::NotNewer);
    }
    if skipped == Some(candidate.version.as_str()) {
        return Err(Suppressed::Skipped);
    }
    Ok(())
}

/// Why a compiled-in update endpoint is unusable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EndpointError {
    /// HTTPS only: an update endpoint is a code-delivery endpoint, so on a
    /// plaintext one the signature would be the only thing between a network
    /// attacker and the installer. The platform plugin offers an opt-out for
    /// insecure transports and this build does not use it.
    NotHttps,
    /// No host at all (`https://`).
    MissingHost,
    /// A `{{placeholder}}` this build does not substitute. The plugin expands a
    /// fixed set, so an unknown name is sent literally and the endpoint answers
    /// 404 forever — a provisioning bug with no symptom at startup.
    UnknownPlaceholder { name: String },
    /// A `{single-brace}` template: the substitution syntax is double-braced, and
    /// a single-braced name is shipped to the endpoint verbatim.
    SingleBracePlaceholder { name: String },
    /// A `{` with no closing brace, e.g. a dropped `}}` at the end of the
    /// template. Reported separately from `UnknownPlaceholder` because the name
    /// here may be perfectly valid — calling `{{arch` an unknown placeholder
    /// would send the release engineer looking for a typo instead of a bracket.
    UnterminatedPlaceholder { name: String },
}

/// Placeholders the updater plugin expands inside an endpoint template.
const KNOWN_PLACEHOLDERS: [&str; 4] = ["target", "arch", "current_version", "bundle_type"];

/// Validate one compiled-in endpoint.
///
/// Called from a unit test over the real constant list rather than at startup:
/// these strings are build inputs, so a mistake should fail the build instead of
/// silently degrading a user's install.
pub fn validate_endpoint(url: &str) -> Result<(), EndpointError> {
    let rest = url
        .strip_prefix("https://")
        .ok_or(EndpointError::NotHttps)?;
    let host_len = rest
        .find('/')
        .map(|slash| &rest[..slash])
        .unwrap_or(rest)
        .len();
    if host_len == 0 {
        return Err(EndpointError::MissingHost);
    }
    // One left-to-right walk, because a brace-pair scan that stops at the first
    // `{{` would wave through a later `{arch}` in the same template.
    //
    // The walk advances by `char_indices`, never by byte offsets: an idn host or a
    // percent-encoded path puts multi-byte UTF-8 in front of the placeholder, and
    // slicing at `open + 2` would land inside a codepoint and panic in a release
    // build. Braces themselves are always one byte, so the check stays exact.
    let mut remaining = url;
    let mut consumed = 0usize;
    while let Some((rel, _)) = remaining.char_indices().find(|(_, ch)| *ch == '{') {
        let open = consumed + rel;
        let doubled = url[open..].starts_with("{{");
        let (close_token, open_len) = if doubled { ("}}", 2) } else { ("}", 1) };
        let after_open = &url[open + open_len..];
        let name = match after_open.find(close_token) {
            Some(end) => &after_open[..end],
            // No closing brace: the template is malformed. For `{{` say so
            // directly; for `{` the literal still reaches the endpoint, which is
            // the single-brace failure the release engineer has to fix anyway.
            None => {
                return Err(if doubled {
                    EndpointError::UnterminatedPlaceholder {
                        name: after_open.to_string(),
                    }
                } else {
                    EndpointError::SingleBracePlaceholder {
                        name: after_open.to_string(),
                    }
                });
            }
        };
        if !doubled {
            return Err(EndpointError::SingleBracePlaceholder {
                name: name.to_string(),
            });
        }
        if !KNOWN_PLACEHOLDERS.contains(&name) {
            return Err(EndpointError::UnknownPlaceholder {
                name: name.to_string(),
            });
        }
        consumed = open + open_len + name.len() + close_token.len();
        remaining = &url[consumed..];
    }
    Ok(())
}

/// The target triple the updater plugin expects, from the compile host.
///
/// Mirrors the plugin's own naming (`windows-x86_64`, `linux-x86_64`,
/// `darwin-aarch64`) so the endpoint template the release engineer writes and the
/// request this build sends cannot drift apart at runtime — a mismatch there is a
/// 404 that looks like "you are up to date".
pub fn updater_target() -> &'static str {
    updater_target_for(std::env::consts::OS, std::env::consts::ARCH)
}

/// The pure half of [`updater_target`], so the whole shipped matrix can be
/// asserted from one host instead of only the one triple this test happens to
/// run on.
fn updater_target_for(os: &str, arch: &str) -> &'static str {
    match (os, arch) {
        ("windows", "x86_64") => "windows-x86_64",
        ("windows", "aarch64") => "windows-aarch64",
        ("linux", "x86_64") => "linux-x86_64",
        ("linux", "aarch64") => "linux-aarch64",
        ("macos", "x86_64") => "darwin-x86_64",
        ("macos", "aarch64") => "darwin-aarch64",
        _ => "unsupported",
    }
}

/// Strip build metadata (`+build.7`) so versions can be compared and dismissed.
///
/// Semver ignores build metadata when ordering, so keeping it in the
/// "already dismissed this version" key would let a republish of the same version
/// under a new build tag re-offer an update the user already declined. The
/// pre-release tag is kept: it is ordering-significant.
pub fn normalize_version(raw: &str) -> Option<String> {
    let mut parsed = Version::parse(raw.trim()).ok()?;
    parsed.build = BuildMetadata::EMPTY;
    Some(parsed.to_string())
}

/// True when `candidate` is a strict upgrade over `current`, ignoring build
/// metadata on both sides. The update panel needs this to say "up to date"
/// without re-deriving the ordering rule.
pub fn is_upgrade(current: &str, candidate: &str) -> bool {
    let Ok(current) = Version::parse(current.trim()) else {
        return false;
    };
    let Ok(mut candidate) = Version::parse(candidate.trim()) else {
        return false;
    };
    candidate.build = BuildMetadata::EMPTY;
    candidate > current
}

/// Whether a channel may show this version. Kept beside [`offer`] so the two
/// cannot disagree about what "stable" means.
pub fn channel_accepts(channel: Channel, version: &str) -> bool {
    match Version::parse(version.trim()) {
        Ok(parsed) => channel == Channel::Beta || parsed.pre.is_empty(),
        Err(_) => false,
    }
}

/// Stage of a download-and-install, for the progress surface. Modelled here
/// rather than reused from the plugin so the UI's progress contract is ours and
/// survives a vendor update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadStage {
    /// Bytes requested; `total` is unknown when the endpoint omits a length.
    Started { total: Option<u64> },
    /// `downloaded` bytes have arrived in total, out of `total` when the endpoint
    /// announced a length.
    ///
    /// A running total rather than the size of the chunk that just landed: the
    /// transport reports per-chunk lengths, and a progress surface that has to sum
    /// them itself would re-implement — and be free to mis-implement — the one
    /// number the user is watching. Carrying `total` on every step is the same
    /// decision: a UI that renders whichever event arrived last needs both numbers
    /// in it, and a percentage is otherwise reconstructible only from an earlier
    /// event that may already have been dropped.
    Progress { downloaded: u64, total: Option<u64> },
    /// All bytes received and verified; not yet applied.
    Finished,
    /// Applying the update. From here the process may exit, so the UI must have
    /// already explained what happens next.
    Installing,
    /// The lane failed. `retryable` is true for transport failures and false for
    /// verification failures, where trying again is guaranteed to fail again.
    Failed { retryable: bool },
}

/// A release is only worth interrupting somebody for. `offer` answers "may we
/// show it"; this answers "should we raise it unprompted", which additionally
/// excludes the case where the user is mid-download of that same version.
pub fn should_notify(
    channel: Channel,
    current: &str,
    candidate: &Candidate,
    skipped: Option<&str>,
    already_downloading: Option<&str>,
) -> bool {
    if already_downloading == Some(candidate.version.as_str()) {
        return false;
    }
    offer(channel, current, candidate, skipped).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = CHECK_THROTTLE_SECS;
    const NOW: i64 = 1_800_000_000;

    fn gate(policy: CheckPolicy, delivery: Delivery, last: Option<i64>) -> CheckGate {
        CheckGate {
            policy,
            delivery,
            now: NOW,
            last_attempt: last,
            initiated: Initiated::Automatic,
        }
    }

    /// The same gate as [`gate`] but answering a press of the panel's button.
    fn pressed(policy: CheckPolicy, delivery: Delivery, last: Option<i64>) -> CheckGate {
        CheckGate {
            initiated: Initiated::User,
            ..gate(policy, delivery, last)
        }
    }

    #[test]
    fn first_launch_checks() {
        assert_eq!(
            gate(CheckPolicy::Automatic, Delivery::InApp, None).decide(),
            Permission::Check
        );
    }

    #[test]
    fn throttled_until_the_interval_elapses() {
        // One second short of the interval is still held, with the remaining time
        // reported so the settings page can say when it will try again.
        assert_eq!(
            gate(
                CheckPolicy::Automatic,
                Delivery::InApp,
                Some(NOW - (DAY - 1))
            )
            .decide(),
            Permission::Held(Hold::Throttled { remaining_secs: 1 })
        );
        assert_eq!(
            gate(CheckPolicy::Automatic, Delivery::InApp, Some(NOW - DAY)).decide(),
            Permission::Check,
            "exactly one interval old is due again"
        );
        assert_eq!(
            gate(CheckPolicy::Automatic, Delivery::InApp, Some(NOW - 60)).decide(),
            Permission::Held(Hold::Throttled {
                remaining_secs: DAY - 60
            })
        );
    }

    #[test]
    fn clock_skew_forward_does_not_wedge_the_channel() {
        // The last attempt is stamped in the future: held for one full interval,
        // rather than checked every launch (a loop) or never checked again.
        assert_eq!(
            gate(CheckPolicy::Automatic, Delivery::InApp, Some(NOW + 999)).decide(),
            Permission::Held(Hold::Throttled {
                remaining_secs: DAY
            })
        );
    }

    #[test]
    fn a_build_that_cannot_install_never_checks() {
        for delivery in [
            Delivery::SystemPackage,
            Delivery::PlatformUnsupported,
            Delivery::NotProvisioned,
        ] {
            // Even a press: a button that reaches the network and then has nowhere
            // to put the answer is worse than no button, which is why this refusal
            // is not bypassable the way the throttle is.
            assert_eq!(
                gate(CheckPolicy::Automatic, delivery, None).decide(),
                Permission::Held(Hold::DeliveryUnavailable),
                "{delivery:?} must not reach the network"
            );
            assert_eq!(
                pressed(CheckPolicy::Automatic, delivery, None).decide(),
                Permission::Held(Hold::DeliveryUnavailable),
                "{delivery:?} must not reach the network on a press either"
            );
            assert!(delivery.unavailable_reason().is_some());
        }
        assert!(Delivery::InApp.unavailable_reason().is_none());
    }

    #[test]
    fn policy_distinguishes_off_from_manual() {
        assert_eq!(
            gate(CheckPolicy::Disabled, Delivery::InApp, None).decide(),
            Permission::Held(Hold::PolicyDisabled)
        );
        assert_eq!(
            gate(CheckPolicy::ManualOnly, Delivery::InApp, None).decide(),
            Permission::Held(Hold::ManualOnly)
        );
    }

    #[test]
    fn a_press_satisfies_manual_only_but_never_overrides_disabled() {
        // 「仅手动」 means "don't ask on your own", so the panel's button is exactly
        // what the setting allows. Returning ManualOnly here would leave a
        // permanently dead button next to a setting the user set correctly.
        assert_eq!(
            pressed(CheckPolicy::ManualOnly, Delivery::InApp, None).decide(),
            Permission::Check
        );
        // 「关闭」 means "never ask", including for a click: a privacy choice that a
        // stray press undoes is not a choice.
        for last in [None, Some(NOW), Some(NOW - DAY)] {
            assert_eq!(
                pressed(CheckPolicy::Disabled, Delivery::InApp, last).decide(),
                Permission::Held(Hold::PolicyDisabled)
            );
        }
    }

    #[test]
    fn a_press_bypasses_the_throttle_without_resetting_it() {
        // Two clicks in a minute: the second is still allowed, but the interval the
        // *startup* path must wait is unchanged, so the daily budget stays daily.
        let held = gate(CheckPolicy::Automatic, Delivery::InApp, Some(NOW - 60)).decide();
        assert_eq!(
            held,
            Permission::Held(Hold::Throttled {
                remaining_secs: DAY - 60
            })
        );
        assert_eq!(
            pressed(CheckPolicy::Automatic, Delivery::InApp, Some(NOW - 60)).decide(),
            Permission::Check
        );
        assert_eq!(
            pressed(CheckPolicy::Automatic, Delivery::InApp, Some(NOW + 999)).decide(),
            Permission::Check,
            "a clock that stepped forward must not disable the button either"
        );
    }

    #[test]
    fn stable_channel_never_offers_a_prerelease() {
        let cand = Candidate::parse("1.5.0-beta.2").expect("parses");
        assert_eq!(
            offer(Channel::Stable, "1.4.0", &cand, None),
            Err(Suppressed::PrereleaseOnStable)
        );
        assert!(offer(Channel::Beta, "1.4.0", &cand, None).is_ok());
    }

    #[test]
    fn prerelease_is_never_an_upgrade_over_its_release() {
        let cand = Candidate::parse("1.5.0-beta.2").expect("parses");
        assert_eq!(
            offer(Channel::Beta, "1.5.0", &cand, None),
            Err(Suppressed::NotNewer),
            "a beta must not replace the stable build it was cut from"
        );
    }

    #[test]
    fn equal_and_older_versions_are_not_offered() {
        assert_eq!(
            offer(
                Channel::Stable,
                "1.4.0",
                &Candidate::parse("1.4.0").expect("p"),
                None
            ),
            Err(Suppressed::NotNewer)
        );
        assert_eq!(
            offer(
                Channel::Stable,
                "1.4.0",
                &Candidate::parse("1.3.9").expect("p"),
                None
            ),
            Err(Suppressed::NotNewer)
        );
    }

    #[test]
    fn skipping_one_version_does_not_hide_a_security_patch() {
        let patch = Candidate::parse("1.2.4").expect("parses");
        assert!(
            offer(Channel::Stable, "1.2.0", &patch, Some("1.3.0")).is_ok(),
            "dismissing 1.3.0 must not suppress the 1.2.x line"
        );
        assert_eq!(
            offer(Channel::Stable, "1.2.0", &patch, Some("1.2.4")),
            Err(Suppressed::Skipped)
        );
    }

    #[test]
    fn unparsable_versions_are_reported_not_ignored() {
        let junk = Candidate {
            version: "nightly".into(),
            is_prerelease: false,
        };
        assert_eq!(
            offer(Channel::Stable, "1.4.0", &junk, None),
            Err(Suppressed::Unparsable)
        );
        assert_eq!(
            offer(
                Channel::Stable,
                "not-a-version",
                &Candidate::parse("1.4.1").expect("p"),
                None
            ),
            Err(Suppressed::Unparsable)
        );
    }

    #[test]
    fn endpoint_must_be_https_and_have_a_host() {
        assert_eq!(
            validate_endpoint("http://updates.example.invalid/latest.json"),
            Err(EndpointError::NotHttps)
        );
        assert_eq!(
            validate_endpoint("https://"),
            Err(EndpointError::MissingHost)
        );
        assert!(validate_endpoint("https://updates.example.invalid/latest.json").is_ok());
    }

    #[test]
    fn endpoint_placeholders_are_checked_by_name() {
        assert!(validate_endpoint(
            "https://u.example.invalid/{{target}}/{{arch}}/{{current_version}}/latest.json"
        )
        .is_ok());
        assert_eq!(
            validate_endpoint("https://u.example.invalid/{{curent_version}}/latest.json"),
            Err(EndpointError::UnknownPlaceholder {
                name: "curent_version".into()
            }),
            "a typo'd placeholder 404s forever and must fail the build"
        );
        // Two placeholders, the second wrong: both must be visited.
        assert_eq!(
            validate_endpoint("https://u.example.invalid/{{arch}}/{{bogus}}"),
            Err(EndpointError::UnknownPlaceholder {
                name: "bogus".into()
            })
        );
        assert_eq!(
            validate_endpoint("https://u.example.invalid/{{arch"),
            Err(EndpointError::UnterminatedPlaceholder {
                name: "arch".into()
            }),
            "a dropped closing brace is a bracket bug, not a typo'd name"
        );
        // The substitution syntax is double-braced; a single brace ships literally.
        assert_eq!(
            validate_endpoint("https://u.example.invalid/{arch}/latest.json"),
            Err(EndpointError::SingleBracePlaceholder {
                name: "arch".into()
            })
        );
        // The regression this walk replaced: the first placeholder is valid, so a
        // scan that stopped at the first `{{` accepted the broken one after it.
        assert_eq!(
            validate_endpoint("https://u.example.invalid/{{target}}/{arch}/latest.json"),
            Err(EndpointError::SingleBracePlaceholder {
                name: "arch".into()
            })
        );
        // A multi-byte codepoint before the placeholder must not shift the scan
        // (idn host and percent-free path both put non-ASCII bytes ahead of it).
        assert_eq!(
            validate_endpoint("https://xn--80ak6aa92e.example.invalid/{{target}}/latest.json"),
            Ok(())
        );
        assert_eq!(
            validate_endpoint("https://u.example.invalid/更新/{{target}}.json"),
            Ok(())
        );
        assert_eq!(
            validate_endpoint("https://u.example.invalid/更新/{arch}.json"),
            Err(EndpointError::SingleBracePlaceholder {
                name: "arch".into()
            })
        );
        // A template with no placeholder at all is valid: a pinned channel URL is
        // exactly that, and the same list is validated for both shapes.
        assert_eq!(
            validate_endpoint("https://u.example.invalid/latest.json"),
            Ok(())
        );
    }

    #[test]
    fn build_metadata_is_stripped_but_prerelease_kept() {
        assert_eq!(normalize_version("1.4.0+build.7").as_deref(), Some("1.4.0"));
        assert_eq!(
            normalize_version(" 1.5.0-beta.2+x ").as_deref(),
            Some("1.5.0-beta.2")
        );
        assert_eq!(normalize_version("1.4"), None);
    }

    #[test]
    fn republishing_under_a_new_build_tag_stays_dismissed() {
        let key = normalize_version("1.4.0").expect("key");
        let republished = normalize_version("1.4.0+build.9").expect("republished");
        assert_eq!(key, republished);
        assert!(!is_upgrade("1.4.0+build.7", "1.4.0+build.9"));
    }

    #[test]
    fn upgrade_comparison_handles_prerelease_and_junk() {
        assert!(is_upgrade("1.4.0", "1.4.1"));
        assert!(is_upgrade("1.4.0", "1.5.0-beta.1"));
        assert!(!is_upgrade("1.4.0", "1.4.0"));
        assert!(!is_upgrade("1.4.0", ""));
        assert!(!is_upgrade("", "1.4.0"));
    }

    #[test]
    fn channel_acceptance_agrees_with_the_offer_rule() {
        assert!(!channel_accepts(Channel::Stable, "1.5.0-beta.1"));
        assert!(channel_accepts(Channel::Beta, "1.5.0-beta.1"));
        assert!(channel_accepts(Channel::Stable, "1.5.0"));
        assert!(!channel_accepts(Channel::Beta, "nope"));
    }

    #[test]
    fn channel_and_policy_round_trip_through_storage_strings() {
        for channel in [Channel::Stable, Channel::Beta] {
            assert_eq!(Channel::parse(channel.as_str()), Some(channel));
        }
        for policy in [
            CheckPolicy::Automatic,
            CheckPolicy::ManualOnly,
            CheckPolicy::Disabled,
        ] {
            assert_eq!(CheckPolicy::parse(policy.as_str()), Some(policy));
        }
        assert_eq!(Channel::parse("nightly"), None);
        assert_eq!(CheckPolicy::parse("auto"), None);
        assert_eq!(Channel::default(), Channel::Stable);
        assert_eq!(CheckPolicy::default(), CheckPolicy::Automatic);
    }

    #[test]
    fn candidate_parse_trims_and_derives_prerelease_from_the_string() {
        let cand = Candidate::parse(" 1.5.0-rc.1 ").expect("parses");
        assert_eq!(cand.version, "1.5.0-rc.1");
        assert!(cand.is_prerelease);
        assert!(Candidate::parse("1.5").is_none());
    }

    #[test]
    fn a_version_already_downloading_is_not_announced_again() {
        let cand = Candidate::parse("1.4.1").expect("parses");
        assert!(should_notify(Channel::Stable, "1.4.0", &cand, None, None));
        assert!(!should_notify(
            Channel::Stable,
            "1.4.0",
            &cand,
            None,
            Some("1.4.1")
        ));
        assert!(!should_notify(
            Channel::Stable,
            "1.4.0",
            &cand,
            Some("1.4.1"),
            None
        ));
    }

    #[test]
    fn target_triple_names_the_platform_we_ship() {
        // Only the host triple is asserted: the constant must be one of the names
        // the endpoint's platform map is allowed to use.
        let target = updater_target();
        assert!(
            [
                "windows-x86_64",
                "windows-aarch64",
                "linux-x86_64",
                "linux-aarch64",
                "darwin-x86_64",
                "darwin-aarch64",
                "unsupported"
            ]
            .contains(&target),
            "unknown updater target {target}"
        );
    }

    #[test]
    fn target_matrix_covers_every_shipped_installer_platform() {
        // Reading the matrix through the pure half keeps windows-aarch64 from
        // being a branch only a Windows ARM runner could ever reach.
        assert_eq!(updater_target_for("windows", "x86_64"), "windows-x86_64");
        assert_eq!(updater_target_for("windows", "aarch64"), "windows-aarch64");
        assert_eq!(updater_target_for("linux", "x86_64"), "linux-x86_64");
        assert_eq!(updater_target_for("linux", "aarch64"), "linux-aarch64");
        assert_eq!(updater_target_for("macos", "x86_64"), "darwin-x86_64");
        assert_eq!(updater_target_for("macos", "aarch64"), "darwin-aarch64");
        assert_eq!(updater_target_for("freebsd", "x86_64"), "unsupported");
    }
}
