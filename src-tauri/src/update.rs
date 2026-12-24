//! Provisioning and delivery of the application's own updates
//! (DESIGN.md 4.11 「更新与集成」, Q8 closed as D86).
//!
//! Split from `git_core::domain::appupdate` the same way the rest of this crate is
//! split: the domain module answers *may we* and never touches the network, this
//! module owns the one thing that does — the platform updater plugin — plus the
//! machine-local bookkeeping the policy needs to remember what it already asked.
//!
//! ## What makes this lane safe enough to ship
//!
//! DESIGN.md 4.11 refused to wire the updater while its manifest host was
//! undecided, because an updater is a remote code channel. That gate is closed
//! *structurally* here rather than by a promise:
//!
//! 1. **The plugin is registered only when this build was provisioned.** A
//!    provisioned build is one whose resolved Tauri config carries
//!    `plugins.updater.pubkey` — which `tauri.conf.json` does not contain, and
//!    which the release pipeline injects (DESIGN.md 4.11 CI, Q8). [`Lane::startup`]
//!    runs inside `setup` and adds the plugin *only* for such a build, so a
//!    development binary has no plugin, no plugin IPC surface and no code path
//!    that reaches the network for an update. Registration is deliberately at
//!    runtime rather than a `.plugin()` call on the builder: listing
//!    `plugins.updater` in `tauri.conf.json` unconditionally would let the plugin
//!    deserialize that config itself, and its own deserializer rejects a
//!    non-HTTPS endpoint in a release build — a provisioning typo would then abort
//!    startup instead of being reported here as
//!    [`Delivery::NotProvisioned`](git_core::domain::appupdate::Delivery::NotProvisioned).
//!    Because the plugin's `updater_builder()` reads plugin state it only has
//!    when registered, every call site goes through [`Lane::registered`], and the
//!    state is reported as unavailable rather than faked as "up to date".
//! 2. **Endpoints are never runtime data.** No setting, repository, CLI argument
//!    or file this program reads can add or redirect an endpoint; the resolved
//!    config — the JSON embedded in this binary by `tauri::generate_context!`,
//!    which is also the block the plugin itself deserializes — is the only source.
//!    [`parse_endpoints`] re-parses that same list rather than a second constant,
//!    so "is it provisioned?" and "what does it contact?" cannot disagree. That is
//!    why `settings.rs` can expose a check policy and a channel at all: those
//!    choices only ever *narrow* the lane.
//! 3. **HTTPS is asserted, not assumed.** The plugin rejects a plain-HTTP
//!    endpoint unless `dangerousInsecureTransportProtocol` is set, and we never set
//!    it. On top of that, [`provision::from_config`] refuses a config whose
//!    endpoint list contains a non-HTTPS URL or an unknown `{{placeholder}}` —
//!    both are release-engineering mistakes that would otherwise surface as a
//!    silent "up to date" forever.
//!
//! ## Two facts DESIGN.md 4.11 states that the plugin cannot honour
//!
//! Both are corrected here rather than silently implemented differently, because a
//! release note that promises more than the code does is worse than a narrower
//! promise:
//!
//! - DESIGN.md 4.11 「AppImage / 便携包使用内置 updater」. On Windows the plugin can only apply
//!   an MSI/NSIS payload, so a portable `.exe` has no install step to re-run and
//!   lands in [`Delivery::PlatformUnsupported`](git_core::domain::appupdate::Delivery::PlatformUnsupported).
//!   A portable build therefore shows "download the new version" instead of a button
//!   that fails after a 100 MB transfer.
//! - DESIGN.md 4.11 「下载完成后提示重启，不强制」. The *prompt* is ours and is not forced; the
//!   process exit is the plugin's and is. See 「Why download and apply are two
//!   commands」 for the half that is honoured and the half that cannot be.
//!
//!
//! ## Why download and apply are two commands
//!
//! DESIGN.md 4.11 asks for 「下载完成后提示重启，不强制」. The plugin's one-shot
//! `download_and_install` cannot express that: it installs the moment the bytes
//! arrive. So this module calls `download` — which already verifies the minisign
//! signature before it returns — parks the verified bytes, and only hands them to
//! `install` when the user presses 「安装并重启」. What cannot be honest is the
//! process itself: on Windows the plugin writes the installer to a temp file,
//! spawns it and calls `std::process::exit(0)`, so an accepted install always ends
//! this process. `restart_after_install(false)` keeps the *installer* from
//! relaunching us, which is what makes "the app closed, start it again" the
//! accurate sentence the panel shows instead of a fake "restart later".
//!
//! ## Why the odometer lives in the cache directory
//!
//! The last check attempt is machine-local runtime state, not a preference, so it
//! is stored beside the other caches rather than in `settings.json`: exporting
//! settings to a colleague must not export "you already checked today", and
//! importing one must not silently suppress the first update check on a new
//! machine. It is also the reason the throttle keys off an *attempt* rather than a
//! success — see [`git_core::domain::appupdate::CheckGate`].

use git_core::api::advanced::OkDto;
use git_core::api::ApiError;
use git_core::domain::appupdate::{self, Candidate, Channel, Delivery, DownloadStage};
use git_core::settings::{SoftwareUpdateChannel, SoftwareUpdateSettings};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

/// Key of this plugin's block inside the resolved Tauri config
/// (`plugins.updater`). Same string the plugin itself deserializes from, so the
/// provisioning probe cannot drift from the component it is probing.
const PLUGIN_CONFIG_KEY: &str = "updater";

/// Cache-file name holding the update odometer.
const ODOMETER_FILE: &str = "update-state.json";

/// Current shape of the odometer document.
///
/// Versioned like `settings.json` because this file survives app updates and a
/// future field must not be misread as a zero: a bogus `lastAttempt = 0` would
/// make every launch look overdue, and a bogus future stamp would silence the
/// channel for a day.
const ODOMETER_SCHEMA_VERSION: u32 = 1;

/// Seconds since the Unix epoch, saturating at zero.
///
/// `SystemTime` is not monotonic and can step backwards (NTP, a corrected clock);
/// [`appupdate::CheckGate`] handles a negative elapsed interval on purpose, so the
/// only thing this function has to guarantee is not to panic on a pre-epoch clock.
fn now_epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|delta| delta.as_secs() as i64)
        .unwrap_or_default()
}

/// How this build was provisioned for self-update, read from the *resolved* config.
pub mod provision {
    use super::*;

    /// A provisioned update lane: a verification key plus at least one endpoint.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Provisioned {
        /// The minisign public key, exactly as configured. The plugin verifies
        /// every artifact against it; this program never parses or ships one.
        pub pubkey: String,
        /// Endpoint templates from `plugins.updater.endpoints`, kept verbatim so
        /// the plugin expands its own placeholders.
        pub endpoints: Vec<String>,
    }

    /// Outcome of reading the update lane out of the app config.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Read {
        /// Fully provisioned and every endpoint passed
        /// [`appupdate::validate_endpoint`].
        Ready(Provisioned),
        /// No `plugins.updater.pubkey`: this binary was built without a signing
        /// key, which is the honest state of every development build.
        MissingPubkey,
        /// A key is configured but no endpoint is, so there is nothing to ask.
        /// Reported apart from [`Read::MissingPubkey`] because the fix is
        /// different: one is "this build is unsigned", the other is "this build is
        /// signed but deaf", and only the second is a config mistake.
        MissingEndpoints,
        /// The config is present but a value is unusable, with the offending
        /// endpoint and the reason. A provisioning mistake is surfaced rather than
        /// downgraded to "no update available", because the failure mode of a bad
        /// endpoint is indistinguishable from an up-to-date install.
        Invalid { endpoint: String, reason: String },
    }

    impl Read {
        /// Whether the updater plugin should be registered.
        pub fn is_ready(&self) -> bool {
            matches!(self, Self::Ready(_))
        }

        /// A one-line description for the log and the settings panel. Deliberately
        /// excludes the key itself: it is public, but pasting a 40-character blob
        /// into a support log helps nobody and trains the habit of pasting config
        /// dumps that *do* carry secrets.
        pub fn describe(&self) -> String {
            match self {
                Self::Ready(p) => format!(
                    "{} endpoint(s) for target {}",
                    p.endpoints.len(),
                    appupdate::updater_target()
                ),
                Self::MissingPubkey => "no signing key compiled in".to_string(),
                Self::MissingEndpoints => "signing key configured but no endpoint".to_string(),
                Self::Invalid { endpoint, reason } => {
                    format!("invalid endpoint {endpoint}: {reason}")
                }
            }
        }
    }

    /// Read `plugins.updater` out of the resolved application config.
    ///
    /// Reading the resolved config instead of a second Rust constant is the point:
    /// `tauri.conf.json` is what `createUpdaterArtifacts` and the release pipeline
    /// actually write, so a key that is present in the binary is a key the plugin
    /// will also use. A parallel constant would let "is it provisioned?" and "what
    /// does it verify against?" disagree — the exact pair of questions where being
    /// wrong means installing something unverified.
    pub fn from_config(config: &tauri::utils::config::Config) -> Read {
        let Some(value) = config.plugins.0.get(PLUGIN_CONFIG_KEY) else {
            return Read::MissingPubkey;
        };
        let pubkey = value
            .get("pubkey")
            .and_then(|key| key.as_str())
            .map(str::trim)
            .unwrap_or_default();
        if pubkey.is_empty() {
            return Read::MissingPubkey;
        }
        let endpoints: Vec<String> = value
            .get("endpoints")
            .and_then(|list| list.as_array())
            .map(|list| {
                list.iter()
                    .filter_map(|entry| entry.as_str())
                    .map(str::trim)
                    .filter(|entry| !entry.is_empty())
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if endpoints.is_empty() {
            return Read::MissingEndpoints;
        }
        for endpoint in &endpoints {
            if let Err(error) = appupdate::validate_endpoint(endpoint) {
                return Read::Invalid {
                    endpoint: endpoint.clone(),
                    reason: endpoint_reason(&error),
                };
            }
        }
        Read::Ready(Provisioned {
            pubkey: pubkey.to_string(),
            endpoints,
        })
    }

    /// Human-readable cause for a rejected endpoint, phrased for the person who
    /// has to fix `tauri.conf.json`.
    fn endpoint_reason(error: &appupdate::EndpointError) -> String {
        match error {
            appupdate::EndpointError::NotHttps => {
                "must be https: an update endpoint delivers code".to_string()
            }
            appupdate::EndpointError::MissingHost => "no host".to_string(),
            appupdate::EndpointError::UnknownPlaceholder { name } => {
                format!("unknown placeholder {{{{{name}}}}}")
            }
            appupdate::EndpointError::SingleBracePlaceholder { name } => {
                format!("single-braced placeholder {{{name}}} is not expanded")
            }
            appupdate::EndpointError::UnterminatedPlaceholder { name } => {
                format!("placeholder {name} is missing its closing braces")
            }
        }
    }
}

/// Where this installed copy can actually be updated from
/// (DESIGN.md 4.11 「包管理器安装的 deb/rpm 禁用应用内更新」).
///
/// The bundle type is patched into the binary by the bundler, so this is a fact
/// about the running artifact rather than a guess from the executable's name.
pub fn delivery() -> Delivery {
    // The plugin owns the OS/arch story; a platform it cannot build an installer
    // for is unsupported no matter how the package was installed.
    if appupdate::updater_target() == "unsupported" {
        return Delivery::PlatformUnsupported;
    }
    match tauri::utils::platform::bundle_type() {
        // A package manager owns these files. Replacing a dpkg/rpm-managed
        // executable out from under its database leaves a broken package the user
        // cannot repair without knowing what our updater did, so the in-app lane
        // declines and points at the system updater instead.
        Some(tauri::utils::config::BundleType::Deb)
        | Some(tauri::utils::config::BundleType::Rpm)
        | Some(tauri::utils::config::BundleType::Pacman) => Delivery::SystemPackage,
        // Windows self-update is supported for the installer bundles only.
        Some(tauri::utils::config::BundleType::Msi)
        | Some(tauri::utils::config::BundleType::Nsis)
        | Some(tauri::utils::config::BundleType::App)
        | Some(tauri::utils::config::BundleType::AppImage) => Delivery::InApp,
        // A portable build (or a source build, which is what `None` means on
        // Windows/Linux) has no install step to re-run. DESIGN.md 4.11 assumes a
        // 「便携包使用内置 updater」 path exists; on Windows it does not — the plugin
        // can only install an MSI/NSIS payload — so the honest answer is
        // unsupported rather than a button that fails after a download.
        Some(_) | None => Delivery::PlatformUnsupported,
    }
}

/// [`delivery`] narrowed by what this *process* can actually do.
///
/// Two independent gates answer one user-visible question, and collapsing them is
/// the mistake that produces a dead 「立即更新」 button: [`delivery`] reads the
/// artifact (an installer bundle a package manager does not own), while the plugin
/// only exists when the build was given a signing key and an endpoint. A provisioned
/// NSIS build and a development build are both `InApp` by artifact, and only the
/// second gate tells them apart.
///
/// The platform answer wins when it declines: a dpkg-owned binary stays
/// package-manager-owned even in a fully provisioned release, because the reason is
/// "someone else owns these files", not "we forgot to configure something".
fn effective_delivery(
    platform: Delivery,
    provisioned: &provision::Read,
    plugin_registered: bool,
) -> Delivery {
    if platform != Delivery::InApp {
        return platform;
    }
    if plugin_registered && provisioned.is_ready() {
        Delivery::InApp
    } else {
        Delivery::NotProvisioned
    }
}

/// Machine-local odometer: when the channel last spoke, and what it said.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Odometer {
    /// Schema marker, see [`ODOMETER_SCHEMA_VERSION`].
    schema_version: u32,
    /// When the last check *started* (epoch seconds), successful or not.
    last_attempt: Option<i64>,
    /// Version the last check found, for the panel's "no newer version" line.
    last_seen: Option<String>,
}

/// In-process memory of the odometer.
///
/// Written on the way out to the cache file and read back on the way in. The file
/// is best-effort by design: losing it costs one extra check on the next launch,
/// while treating a corrupt file as "never checked" would silently un-throttle
/// every user who hits a full disk.
pub struct OdometerState {
    path: PathBuf,
    inner: std::sync::Mutex<Odometer>,
}

impl OdometerState {
    /// Load the odometer from `dir`, tolerating a missing or unreadable file.
    pub fn load(dir: PathBuf) -> Self {
        let path = dir.join(ODOMETER_FILE);
        let loaded = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Odometer>(&text).ok())
            // A document from a future version is not ours to interpret; keeping
            // the defaults is safe here because the only field is a timestamp
            // whose worst misreading is one extra (or one deferred) check.
            .filter(|state| state.schema_version <= ODOMETER_SCHEMA_VERSION)
            .unwrap_or_default();
        Self {
            path,
            inner: std::sync::Mutex::new(Odometer {
                schema_version: ODOMETER_SCHEMA_VERSION,
                ..loaded
            }),
        }
    }

    /// Epoch seconds of the last attempt, if any.
    pub fn last_attempt(&self) -> Option<i64> {
        self.snapshot().last_attempt
    }

    pub fn last_seen(&self) -> Option<String> {
        self.snapshot().last_seen
    }

    /// Record an attempt as having just started, then persist.
    ///
    /// Stamped *before* the request goes out, and returned to the caller so a
    /// concurrent panel refresh sees the same value. Persisting even when the
    /// request fails is the whole throttle: see `CheckGate`'s doc.
    pub fn begin_attempt(&self) -> i64 {
        let stamp = now_epoch();
        let snapshot = {
            let mut guard = self.lock();
            guard.last_attempt = Some(stamp);
            guard.clone()
        };
        self.persist(&snapshot);
        stamp
    }

    /// Record what the endpoint announced, keeping the attempt stamp.
    pub fn record_seen(&self, version: Option<String>) {
        let snapshot = {
            let mut guard = self.lock();
            guard.last_seen = version;
            guard.clone()
        };
        self.persist(&snapshot);
    }

    fn snapshot(&self) -> Odometer {
        self.lock().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Odometer> {
        // A poisoned lock means a panic happened while the odometer was held; the
        // data behind it is two `Option`s, so recovering the guard is strictly
        // better than failing an update check because an unrelated thread panicked.
        self.inner.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Best-effort write; the update lane must never fail because a status file
    /// could not be written.
    fn persist(&self, state: &Odometer) {
        let text = match serde_json::to_string_pretty(state) {
            Ok(text) => text,
            Err(_) => return,
        };
        // The cache directory normally already exists, but a first launch on a
        // machine where the cache dir was cleaned out must still be able to record
        // the attempt. `parent()` is the directory; `self.path` is the file.
        if self
            .path
            .parent()
            .map(std::fs::create_dir_all)
            .is_none_or(|result| result.is_err())
        {
            return;
        }
        // Write-then-rename, so a crash mid-write cannot leave a truncated odometer
        // that the next launch reads as "never checked".
        let temp = self.path.with_extension("json.tmp");
        if std::fs::write(&temp, text).is_ok() {
            let _ = std::fs::rename(&temp, &self.path);
        }
    }
}

/// One answered question: 「有没有新版？」, plus what this process currently holds.
///
/// Returned by every command in this module rather than by the check alone, because
/// the panel's whole surface is one projection of one question: "is there something,
/// may I have it, and what are you doing about it right now". Splitting it into a
/// status object plus a separate progress object would let the two disagree about
/// the version, which is exactly the mismatch that produces an 「安装」 button for a
/// build the endpoint no longer announces.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatusDto {
    /// The running version, from the bundle metadata — the number the user should
    /// see even when nothing else about updates works.
    pub current_version: String,
    /// Whether the version the endpoint announces may be installed by this build.
    pub delivery: DeliveryDto,
    /// The channel this installation follows.
    pub channel: SoftwareUpdateChannel,
    /// Whether background checks are permitted by the user's setting.
    pub check: git_core::settings::SoftwareUpdateCheck,
    /// True when a request was actually sent during the last answered check. False
    /// means the UI must not show a spinner or a timestamp — nothing happened.
    pub checked: bool,
    /// Why nothing was asked, as a full message key (`update.hold.*` for a refusal
    /// and `update.check.*` for a failed request). Absent when `checked` is true and
    /// the request succeeded.
    pub held: Option<String>,
    /// Seconds until the *automatic* path may ask again, independent of whether the
    /// last request went out. Reported separately from [`Self::held`] because a press
    /// bypasses the wait: the panel can say "next automatic check in 23 h" next to an
    /// enabled button without implying the button is disabled.
    ///
    /// `None` when no automatic check is scheduled at all — a disabled policy, a
    /// manual-only policy, or a delivery mode that cannot install. Showing a
    /// countdown there would promise a check that will never happen.
    ///
    /// `f64` on the wire because specta refuses `i64`. The largest value this can
    /// hold is one throttle window (see [`appupdate::CHECK_THROTTLE_SECS`]), so the
    /// lossy range of a double is unreachable by construction.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(type = Option<f64>)]
    pub next_check_in_secs: Option<i64>,
    /// Epoch seconds of the last attempt that was actually made. `f64` on the wire
    /// because specta refuses `i64` (a JavaScript number cannot hold every 64-bit
    /// integer); an epoch second is ~1.7e9 today, four orders of magnitude under the
    /// 2^53 a double holds exactly, so nothing is lost.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(type = Option<f64>)]
    pub last_attempt: Option<i64>,
    /// The newest version the endpoint announced for this target, when the
    /// manifest named one — including versions this channel will not offer.
    pub announced_version: Option<String>,
    /// Whether `announced_version` is offered to this user, and if not why
    /// (`update.suppressed.*`). This is the honesty field: the panel can say
    /// "1.5.0-beta.1 exists and you are on the stable channel" instead of
    /// pretending the release does not exist.
    pub offered: bool,
    pub suppression: Option<String>,
    /// Release notes as published (`body`), untrusted text rendered as text.
    pub notes: Option<String>,
    /// The version the user last dismissed, so the panel can name it and offer to
    /// undo a dismissal that was really a mis-click. Dismissal itself is stored in
    /// this same document — `update_dismiss` writes the field through
    /// `write_settings_document`, the one writer of `settings.json` — so this is a read
    /// of the stored value, not a second copy of it.
    pub dismissed_version: Option<String>,
    /// Version whose bytes are arriving now, when a download is in flight.
    pub downloading: Option<String>,
    /// Version already downloaded **and signature-verified**, waiting for the user
    /// to accept an install. This is the state 「下载完成后提示重启」 describes; the
    /// panel's primary action is driven by this field and nothing else.
    pub downloaded_version: Option<String>,
}

/// [`Delivery`] as a wire type, with the reason folded in.
///
/// Mirrored rather than derived from the domain enum because the UI needs the
/// "why" next to the "what" to render one sentence, and the domain keeps them
/// separate so engine code can compare the mode without unpacking a reason.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryDto {
    InApp,
    SystemPackage,
    PlatformUnsupported,
    /// Default because it is the honest answer before the lane has been read: a
    /// status built from defaults describes an app that cannot update itself, which
    /// is the narrow-safe claim to make about an unknown build.
    #[default]
    NotProvisioned,
}

impl From<Delivery> for DeliveryDto {
    fn from(value: Delivery) -> Self {
        match value {
            Delivery::InApp => Self::InApp,
            Delivery::SystemPackage => Self::SystemPackage,
            Delivery::PlatformUnsupported => Self::PlatformUnsupported,
            Delivery::NotProvisioned => Self::NotProvisioned,
        }
    }
}

/// Why a download or install stopped, as a wire type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum UpdateFailDto {
    /// Transport/storage trouble: worth another press of the button.
    Transport,
    /// The signature did not verify, or the signed version disagrees with the
    /// announced one. Retrying is guaranteed to fail again, and the message must
    /// not imply the user did something wrong.
    Verification,
    /// The lane is not available for this install at all.
    Unavailable,
}

/// Progress events for the update panel (DESIGN.md 4.11 「下载完成后提示重启」).
///
/// Every variant carries the version it is about. A panel that keeps the version
/// separately can show a 「安装 1.5.1」 button while a `Finished` event refers to
/// 1.5.0 — two endpoint answers across a long download are enough for that, and the
/// result is an install of a build the user never saw announced.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum UpdateProgressDto {
    /// Emitted once, on the first chunk, because that is the first moment a total
    /// is known (the length comes from the response headers, not from a separate
    /// callback).
    ///
    /// Byte counts are `f64` on the wire because specta refuses `u64`; an installer
    /// is orders of magnitude under the 2^53 a double holds exactly, and a progress
    /// bar only needs the ratio, so nothing the panel reads is affected by rounding.
    Started {
        version: String,
        #[specta(type = Option<f64>)]
        total: Option<u64>,
    },
    /// `downloaded` of `total` bytes, as a running total — see
    /// [`git_core::domain::appupdate::DownloadStage::Progress`].
    Progress {
        version: String,
        #[specta(type = f64)]
        downloaded: u64,
        #[specta(type = Option<f64>)]
        total: Option<u64>,
    },
    /// All bytes arrived and the minisign signature verified. Nothing has been
    /// applied: the panel now has to ask.
    Finished { version: String },
    /// The installer has been handed the bytes. On Windows this is the last event
    /// the panel will ever see, because the plugin exits the process.
    Installing { version: String },
    Failed {
        version: Option<String>,
        kind: UpdateFailDto,
        retryable: bool,
    },
}

/// Event name of [`UpdateProgressDto`] on the global event bus.
///
/// Plain kebab-case, matching every other event this shell emits (`open-path`,
/// `clone-request`, `launch-error`): the `scheme://` form would be a second naming
/// style for no benefit, and a listener has to type the string by hand either way.
pub const UPDATE_PROGRESS_EVENT: &str = "update-progress";

/// What this process is holding for the user.
enum Stage {
    /// A download is in flight. The version is unknown until the manifest answers,
    /// which is why it starts as `None` rather than as a version the panel happens to
    /// be showing: labelling a transfer with a version the endpoint never announced
    /// is how an updater lies about what it installed.
    Downloading { version: Option<String> },
    /// Downloaded and verified, ready to hand to the installer.
    ///
    /// `Update` is `Clone + Send + Sync` (the plugin stores it behind its own
    /// resource table and clones it for its own `install` command), so parking it
    /// beside the bytes is sound; the bytes are parked because the plugin verifies
    /// them inside `download` and then requires them again as the argument to
    /// `install`.
    ///
    /// Boxed because the plugin's handle carries a `serde_json::Value` of the raw
    /// manifest and weighs ~700 bytes, which would make every `Stage` — including
    /// the `Downloading` one a mutex holds while a panel merely reads the version —
    /// pay that size. One allocation per staged download, against an update
    /// installer's payload measured in megabytes.
    Ready {
        version: String,
        update: Box<tauri_plugin_updater::Update>,
        bytes: Vec<u8>,
    },
}

/// Outcome of trying to take the staged update, see [`Lane::take_staged`].
///
/// Boxed for the same reason as [`Stage::Ready`], and it matters more here: the
/// three refusal arms are what a panel hits on every stray press, and each would
/// otherwise copy the whole handle out to drop it.
enum Take {
    /// Nothing was ever downloaded, or a previous install already consumed it.
    Empty,
    /// A download is in flight.
    Busy,
    /// Bytes are staged, but for another version than the caller asked about.
    Mismatch { staged: String },
    Taken {
        version: String,
        update: Box<tauri_plugin_updater::Update>,
        bytes: Vec<u8>,
    },
}

/// Per-process state of the update lane, managed by Tauri and shared by every
/// command.
///
/// One object rather than free functions with arguments threaded through, because
/// the lane's three facts are genuinely process-wide and must not be able to
/// disagree: whether the plugin exists, what the last check said, and what bytes we
/// are holding. `Clone` hands a cheap handle to the async tasks so a progress
/// closure can reach the stage without borrowing the managed state across an await.
#[derive(Clone)]
pub struct Lane {
    inner: std::sync::Arc<Inner>,
}

struct Inner {
    /// Machine-local odometer, see [`OdometerState`].
    odometer: OdometerState,
    /// Whether the updater plugin was registered, see [`Lane::startup`]. The
    /// plugin's own `updater_builder()` *panics* when it was not — its state is
    /// private and cannot be probed — so every network call has to consult this
    /// instead of discovering the absence at runtime in the worst possible way.
    plugin: std::sync::atomic::AtomicBool,
    /// The last answered check, projected fresh by [`Lane::status`].
    last: std::sync::Mutex<Option<UpdateStatusDto>>,
    stage: std::sync::Mutex<Option<Stage>>,
}

impl Lane {
    /// Read the odometer for a lane whose state file lives in `dir`.
    ///
    /// Construction and registration are separate calls because the managed state has
    /// to exist for the whole lifetime of the process — a command must never be able
    /// to see a missing `Lane` — while registering the plugin needs an `AppHandle`,
    /// which only exists inside `setup`. See the module doc for why registration is
    /// not done by the builder.
    pub fn new(dir: PathBuf) -> Self {
        Self {
            inner: std::sync::Arc::new(Inner {
                odometer: OdometerState::load(dir),
                plugin: std::sync::atomic::AtomicBool::new(false),
                last: std::sync::Mutex::new(None),
                stage: std::sync::Mutex::new(None),
            }),
        }
    }

    /// Register the updater plugin if, and only if, this build is provisioned.
    ///
    /// An unprovisioned build gets no plugin at all, which is the difference between
    /// "we never call it" and "it cannot be called": the plugin registers its own IPC
    /// commands, and a development binary has no business exposing an updater surface
    /// with no key behind it.
    ///
    /// Returns whether the lane is live, for the caller's startup log.
    pub fn startup(&self, app: &tauri::AppHandle) -> bool {
        match provision::from_config(app.config()) {
            provision::Read::Ready(provisioned) => {
                let plugin = tauri_plugin_updater::Builder::new().build();
                match app.plugin(plugin) {
                    Ok(()) => {
                        self.inner
                            .plugin
                            .store(true, std::sync::atomic::Ordering::Relaxed);
                        tracing::info!(target: "git_desktop::update", endpoints = provisioned.endpoints.len(), "self-update provisioned");
                        true
                    }
                    // Registration failed, so there is no plugin state and every
                    // later call must refuse rather than reach `updater_builder()`
                    // and panic. Reported as unavailable, never as "up to date".
                    Err(error) => {
                        tracing::error!(target: "git_desktop::update", error = %error, "updater plugin rejected");
                        false
                    }
                }
            }
            other => {
                tracing::info!(target: "git_desktop::update", state = %other.describe(), "self-update disabled for this build");
                false
            }
        }
    }

    /// Whether the plugin exists in this process.
    pub fn registered(&self) -> bool {
        self.inner.plugin.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn lock_stage(&self) -> std::sync::MutexGuard<'_, Option<Stage>> {
        self.inner
            .stage
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn lock_last(&self) -> std::sync::MutexGuard<'_, Option<UpdateStatusDto>> {
        self.inner
            .last
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// The version currently held, and whether it is only arriving or already
    /// verified.
    fn stage_snapshot(&self) -> (Option<String>, Option<String>) {
        match self.lock_stage().as_ref() {
            Some(Stage::Ready { version, .. }) => (None, Some(version.clone())),
            Some(Stage::Downloading { version }) => (version.clone(), None),
            None => (None, None),
        }
    }

    /// Claim the lane for a download.
    ///
    /// Returns `false` when something is already in flight or already staged, which
    /// the command surfaces as a refusal instead of starting a second transfer: two
    /// downloads of the same installer would both verify, and whichever finished
    /// last would silently replace the other's bytes.
    fn claim_download(&self) -> bool {
        let mut stage = self.lock_stage();
        if stage.is_some() {
            return false;
        }
        *stage = Some(Stage::Downloading { version: None });
        true
    }

    /// Record the version a claimed download turned out to be about.
    fn set_downloading_version(&self, version: &str) {
        if let Some(Stage::Downloading { version: slot }) = self.lock_stage().as_mut() {
            *slot = Some(version.to_string());
        }
    }

    /// Hand the verified bytes to the lane, replacing the claim.
    fn stage_ready(&self, update: tauri_plugin_updater::Update, bytes: Vec<u8>) {
        let version = update.version.clone();
        *self.lock_stage() = Some(Stage::Ready {
            version,
            update: Box::new(update),
            bytes,
        });
    }

    /// Release the lane after a failure, so the button works again.
    fn release(&self) {
        *self.lock_stage() = None;
    }

    /// Take a staged update out of the lane, but only if it is the one `version`
    /// names.
    ///
    /// Taken rather than borrowed, and before the installer runs: on Windows the
    /// plugin calls `std::process::exit`, so nothing downstream can clean up, and a
    /// second install command must never see the same bytes while the first is still
    /// running. The version check is what stops a panel that kept an 「安装 1.5.1」
    /// button alive across a failed re-download from installing the 1.5.2 that
    /// replaced it.
    fn take_staged(&self, version: &str) -> Take {
        let mut guard = self.lock_stage();
        match guard.as_ref() {
            None => Take::Empty,
            // A transfer in flight is not an error the user caused, and taking its
            // bytes would abort something they are watching.
            Some(Stage::Downloading { .. }) => Take::Busy,
            Some(Stage::Ready {
                version: staged, ..
            }) if staged != version => Take::Mismatch {
                staged: staged.clone(),
            },
            Some(Stage::Ready { .. }) => match guard.take() {
                Some(Stage::Ready {
                    version,
                    update,
                    bytes,
                }) => Take::Taken {
                    version,
                    update,
                    bytes,
                },
                _ => Take::Empty,
            },
        }
    }

    /// Where the automatic path stands right now, as the pair the panel renders.
    ///
    /// Uses [`Initiated::Automatic`] on purpose: this projection answers "when will
    /// the app check on its own", which is the only thing a countdown may describe.
    fn automatic_projection(
        &self,
        settings: &SoftwareUpdateSettings,
        delivery: Delivery,
    ) -> (Option<String>, Option<i64>) {
        let gate = appupdate::CheckGate {
            policy: settings.check.into(),
            delivery,
            now: now_epoch(),
            last_attempt: self.inner.odometer.last_attempt(),
            initiated: appupdate::Initiated::Automatic,
        };
        match gate.decide() {
            appupdate::Permission::Check => (None, Some(0)),
            appupdate::Permission::Held(hold) => (
                Some(hold_key(hold).to_string()),
                match hold {
                    appupdate::Hold::Throttled { remaining_secs } => Some(remaining_secs),
                    _ => None,
                },
            ),
        }
    }

    /// The panel's whole read model: live facts about this install, plus what the
    /// last check said.
    ///
    /// No network call, so the panel and the startup banner can both render before
    /// the first answer arrives. The stored check is re-projected rather than
    /// returned verbatim because four of its fields are properties of *this moment*
    /// — the running version, the delivery mode, the channel and the policy — and a
    /// panel that kept showing yesterday's channel after the user switched it would
    /// be describing a lane that is no longer configured.
    pub fn status(&self, app: &tauri::AppHandle) -> UpdateStatusDto {
        let settings = load_settings().software_update;
        self.status_from(app, settings)
    }

    /// [`Lane::status`] for a caller that already holds the settings snapshot.
    ///
    /// This projection reads nothing: it takes the lane's own locks and does
    /// arithmetic. The callers that already read the document — the tail of a
    /// download and the dismissal — use it so a status can never mix a channel read
    /// from before the user's write with a dismissal read from after it, and so the
    /// download's answer costs no second disk read on a runtime thread.
    fn status_from(
        &self,
        app: &tauri::AppHandle,
        settings: SoftwareUpdateSettings,
    ) -> UpdateStatusDto {
        let current_version = app.package_info().version.to_string();
        let provisioned = provision::from_config(app.config());
        let effective_delivery = effective_delivery(delivery(), &provisioned, self.registered());
        let (held, next_check_in_secs) = self.automatic_projection(&settings, effective_delivery);
        let (downloading, downloaded_version) = self.stage_snapshot();
        let mut status = UpdateStatusDto {
            current_version,
            delivery: effective_delivery.into(),
            channel: settings.channel,
            check: settings.check,
            checked: false,
            held,
            next_check_in_secs,
            last_attempt: self.inner.odometer.last_attempt(),
            announced_version: self.inner.odometer.last_seen(),
            offered: false,
            suppression: None,
            notes: None,
            dismissed_version: settings.dismissed_version.clone(),
            downloading,
            downloaded_version,
        };
        if let Some(last) = self.lock_last().clone() {
            // The announcement travels; the live fields above do not.
            status.checked = last.checked;
            status.held = last.held.clone().or(status.held);
            status.notes = last.notes.clone();
            let announced = last
                .announced_version
                .or_else(|| status.announced_version.take());
            // The offer is recomputed rather than replayed: it is a function of the
            // announcement *and* of the channel and dismissal the user may have
            // changed since the answer. Replaying the stored verdict would keep
            // 「有新版本」 on the banner after 「跳过此版本」, or keep it off after the
            // user switched to the beta channel — both wrong in a way the user can
            // see.
            let (offered, suppression) = offer_verdict(
                status.channel.into(),
                &status.current_version,
                announced.as_deref(),
                status.dismissed_version.as_deref(),
            );
            status.announced_version = announced;
            status.offered = offered;
            status.suppression = suppression;
        }
        status
    }

    /// Remember what a check answered.
    fn record(&self, status: &UpdateStatusDto) {
        // Only the facts the network produced are stored. Everything else in the
        // DTO is a property of this moment and is recomputed by [`Lane::status`], so
        // a record can never outlive the settings it was derived from.
        let answer = UpdateStatusDto {
            checked: status.checked,
            held: status.held.clone(),
            announced_version: status.announced_version.clone(),
            notes: status.notes.clone(),
            ..Default::default()
        };
        *self.lock_last() = Some(answer);
    }

    /// The update lane's answer, asked on the user's initiative.
    ///
    /// The settings document is read once, on the shell pool, before the request is
    /// made: the network path below then holds no disk read, and the gate, the channel
    /// and the dismissal all decide from one snapshot instead of three reads that a
    /// settings save could land between.
    pub async fn check(
        &self,
        app: &tauri::AppHandle,
        initiated: appupdate::Initiated,
    ) -> Result<UpdateStatusDto, ApiError> {
        let settings = crate::blocking(|| Ok(load_settings().software_update)).await?;
        let status = check(app, self, initiated, settings).await;
        self.record(&status);
        Ok(status)
    }
}

/// Ask the endpoint once, applying the gate, and describe what happened.
///
/// `initiated` is the difference between the startup check and the panel's button
/// (see [`appupdate::Initiated`]): a press of a button is user intent, so it
/// satisfies a manual-only policy and bypasses the throttle. The refusals that a
/// button genuinely cannot fix — a disabled policy and a delivery mode that cannot
/// install — still refuse, because silently contacting the server after a stray
/// click would undo a privacy choice, and a button that pretends to work on a lane
/// that cannot deliver burns the user's attention for nothing.
///
/// The odometer stamps an attempt even when the request then fails: the throttle
/// exists to bound how often we contact the endpoint per session, and a failing
/// endpoint is the case where that bound matters most. The status still reports the
/// failure rather than hiding it behind "we just checked".
pub async fn check(
    app: &AppHandle,
    lane: &Lane,
    initiated: appupdate::Initiated,
    settings: SoftwareUpdateSettings,
) -> UpdateStatusDto {
    let current_version = app.package_info().version.to_string();
    let provisioned = provision::from_config(app.config());
    // Three facts answer "can this install update itself", and collapsing any pair
    // of them is the mistake that produces a dead 「立即更新」 button: the artifact
    // must be an installer the platform can re-run, the build must carry a key and
    // an endpoint, and the plugin must actually be in this process (registration of
    // a well-formed config can still be rejected by Tauri).
    let effective_delivery = effective_delivery(delivery(), &provisioned, lane.registered());
    let policy: appupdate::CheckPolicy = settings.check.into();
    let channel: appupdate::Channel = settings.channel.into();

    let gate = appupdate::CheckGate {
        policy,
        delivery: effective_delivery,
        now: now_epoch(),
        last_attempt: lane.inner.odometer.last_attempt(),
        initiated,
    };
    let permission = gate.decide();

    let mut status = UpdateStatusDto {
        current_version: current_version.clone(),
        delivery: effective_delivery.into(),
        channel: settings.channel,
        check: settings.check,
        checked: false,
        held: None,
        next_check_in_secs: None,
        last_attempt: lane.inner.odometer.last_attempt(),
        announced_version: lane.inner.odometer.last_seen(),
        offered: false,
        suppression: None,
        notes: None,
        dismissed_version: settings.dismissed_version.clone(),
        downloading: None,
        downloaded_version: None,
    };

    if let appupdate::Permission::Held(hold) = permission {
        status.held = Some(hold_key(hold).to_string());
        if let appupdate::Hold::Throttled { remaining_secs } = hold {
            status.next_check_in_secs = Some(remaining_secs);
        }
        return status;
    }

    lane.inner.odometer.begin_attempt();
    status.last_attempt = lane.inner.odometer.last_attempt();

    let built = build_updater(app, channel, &current_version, lane.registered()).await;
    let updater = match built {
        Ok(updater) => updater,
        Err(build_failure) => {
            // Construction fails for three reasons the user can distinguish: this
            // build has no lane, the lane is misconfigured, or the plugin refused.
            // All three are ours to fix, so none of them may be reported as "no
            // update available".
            let reason = describe_build_failure(&build_failure);
            status.held = Some(build_failure_key(&build_failure).to_string());
            tracing::warn!(target: "git_desktop::update", reason = %reason, "updater unavailable");
            return status;
        }
    };

    let release = match updater.check().await {
        Ok(Some(release)) => release,
        Ok(None) => {
            // 204 from the endpoint: nothing announced. The odometer keeps the
            // previous `last_seen` so the panel does not lose the fact that a
            // newer version existed when the channel hiccupped.
            status.checked = true;
            status.offered = false;
            return status;
        }
        Err(error) => {
            status.checked = true;
            status.held = Some(check_failure(&error).to_string());
            tracing::warn!(target: "git_desktop::update", error = %error, "update check failed");
            return status;
        }
    };

    let announced = release.version.clone();
    let notes = release.body.clone();
    drop(release);
    lane.inner.odometer.record_seen(Some(announced.clone()));
    status.checked = true;
    status.announced_version = Some(announced.clone());
    status.notes = notes;

    let candidate = Candidate {
        version: announced.clone(),
        // Derived here from the version string rather than taken from any manifest
        // field: `appupdate::Candidate` documents that a document claiming
        // "not a prerelease" while publishing `1.5.0-beta.1` must not be able to
        // reach stable users.
        is_prerelease: !appupdate::channel_accepts(Channel::Stable, &announced),
    };
    match appupdate::offer(
        channel,
        &current_version,
        &candidate,
        settings.dismissed_version.as_deref(),
    ) {
        Ok(()) => status.offered = true,
        Err(suppressed) => status.suppression = Some(suppression_key(suppressed).to_string()),
    }
    status
}

/// Whether an announcement is offered to this user, and why not.
///
/// Split out from [`check`] because the same verdict has to be derived twice: once
/// from the live endpoint answer, and once from an announcement remembered across a
/// restart — where the channel and the dismissed version may both have changed in the
/// meantime. Keeping one implementation means the settings panel and the banner can
/// never disagree about whether a release the endpoint once announced is offerable.
fn offer_verdict(
    channel: appupdate::Channel,
    current_version: &str,
    announced: Option<&str>,
    dismissed: Option<&str>,
) -> (bool, Option<String>) {
    let Some(announced) = announced else {
        return (false, None);
    };
    let candidate = Candidate {
        version: announced.to_string(),
        // Derived here from the version string rather than taken from any manifest
        // field: `appupdate::Candidate` documents that a document claiming
        // "not a prerelease" while publishing `1.5.0-beta.1` must not be able to
        // reach stable users.
        is_prerelease: !appupdate::channel_accepts(Channel::Stable, announced),
    };
    match appupdate::offer(channel, current_version, &candidate, dismissed) {
        Ok(()) => (true, None),
        Err(suppressed) => (false, Some(suppression_key(suppressed).to_string())),
    }
}

/// Wire vocabulary for a refusal to ask, shared with the panel's copy table.
fn hold_key(hold: appupdate::Hold) -> &'static str {
    match hold {
        appupdate::Hold::PolicyDisabled => "update.hold.policy_disabled",
        appupdate::Hold::ManualOnly => "update.hold.manual_only",
        appupdate::Hold::DeliveryUnavailable => "update.hold.delivery_unavailable",
        appupdate::Hold::Throttled { .. } => "update.hold.throttled",
    }
}

/// Wire vocabulary for a suppressed candidate, shared with the panel's copy table.
fn suppression_key(suppressed: appupdate::Suppressed) -> &'static str {
    match suppressed {
        appupdate::Suppressed::Unparsable => "update.suppressed.unparsable",
        appupdate::Suppressed::NotNewer => "update.suppressed.not_newer",
        appupdate::Suppressed::PrereleaseOnStable => "update.suppressed.prerelease_on_stable",
        appupdate::Suppressed::Skipped => "update.suppressed.skipped",
    }
}

/// Wire vocabulary for a failed check. Kept coarse on purpose: the distinction the
/// user can act on is "the network/endpoint is unhappy" versus "we refuse to trust
/// what it said", and both are more actionable than a reqwest debug string.
fn check_failure(error: &tauri_plugin_updater::Error) -> &'static str {
    use tauri_plugin_updater::Error;
    match error {
        Error::Minisign(_)
        | Error::Base64(_)
        | Error::SignatureUtf8(_)
        | Error::SignedVersionMismatch { .. }
        | Error::MissingSignedVersion => "update.check.signature",
        // Not configured / not our platform: nothing to retry.
        Error::EmptyEndpoints
        | Error::UnsupportedArch
        | Error::UnsupportedOs
        | Error::InsecureTransportProtocol
        | Error::UrlParse(_) => "update.check.misconfigured",
        // The endpoint answered and this target is not in the document — a
        // publishing gap, not a connection problem.
        Error::TargetNotFound(_)
        | Error::TargetsNotFound(_)
        | Error::ReleaseNotFound
        | Error::InvalidUpdaterFormat => "update.check.target_missing",
        _ => "update.check.network",
    }
}

/// Whether a failure is worth another attempt (see [`DownloadStage::Failed`]).
fn failure_kind(error: &tauri_plugin_updater::Error) -> UpdateFailDto {
    use tauri_plugin_updater::Error;
    match error {
        Error::Minisign(_)
        | Error::Base64(_)
        | Error::SignatureUtf8(_)
        | Error::SignedVersionMismatch { .. }
        | Error::MissingSignedVersion => UpdateFailDto::Verification,
        Error::EmptyEndpoints
        | Error::UnsupportedArch
        | Error::UnsupportedOs
        | Error::InsecureTransportProtocol
        | Error::UrlParse(_)
        | Error::TargetNotFound(_)
        | Error::TargetsNotFound(_)
        | Error::ReleaseNotFound
        | Error::InvalidUpdaterFormat => UpdateFailDto::Unavailable,
        _ => UpdateFailDto::Transport,
    }
}

/// Why an updater could not be constructed, separated from the plugin's own error
/// vocabulary because the three causes need three different sentences.
enum BuildFailure {
    /// The plugin is not in this process, so asking would panic. Distinct from a
    /// provisioning mistake: nothing is misconfigured, this build simply has no
    /// update lane.
    Unavailable,
    /// The config has no key or no endpoint, or one was rejected.
    Provision(provision::Read),
    /// A template that passed [`appupdate::validate_endpoint`] still failed to
    /// parse as a URL. Should be unreachable; reported rather than assumed, because
    /// the alternative is asking an endpoint the release pipeline never published.
    Endpoint { endpoint: String, reason: String },
    /// The plugin itself refused (arch, extract path, its own config handling).
    Plugin(tauri_plugin_updater::Error),
}

impl From<tauri_plugin_updater::Error> for BuildFailure {
    fn from(error: tauri_plugin_updater::Error) -> Self {
        Self::Plugin(error)
    }
}

/// Message key for a construction failure, phrased so a missing provisioning never
/// reads like a network problem.
fn build_failure_key(failure: &BuildFailure) -> &'static str {
    match failure {
        BuildFailure::Unavailable => "update.unavailable",
        BuildFailure::Provision(_) => "update.check.misconfigured",
        BuildFailure::Endpoint { .. } => "update.check.endpoint_error",
        BuildFailure::Plugin(error) => check_failure(error),
    }
}

/// Parse provisioned endpoint templates into the URLs the plugin expects.
///
/// The templates are handed over **verbatim** — `{{target}}` and friends are not
/// substituted here. The plugin expands them itself, after parsing, and it handles
/// both the literal and the percent-encoded form of each placeholder
/// (`updater.rs` replaces `%7B%7Bcurrent_version%7D%7D` as well as
/// `{{current_version}}`) precisely because `Url::parse` encodes braces into the
/// path. Substituting early would double-expand `{{current_version}}` — the plugin
/// would then replace its own placeholder inside a value we already wrote, so a
/// version containing a brace-like sequence could not be reported at all.
///
/// Kept as a free function over strings so the round trip is unit-testable without
/// an `AppHandle`.
fn parse_endpoints(templates: &[String]) -> Result<Vec<tauri::Url>, BuildFailure> {
    templates
        .iter()
        .map(|template| {
            tauri::Url::parse(template).map_err(|error| BuildFailure::Endpoint {
                endpoint: template.clone(),
                reason: error.to_string(),
            })
        })
        .collect()
}

/// Build the updater for one channel.
///
/// The key and the endpoints come from the resolved config, so this cannot invent a
/// lane the build was not given; the channel only selects which provisioned
/// template list to use when more than one was configured.
async fn build_updater(
    app: &AppHandle,
    channel: Channel,
    current_version: &str,
    registered: bool,
) -> Result<tauri_plugin_updater::Updater, BuildFailure> {
    use tauri_plugin_updater::UpdaterExt;
    if !registered {
        return Err(BuildFailure::Unavailable);
    }
    let provisioned = match provision::from_config(app.config()) {
        provision::Read::Ready(provisioned) => provisioned,
        other => {
            return Err(BuildFailure::Provision(other));
        }
    };
    let endpoints = parse_endpoints(&provisioned.endpoints)?;
    // `updater_builder()` deliberately does *not* set a `target`: the plugin then
    // resolves `{os}-{arch}-{bundle}` and falls back to `{os}-{arch}` when looking
    // up the manifest's `platforms` map, which is the layout our release pipeline
    // publishes. Calling `.target()` would pin both that lookup and the `{{target}}`
    // expansion to one string, silently disabling the bundle-specific key. Channels
    // are therefore separated by *endpoint*, never by target.
    let mut builder = app
        .updater_builder()
        .pubkey(provisioned.pubkey)
        .endpoints(endpoints)?;
    // Version comparison is ours, not the plugin's default: the plugin ships a
    // "greater than" rule that knows nothing about channels, and a manifest that
    // lists a pre-release would otherwise be installed by a stable build the moment
    // the user pressed the button — the one path where the channel promise must
    // still hold.
    let accept_channel = channel;
    let expected = current_version.trim().to_string();
    builder = builder.version_comparator(move |_current, release| {
        let candidate = release.version.to_string();
        appupdate::channel_accepts(accept_channel, &candidate)
            // Republishing the version we are running is not an update, even when
            // its build metadata differs; the plugin's own ordering already ignores
            // metadata, but saying it here keeps the rule visible next to the
            // channel rule it sits beside.
            && appupdate::is_upgrade(&expected, &candidate)
    });
    Ok(builder.build()?)
}

/// Emit one progress step. Failures to emit are ignored: the download itself is the
/// thing the user cares about, and a missing event must not abort an in-flight
/// install — a closed panel is not a reason to lose a verified installer.
fn emit_progress(app: &AppHandle, version: &str, stage: DownloadStage) {
    let payload = match stage {
        DownloadStage::Started { total } => UpdateProgressDto::Started {
            version: version.to_string(),
            total,
        },
        DownloadStage::Progress { downloaded, total } => UpdateProgressDto::Progress {
            version: version.to_string(),
            downloaded,
            total,
        },
        DownloadStage::Finished => UpdateProgressDto::Finished {
            version: version.to_string(),
        },
        DownloadStage::Installing => UpdateProgressDto::Installing {
            version: version.to_string(),
        },
        DownloadStage::Failed { retryable } => UpdateProgressDto::Failed {
            version: Some(version.to_string()),
            kind: if retryable {
                UpdateFailDto::Transport
            } else {
                UpdateFailDto::Verification
            },
            retryable,
        },
    };
    emit(app, payload);
}

/// Emit a failure whose version may never have been learned.
fn emit_failure(app: &AppHandle, version: Option<&str>, kind: UpdateFailDto) {
    emit(
        app,
        UpdateProgressDto::Failed {
            version: version.map(str::to_string),
            kind,
            retryable: matches!(kind, UpdateFailDto::Transport),
        },
    );
}

fn emit(app: &AppHandle, payload: UpdateProgressDto) {
    if let Err(error) = app.emit(UPDATE_PROGRESS_EVENT, payload) {
        tracing::debug!(target: "git_desktop::update", error = %error, "progress listener absent");
    }
}

/// Shortest gap between two progress events, in milliseconds.
///
/// Not a magic number, and not a per-chunk emit: the plugin forwards reqwest's
/// stream chunks, which cap out around the HTTP/2 read buffer, so a 100 MB installer
/// is on the order of a few thousand chunks. One event per chunk would mean thousands
/// of JSON serialisations and webview posts for a bar the eye cannot read, and it
/// would compete with the git IPC of whatever repository the user has open.
///
/// The floor is legibility: motion below roughly ten updates per second reads as
/// stepping rather than flowing, so 100 ms is the slowest interval that still looks
/// continuous while costing 10 events per second — a rate a progress bar is designed
/// for. The last step is always emitted regardless of the interval, so a short or
/// stalled download never ends on a stale percentage.
const PROGRESS_EMIT_INTERVAL_MS: u128 = 100;

/// Download the announced update and hold it, verified, for the user to accept.
///
/// Deliberately does not install. The plugin's `download` already verifies the
/// minisign signature before it returns, so at this point we hold bytes we trust and
/// nothing has been applied — which is the only moment a 「稍后」 choice can still be
/// honoured. Folding install into this call would mean the app closes the second the
/// transfer ends, turning DESIGN.md 4.11 「下载完成后提示重启，不强制」 into a forced
/// restart.
///
/// The re-check against the endpoint is not redundant with the panel's earlier
/// check: the panel may have been open across a republish, and installing what the
/// endpoint announces *now* is the only answer that cannot be stale. The gate is
/// deliberately not consulted — this is an explicit user action — but the channel
/// rule still is, so 「我跟随 stable」 remains a guarantee rather than a label.
pub async fn download(app: AppHandle, lane: Lane) -> Result<UpdateStatusDto, ApiError> {
    let provisioned = provision::from_config(app.config());
    let effective = effective_delivery(delivery(), &provisioned, lane.registered());
    if effective != Delivery::InApp {
        return Err(ApiError::new("update.unavailable", delivery_key(effective)));
    }
    if !lane.claim_download() {
        return Err(ApiError::new("update.busy", "update.busy"));
    }
    // Read on the shell pool, and read it *after* the claim: the claim is what makes
    // this the one download in progress, so the channel the transfer obeys is the
    // channel as of that moment, and the status returned at the end is projected from
    // the same snapshot rather than from a second read that a settings save could have
    // changed mid-transfer.
    let settings = match crate::blocking(|| Ok(load_settings().software_update)).await {
        Ok(settings) => settings,
        Err(error) => {
            lane.release();
            return Err(error);
        }
    };
    let current_version = app.package_info().version.to_string();
    let channel: appupdate::Channel = settings.channel.into();

    let failure = |lane: &Lane, error: &ApiError| {
        lane.release();
        error.clone()
    };

    let updater = match build_updater(&app, channel, &current_version, lane.registered()).await {
        Ok(updater) => updater,
        Err(build_failure) => {
            let reason = describe_build_failure(&build_failure);
            tracing::warn!(target: "git_desktop::update", reason = %reason, "updater unavailable");
            return Err(failure(
                &lane,
                &ApiError::new("update.check", build_failure_key(&build_failure))
                    .with_context(reason),
            ));
        }
    };
    let release = match updater.check().await {
        Ok(Some(release)) => release,
        Ok(None) => {
            // The endpoint no longer announces anything for this target. Reported as
            // "nothing to download" rather than an error the user caused.
            return Err(failure(
                &lane,
                &ApiError::new("update.no_update", "update.no_update"),
            ));
        }
        Err(error) => {
            let kind = failure_kind(&error);
            let reason = error.to_string();
            emit_failure(&app, None, kind);
            return Err(failure(
                &lane,
                &ApiError::new("update.check", check_failure(&error)).with_context(reason),
            ));
        }
    };
    let announced = release.version.clone();
    lane.set_downloading_version(&announced);
    let candidate = Candidate {
        version: announced.clone(),
        is_prerelease: !appupdate::channel_accepts(Channel::Stable, &announced),
    };
    if let Err(suppressed) = appupdate::offer(
        channel,
        &current_version,
        &candidate,
        settings.dismissed_version.as_deref(),
    ) {
        // The announcement is still worth recording: the panel can then say "1.5.0
        // exists, you are on stable" instead of silently forgetting it.
        lane.inner.odometer.record_seen(Some(announced));
        return Err(failure(
            &lane,
            &ApiError::new("update.suppressed", suppression_key(suppressed)),
        ));
    }
    lane.inner.odometer.record_seen(Some(announced.clone()));

    // Park a copy of the announcement beside the bytes: `Update` is `Clone` and the
    // plugin's own `install` command takes it by reference, so the same handle serves
    // both phases and a relaunch of the panel cannot install a *different* build than
    // the one the progress bar described.
    let staged_update = release.clone();
    let emitter = app.clone();
    let version = announced.clone();
    let mut first_chunk = true;
    let mut downloaded: u64 = 0;
    let mut last_emit = std::time::Instant::now();
    let on_chunk = move |chunk: usize, total: Option<u64>| {
        downloaded = downloaded.saturating_add(chunk as u64);
        // `Started` rides the first chunk because that is the first moment a total
        // is known (the length comes from the response headers, not from a separate
        // callback) — and the version is only trustworthy once the manifest has
        // answered, which is the same instant.
        if first_chunk {
            first_chunk = false;
            last_emit = std::time::Instant::now();
            emit_progress(&emitter, &version, DownloadStage::Started { total });
            return;
        }
        if last_emit.elapsed().as_millis() < PROGRESS_EMIT_INTERVAL_MS {
            return;
        }
        last_emit = std::time::Instant::now();
        emit_progress(
            &emitter,
            &version,
            DownloadStage::Progress { downloaded, total },
        );
    };
    let finish_emitter = app.clone();
    let finish_version = announced.clone();
    let on_download_finish =
        move || emit_progress(&finish_emitter, &finish_version, DownloadStage::Finished);
    let bytes = match release.download(on_chunk, on_download_finish).await {
        Ok(bytes) => bytes,
        Err(error) => {
            // `download` verifies the signature before returning, so a failure here
            // is either the network or the signature; `failure_kind` already splits
            // the two and the split is the whole message the user needs.
            let kind = failure_kind(&error);
            let reason = error.to_string();
            emit_failure(&app, Some(&announced), kind);
            tracing::warn!(target: "git_desktop::update", version = %announced, kind = ?kind, "update download failed");
            return Err(failure(
                &lane,
                &ApiError::new("update.install", install_key(kind)).with_context(reason),
            ));
        }
    };
    lane.stage_ready(staged_update, bytes);
    Ok(lane.status_from(&app, settings))
}

/// Hand the staged, verified bytes to the platform installer.
///
/// `relaunch` maps onto the installer's own restart flag rather than being a promise
/// we keep ourselves: on Windows the plugin spawns the installer and then calls
/// `std::process::exit(0)`, so *this process always ends here* and the only thing the
/// flag decides is whether a new one is started afterwards. That is why the command
/// returns at all only on the paths that do not exit, and why the UI must treat the
/// install state as the final truthful state rather than waiting for a response.
///
/// The version argument is checked against what is actually staged, so a panel that
/// kept an 「安装 1.5.1」 button alive across a failed re-download cannot install the
/// 1.5.2 that replaced it.
pub fn install(
    app: &AppHandle,
    lane: &Lane,
    version: &str,
    relaunch: bool,
) -> Result<OkDto, ApiError> {
    let (staged_version, update, bytes) = match lane.take_staged(version) {
        Take::Taken {
            version,
            update,
            bytes,
        } => (version, update, bytes),
        Take::Empty => {
            return Err(ApiError::new(
                "update.install.pending",
                "update.install.pending",
            ))
        }
        Take::Busy => return Err(ApiError::new("update.busy", "update.busy")),
        Take::Mismatch { staged } => {
            return Err(
                ApiError::new("update.install.stale", "update.install.stale")
                    .with_context(format!("staged {staged}, asked for {version}")),
            )
        }
    };
    // Emitted before handing over, because on Windows there is no code path after
    // this one: `install` exits the process.
    emit_progress(app, &staged_version, DownloadStage::Installing);
    // Quiesce git before the hand-off, on the platforms where the hand-off is fatal.
    //
    // `install` calls `std::process::exit(0)` from inside the plugin (see the module
    // doc), which bypasses `RunEvent::Exit` — the one place the ordinary quit drains the
    // blocking executors — so without this an update install can end the process while a
    // scan is mid-git-call and its log lines are lost. That log file is this app's own
    // diagnosis channel (DESIGN 4.12.8), so the same bounded grace the quit uses is worth
    // spending here too.
    //
    // Windows-only, because it is the only platform where the call below does not return:
    // macOS/Linux reach the `Ok(())` arm and keep running, and stopping the lanes here
    // would leave a healthy, still-open app refusing every repository command with
    // 「重试」 — a real regression traded for a hypothetical one.
    #[cfg(windows)]
    crate::blocking::drain_lanes_for_quit();
    let outcome = (*update)
        // Explicit rather than left to the plugin's default: this value decides
        // whether the app reopens after the installer finishes, which is the one
        // user-visible consequence of this call.
        .restart_after_install(relaunch)
        .install(&bytes);
    match outcome {
        // Reached only where the platform does not exit (macOS/Linux). The staged
        // bytes are already gone, so a second press must re-download rather than
        // silently "succeed" again.
        Ok(()) => {
            tracing::info!(target: "git_desktop::update", version = %staged_version, relaunch, "update installed");
            Ok(OkDto::new())
        }
        Err(error) => {
            let kind = failure_kind(&error);
            let reason = error.to_string();
            emit_failure(app, Some(&staged_version), kind);
            Err(ApiError::new("update.install", install_key(kind)).with_context(reason))
        }
    }
}

/// Message key for a lane that cannot deliver, naming the real reason.
fn delivery_key(delivery: Delivery) -> &'static str {
    match delivery.unavailable_reason() {
        Some(reason) => match reason {
            "system_package" => "update.delivery.system_package",
            "platform_unsupported" => "update.delivery.platform_unsupported",
            _ => "update.delivery.not_provisioned",
        },
        None => "update.unavailable",
    }
}

/// Developer-facing description of a construction failure, for the log.
fn describe_build_failure(failure: &BuildFailure) -> String {
    match failure {
        BuildFailure::Unavailable => "updater plugin not registered".to_string(),
        BuildFailure::Provision(read) => read.describe(),
        BuildFailure::Endpoint { endpoint, reason } => {
            format!("endpoint {endpoint} did not parse: {reason}")
        }
        BuildFailure::Plugin(error) => error.to_string(),
    }
}

/// Message key for a failed download or install, phrased so a verification failure
/// never reads like a connection problem.
fn install_key(kind: UpdateFailDto) -> &'static str {
    match kind {
        UpdateFailDto::Transport => "update.install.network",
        UpdateFailDto::Verification => "update.install.signature",
        UpdateFailDto::Unavailable => "update.unavailable",
    }
}

/// Read the lane's current state. Never contacts the network, so the panel, the
/// settings page and the startup banner can all call it as often as they like.
///
/// This is also the command that answers 「为什么没有提示我更新」: a held check is
/// reported with its reason rather than as an empty status, which is the difference
/// between an updater the user trusts and one they assume is broken.
#[tauri::command]
pub(crate) async fn update_status(
    app: AppHandle,
    lane: tauri::State<'_, Lane>,
    request_id: crate::request::RequestId,
) -> Result<UpdateStatusDto, ApiError> {
    // Shell pool: `Lane::status` reads `settings.json` to report the channel and the
    // dismissal, so an "open the panel" read is a disk read like any other shell work.
    let lane = Lane::clone(&lane);
    crate::request::timed("update_status", None, &request_id, move || {
        crate::blocking(move || Ok(lane.status(&app)))
    })
    .await
}

/// Ask the endpoint once.
///
/// `manual` separates the startup check from the panel's 「检查更新」 button; see
/// [`check`] for what a press may and may not override. Both paths return the status
/// rather than an error for "nothing new" — an up-to-date app is the normal answer,
/// and an error would make the panel show a failure state for the most common
/// outcome.
#[tauri::command]
pub(crate) async fn update_check(
    app: AppHandle,
    lane: tauri::State<'_, Lane>,
    manual: Option<bool>,
    request_id: crate::request::RequestId,
) -> Result<UpdateStatusDto, ApiError> {
    let initiated = if manual.unwrap_or(false) {
        appupdate::Initiated::User
    } else {
        appupdate::Initiated::Automatic
    };
    crate::request::timed("update_check", None, &request_id, move || async move {
        lane.check(&app, initiated).await
    })
    .await
}

/// Download the announced update and hold it verified, without applying anything.
///
/// Returns the status so the panel can render 「已下载，等你确认」 from the same call
/// that finished the transfer, instead of racing a progress event against a status
/// read. Failures travel as [`ApiError`] *and* as a `Failed` progress event: the
/// caller that pressed the button needs the rejection, and a second listener (the
/// banner) needs to stop showing a bar that is no longer moving.
#[tauri::command]
pub(crate) async fn update_download(
    app: AppHandle,
    lane: tauri::State<'_, Lane>,
    request_id: crate::request::RequestId,
) -> Result<UpdateStatusDto, ApiError> {
    crate::request::timed("update_download", None, &request_id, move || async move {
        download(app.clone(), Lane::clone(&lane)).await
    })
    .await
}

/// Apply the staged update, as the user's explicit answer to 「安装并重启」.
///
/// `relaunch` asks the *installer* to reopen the app afterwards. It is not a promise
/// that this process survives: on Windows the plugin exits it either way, so the
/// panel must show the install as the final state rather than wait for this call to
/// come back. The staged version has to be named by the caller and is checked against
/// what is actually held, so a stale button cannot install a build the user never saw
/// announced.
#[tauri::command]
pub(crate) async fn update_install(
    app: AppHandle,
    lane: tauri::State<'_, Lane>,
    version: String,
    relaunch: Option<bool>,
    request_id: crate::request::RequestId,
) -> Result<git_core::api::advanced::OkDto, ApiError> {
    let version = version.trim().to_string();
    if version.is_empty() {
        return Err(ApiError::new(
            "update.install.pending",
            "update.install.pending",
        ));
    }
    // Relaunch by default: the alternative — close the app and leave the user to
    // find it again — is only ever the conservative choice, and the dialog that
    // triggers this call asks 「安装并重启」, so the answer it was given is "yes".
    let relaunch = relaunch.unwrap_or(true);
    // The installer blocks and does real filesystem work, so it goes off the async
    // runtime. It stays on the shell pool rather than joining a git lane, and the reason
    // is the drain inside [`install`]: that call stops both lanes on Windows before
    // handing over, so a submission to a lane from here would be refused by the very
    // shutdown this install ordered — and a refusal would be reported as an install
    // failure for an update that was already staged. The two handles are
    // `Clone + Send + 'static` for exactly this reason, which is why the lane is a
    // `Clone` handle over an `Arc` rather than a borrowed resource.
    let lane = Lane::clone(&lane);
    crate::request::timed("update_install", None, &request_id, move || {
        crate::blocking(move || install(&app, &lane, &version, relaunch))
    })
    .await
}

/// 「跳过此版本」 and its undo (DESIGN.md 4.11).
///
/// `version` is the announcement to dismiss; omitting it clears the dismissal. Both
/// travel through the one settings-writer helper rather than a field patch here,
/// because a second writer of `settings.json` would eventually lose either an update
/// dismissal or an appearance change — see [`crate::write_settings_document`].
///
/// The value is trimmed and normalized by `Settings::normalize`, so a republish of the
/// same release under a new build tag stays dismissed. The panel gets the recomputed
/// status back, which is where it reads `dismissedVersion` from and can therefore show
/// 「已跳过 1.5.1 · 撤销」 without a second round trip.
#[tauri::command]
pub(crate) async fn update_dismiss(
    app: AppHandle,
    lane: tauri::State<'_, Lane>,
    version: Option<String>,
    request_id: crate::request::RequestId,
) -> Result<UpdateStatusDto, ApiError> {
    let version = version
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    // Shell pool: this writes `settings.json` and reads it back, and unlike
    // `settings_save` it applies no policy to the router, so no repository is touched
    // and the write lane would be a reservation for a file write.
    let app_for_lane = app.clone();
    let lane = Lane::clone(&lane);
    crate::request::timed("update_dismiss", None, &request_id, move || {
        crate::blocking(move || {
            let mut settings = load_settings();
            settings.software_update.dismissed_version = version;
            // Written before the status is read: the answer has to describe the dismissal
            // the user just asked for, and if the write fails the caller must see the
            // rejection rather than a status that already looks like it took effect.
            crate::write_settings_document(&mut settings)?;
            Ok(lane.status_from(&app_for_lane, settings.software_update))
        })
    })
    .await
}

/// Read the settings document for the update lane.
///
/// The update commands need two fields of the settings and must not become a second
/// owner of `settings.json`, so an unreadable document is treated as "defaults" —
/// which is the narrow-safe direction: defaults are automatic checks on the stable
/// channel with nothing dismissed, and the panel re-reads through `settings_load`
/// for everything it displays or edits. Editing any of it — including 「跳过此版本」 —
/// goes through `write_settings_document`, so there is exactly one writer.
fn load_settings() -> git_core::settings::Settings {
    let path = crate::config_path();
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| git_core::settings::Settings::load(&text).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_with(updater: Option<serde_json::Value>) -> tauri::utils::config::Config {
        let json = match updater {
            Some(value) => format!(
                "{{\"identifier\":\"top.keiskei.git-desktop\",\"plugins\":{{\"updater\":{}}}}}",
                value
            ),
            None => "{\"identifier\":\"top.keiskei.git-desktop\"}".to_string(),
        };
        serde_json::from_str(&json).expect("minimal config parses")
    }

    const KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk=";

    #[test]
    fn an_unprovisioned_build_is_reported_not_faked() {
        let config = config_with(None);
        assert_eq!(
            provision::from_config(&config),
            provision::Read::MissingPubkey
        );
        // The description is what a user reads in the settings panel, so it must
        // name the fact rather than blame the network.
        assert!(provision::Read::MissingPubkey
            .describe()
            .contains("signing key"));
    }

    #[test]
    fn a_key_without_an_endpoint_is_a_different_mistake() {
        let config = config_with(Some(serde_json::json!({ "pubkey": KEY })));
        assert_eq!(
            provision::from_config(&config),
            provision::Read::MissingEndpoints
        );
    }

    #[test]
    fn whitespace_and_empty_endpoints_do_not_count_as_configured() {
        let config = config_with(Some(serde_json::json!({
            "pubkey": KEY,
            "endpoints": ["  ", ""],
        })));
        assert_eq!(
            provision::from_config(&config),
            provision::Read::MissingEndpoints,
            "a whitespace-only endpoint would send a request to an empty URL"
        );
    }

    #[test]
    fn a_blank_key_is_not_a_key() {
        let config = config_with(Some(serde_json::json!({
            "pubkey": "   ",
            "endpoints": ["https://updates.example.invalid/{{target}}.json"],
        })));
        assert_eq!(
            provision::from_config(&config),
            provision::Read::MissingPubkey
        );
    }

    #[test]
    fn a_ready_lane_keeps_endpoints_verbatim() {
        let endpoint =
            "https://updates.example.invalid/{{target}}/{{arch}}/{{current_version}}.json";
        let config = config_with(Some(serde_json::json!({
            "pubkey": KEY,
            "endpoints": [endpoint],
        })));
        let read = provision::from_config(&config);
        let provision::Read::Ready(provisioned) = read else {
            panic!("expected a ready lane, got {read:?}");
        };
        // Verbatim, with the double braces intact: the plugin expands them. A
        // pre-substituted URL here would pin the target at compile time and make a
        // cross-architecture manifest unreachable.
        assert_eq!(provisioned.endpoints, vec![endpoint.to_string()]);
        assert_eq!(provisioned.pubkey, KEY);
    }

    #[test]
    fn a_plain_http_endpoint_is_rejected_at_provisioning() {
        let config = config_with(Some(serde_json::json!({
            "pubkey": KEY,
            "endpoints": ["http://updates.example.invalid/latest.json"],
        })));
        let read = provision::from_config(&config);
        let provision::Read::Invalid { reason, .. } = &read else {
            panic!("plain http must not provision a code-delivery lane, got {read:?}");
        };
        assert!(reason.contains("https"), "reason names the fix: {reason}");
    }

    #[test]
    fn a_typo_in_a_placeholder_is_reported_with_the_name() {
        let config = config_with(Some(serde_json::json!({
            "pubkey": KEY,
            "endpoints": ["https://u.example.invalid/{{curent_version}}.json"],
        })));
        let read = provision::from_config(&config);
        let provision::Read::Invalid { endpoint, reason } = &read else {
            panic!("a placeholder the plugin will not expand must fail here, got {read:?}");
        };
        assert!(endpoint.contains("curent_version"));
        assert!(reason.contains("curent_version"), "reason: {reason}");
    }

    #[test]
    fn the_first_bad_endpoint_is_the_one_reported() {
        let config = config_with(Some(serde_json::json!({
            "pubkey": KEY,
            "endpoints": [
                "https://good.example.invalid/latest.json",
                "http://bad.example.invalid/latest.json",
            ],
        })));
        let provision::Read::Invalid { endpoint, .. } = provision::from_config(&config) else {
            panic!("expected the invalid endpoint");
        };
        assert!(endpoint.contains("bad"), "reported {endpoint}");
    }

    #[test]
    fn the_odometer_round_trips_and_survives_a_future_schema() {
        let dir = std::env::temp_dir().join(format!("ai-git-odometer-{}", std::process::id()));
        let state = OdometerState::load(dir.clone());
        assert_eq!(state.last_attempt(), None);
        let stamp = state.begin_attempt();
        assert!(stamp > 0);
        // Reload from disk: the throttle has to outlive the process, or a user who
        // restarts twice a day checks twice a day.
        let reloaded = OdometerState::load(dir.clone());
        assert_eq!(reloaded.last_attempt(), Some(stamp));

        std::fs::write(
            dir.join(ODOMETER_FILE),
            r#"{"schemaVersion":99,"lastAttempt":1,"lastSeen":"9.9.9"}"#,
        )
        .expect("write odometer");
        let from_future = OdometerState::load(dir.clone());
        assert_eq!(
            from_future.last_attempt(),
            None,
            "a document from a newer version is not ours to interpret"
        );

        std::fs::write(dir.join(ODOMETER_FILE), "{ not json").expect("write garbage");
        let corrupt = OdometerState::load(dir.clone());
        assert_eq!(corrupt.last_attempt(), None);
        // A corrupt file must still be writable: the lane keeps working and the
        // next check re-establishes the odometer.
        corrupt.begin_attempt();
        assert!(OdometerState::load(dir.clone()).last_attempt().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_seen_version_is_recorded_without_losing_the_attempt_stamp() {
        let dir = std::env::temp_dir().join(format!("ai-git-odometer-seen-{}", std::process::id()));
        let state = OdometerState::load(dir.clone());
        let stamp = state.begin_attempt();
        state.record_seen(Some("1.5.0".to_string()));
        let reloaded = OdometerState::load(dir.clone());
        assert_eq!(reloaded.last_attempt(), Some(stamp));
        assert_eq!(reloaded.last_seen().as_deref(), Some("1.5.0"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failure_vocabulary_separates_distrust_from_bad_wifi() {
        let signature = tauri_plugin_updater::Error::SignedVersionMismatch {
            signed: "1.4.0".into(),
            announced: "1.5.0".into(),
        };
        assert_eq!(check_failure(&signature), "update.check.signature");
        assert_eq!(failure_kind(&signature), UpdateFailDto::Verification);
        let network = tauri_plugin_updater::Error::Network("connection reset".into());
        assert_eq!(check_failure(&network), "update.check.network");
        assert_eq!(failure_kind(&network), UpdateFailDto::Transport);
        // An endpoint that never answers for this platform must not read as
        // "you are up to date" — that is the silent failure this lane refuses.
        let missing = tauri_plugin_updater::Error::TargetNotFound("windows-x86_64".into());
        assert_eq!(check_failure(&missing), "update.check.target_missing");
        assert_eq!(failure_kind(&missing), UpdateFailDto::Unavailable);
    }

    #[test]
    fn the_wire_delivery_covers_every_domain_mode() {
        assert_eq!(DeliveryDto::from(Delivery::InApp), DeliveryDto::InApp);
        assert_eq!(
            DeliveryDto::from(Delivery::SystemPackage),
            DeliveryDto::SystemPackage
        );
        assert_eq!(
            DeliveryDto::from(Delivery::PlatformUnsupported),
            DeliveryDto::PlatformUnsupported
        );
        assert_eq!(
            DeliveryDto::from(Delivery::NotProvisioned),
            DeliveryDto::NotProvisioned
        );
    }

    #[test]
    fn the_channel_rule_applies_to_the_version_comparator() {
        // The comparator is the last line of the channel promise, so pin its rule
        // against the domain predicate it delegates to.
        assert!(appupdate::channel_accepts(Channel::Stable, "1.5.0"));
        assert!(!appupdate::channel_accepts(Channel::Stable, "1.5.0-beta.1"));
        assert!(appupdate::channel_accepts(Channel::Beta, "1.5.0-beta.1"));
        assert!(!appupdate::is_upgrade("1.5.0", "1.5.0"));
        assert!(!appupdate::is_upgrade("1.5.0", "1.4.9"));
        assert!(appupdate::is_upgrade("1.5.0", "1.5.1"));
    }
}
