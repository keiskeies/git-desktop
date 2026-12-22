//! The one place that decides whether a spawned git may use its own file-system watcher.
//!
//! ## Why this module exists
//!
//! DESIGN.md 4.4 (4.4 「增量刷新」) promises that `git status` becomes a *check* rather than a
//! scan, and the 反模式 list names the opposite shape (DESIGN.md 反模式 「不轮询 `git status`；
//! 用监听 + fsmonitor」). The app already has its own event source ([`crate::app::watcher`]),
//! which decides *when* to refresh; this module is about the other half — whether the refresh
//! itself walks the worktree. Those are two different watchers, and the difference between them
//! is the whole cost of this feature: enabling git's daemon adds one `git.exe` per opened
//! repository (`.tmp/r81n-daemon.log`), which no cleverness in the app's own watcher avoids.
//!
//! Measured on git 2.56.0.windows.2, one status-shaped spawn per arm, medians of nine
//! interleaved repeats:
//!
//! | shape | baseline | watcher on | source |
//! |---|---|---|---|
//! | 20 000 tracked / 5 000 untracked, clean | 78.4 ms | 39.1 ms (−50.1%) | `.tmp/r81k-attribute.log` |
//! | same tree, one new file | 79.1 ms | 40.6 ms (−48.2%) | `.tmp/r81k-attribute.log` |
//! | 100 files | 10.4 ms | 9.8 ms (−5.8%) | `.tmp/r81l-crossover.log` |
//! | 20 000 files | 90.1 ms | 54.5 ms (−39.5%) | `.tmp/r81l-crossover.log` |
//! | the app's `--ignored` status | 95.4 ms | 67.0 ms (−29.8%) | `.tmp/r81o-summary.log` |
//! | the app's `--ignore-submodules=none` status | 67.9 ms | 40.8 ms (−39.9%) | `.tmp/r81o-summary.log` |
//! | `git submodule status` | 420.9 ms | 419.0 ms (+0.4%) | `.tmp/r81o-summary.log` |
//!
//! Every row is a *system-git* spawn, and the app's hot change list is not one of them — which is
//! why [`WATCHLANE_BY_DEFAULT`] is `false`. The table answers "what does turning this on buy the
//! spawns that really happen", not "should it ship enabled".
//!
//! The last row is why the enable is per-argv rather than global: `submodule status` walks child
//! repositories, and the parent's token covers none of them. The probe reported its 10.9% sample
//! spread against a 0.4% median as *unresolved* rather than as a win, and an unresolved number is
//! not a reason to change an argv.
//!
//! ## Why there is no repository-size threshold
//!
//! The same argument as [`crate::domain::commitgraph`]'s 「Why there is no repository-size
//! threshold」: the price (one process, per repository) and the saving (a scan avoided, per
//! status, growing with the tree) do not share a variable, so repository size cancels out of the
//! comparison. `.tmp/r81l-crossover.log` ran the sizes anyway — 100, 500, 1000, 2000, 5000,
//! 10000, 20000 files — and found no crossover: the worst arm is −5.8% at 100 files, inside the
//! process floor's own noise, and every larger tree is a larger win. A threshold would be a
//! number with nothing under it.
//!
//! What *is* gated is capability and spelling, both established at runtime ([`Capability`],
//! [`BOOLEAN_FLOOR_MAJOR`]).
//!
//! ## The split between the two types here
//!
//! [`WatchPolicy`] is the app's answer — one user setting plus the version floor — and it is
//! global, so it is cloned into every session exactly like
//! [`crate::domain::hooks::HookPolicy`]. [`Capability`] is a *repository* fact and lives with the
//! per-repository lane that measures it. Keeping them apart is what makes a settings save reach
//! an already-open repository (shared cell) while a repository's measurement stays private to
//! that repository, and it means neither side can answer for the other.
//!
//! ## What the switch is not
//!
//! It is not a sandbox. A repository that names a hook script in `core.fsmonitor` is classified
//! as executable configuration by the trust audit (DESIGN.md 2.13.2, [`crate::domain::trust`]);
//! this module decides what value git sees. The two must not be collapsed: a repository the
//! audit calls safe may still carry a watcher the user never started, and a repository the audit
//! restricts still has to get an answer from `git status`.
//!
//! [`crate::app::watcher`]: crate::app::watcher

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;

/// The answer for a policy nobody has configured yet: **do not** ask git to watch.
///
/// This is the opposite of what the module's measurement table first suggested, and the
/// reversal is the whole point of this constant — the table measures *system-git*
/// `status`, and this app does not run system git for the change list.
///
/// The change list is built by the in-process gix lane (`main.rs` installs
/// [`crate::adapters::gix::GixRepo`] as the primary reader and
/// [`RepoSession::merged_changes`] calls `self.read.status()` with no fallback). gix reads
/// the `FSMN` index extension but never consumes it: `gix_index::Index::fs_monitor` has no
/// caller in `gix-index`, `gix`, `gix-status` or `gix-dir`, and `gix::index::Entry` models no
/// worktree-clean flag, so gix re-stats every entry whether or not a watcher token is
/// present. The `−50.1%` row above therefore describes a spawn the app does not make on the
/// hot path. The one status the daemon does accelerate in this app is the on-demand
/// 「忽略的文件」 panel, which is a CLI spawn (`--ignored`, −29.8%) and is opened
/// deliberately, not on a timer.
///
/// So the honest comparison for the default is: one `git fsmonitor--daemon` process per
/// opened repository that does not exit by itself (`.tmp/r81n-daemon.log`) — ten open repos,
/// ten processes — against a saving that reaches no timed read. For software a user leaves
/// running all day, that is not a default; it is an opt-in for someone who opens the ignored
/// view on very large trees and wants it faster. The `true` mechanism stays fully wired so
/// that user can turn it on, and DESIGN.md 4.4's 「核对而非扫描」 still holds — it is simply
/// delivered by gix's own stat cache plus this app's event watcher
/// ([`crate::app::watcher`]), not by a spawned daemon.
///
/// What stays **on regardless of this constant** is the neutralising half
/// ([`WatchPolicy::status_env`], the off branch): every CLI spawn gets `core.fsmonitor=false`
/// so a cloned repository cannot run a hook during an unprompted `status` (the GitSpawn
/// class, DESIGN.md 2.13.2). That mitigation is a security property, not a performance one,
/// and `false` here does not weaken it — it *is* the value the neutralising branch injects.
///
/// The cost of the opt-in is stated in the settings UI rather than hidden here: with the
/// switch on, each opened repository runs one `git fsmonitor--daemon` process, which is why
/// the repository's lane stops a watcher it started on close ([`FSMONITOR_STOP_ARGV`]).
///
/// [`RepoSession::merged_changes`]: crate::app::session::RepoSession::merged_changes
pub const WATCHLANE_BY_DEFAULT: bool = false;

/// The baseline is an opt-out (see the derivation above): compile-time pin, so
/// the settings-side assertion and the test-side one cannot drift apart.
const _: () = assert!(!WATCHLANE_BY_DEFAULT);

/// Lowest git version whose `core.fsmonitor` understands a boolean value.
///
/// From git-config's own text, not from a rounded guess: 「Git versions 2.35.1 and prior will not
/// understand the boolean values and will consider the "true" or "false" values as hook pathnames
/// to be invoked. … Git versions prior to 2.26 … will silently assume there were no changes to
/// report (no scan), so status commands may report incomplete results.」 So below 2.36 the
/// injection buys nothing (2.26–2.35.1 fall back to a full scan anyway) and below 2.26 it is worse
/// than doing nothing: `false` becomes a pathname git cannot spawn, and the documented pre-2.26
/// answer to that is *an empty status with rc 0*. That last shape is the one failure in this
/// feature area that destroys work silently — the Changes badge would say clean while files are
/// modified — so the floor is enforced rather than assumed.
///
/// The app's own support floor is 2.30 ([`MIN_GIT_MINOR`]), so this is a strictly narrower gate
/// inside the supported range, and repositories on 2.30–2.35 stay fully functional: they simply
/// get git's own full scan, exactly as they do today.
///
/// [`MIN_GIT_MINOR`]: crate::adapters::cli::MIN_GIT_MINOR
pub const BOOLEAN_FLOOR_MAJOR: u32 = 2;
pub const BOOLEAN_FLOOR_MINOR: u32 = 36;

/// Whether a git version understands `core.fsmonitor=true` / `=false` as booleans.
pub fn understands_boolean_option(major: u32, minor: u32) -> bool {
    major > BOOLEAN_FLOOR_MAJOR || (major == BOOLEAN_FLOOR_MAJOR && minor >= BOOLEAN_FLOOR_MINOR)
}

/// The config key both injections write, and the two values.
///
/// Kept as separate constants rather than pre-joined strings because the lanes pass this pair
/// through git's *environment* channel (`GIT_CONFIG_COUNT` / `GIT_CONFIG_KEY_n` /
/// `GIT_CONFIG_VALUE_n`) rather than as `-c`, so key and value are separate slots and a joined
/// `"core.fsmonitor=true"` would have to be split again at every call site. The env channel was
/// measured equivalent to `-c` for this key (`.tmp/r81m-correct.log`, and
/// `.tmp/r81q2-neutralise.log` §0 which asserts the channel is alive before believing any
/// negative below it).
pub const FSMONITOR_CONFIG_KEY: &str = "core.fsmonitor";
pub const FSMONITOR_VALUE_WATCH: &str = "true";
pub const FSMONITOR_VALUE_PLAIN: &str = "false";

/// Reads whether a watcher is running for this repository. One spawn per repository per session.
pub const FSMONITOR_STATUS_ARGV: [&str; 2] = ["fsmonitor--daemon", "status"];

/// Ends the daemon this app started, run from the repository it serves.
///
/// Run *from the repository* rather than with a path argument because the verb takes none:
/// measured, the running daemon's command line is the entire string
/// `git fsmonitor--daemon run --detach --ipc-threads=8` with no repository in it
/// (`.tmp/r81p2-handles.log`), so a process cannot be found by path and `stop` has to be asked
/// of the repository. Consequences, both measured in that same log:
///
/// * Deleting a repository folder out from under its daemon takes the daemon with it, so an
///   unclean exit does not leak.
/// * **Renaming** the folder does not: the daemon keeps serving the old path and nothing on this
///   machine can point back at it. This app stops what it started from the path it knows and
///   leaves such an orphan alone rather than killing every `git.exe` on the box to tidy up.
pub const FSMONITOR_STOP_ARGV: [&str; 2] = ["fsmonitor--daemon", "stop"];

/// Whether a watcher is running for one repository, as far as this app has measured.
///
/// Four states because the honest answer to "is anything watching?" is not a bool, and the arms
/// behave differently:
///
/// * [`Capability::Unknown`] — nothing has asked yet. This is the state of every repository on its
///   first read, because the probe runs off the read path. With the switch on it still gets the
///   ask: `.tmp/r81u-probe.log` measured that injecting the value on an unmeasured local
///   repository is harmless and self-sufficient, so being unmeasured is not a reason to withhold
///   the speed-up. What it does *not* get is ownership — see [`CapabilityCell::take_ownership`].
/// * [`Capability::Watching`] — a daemon is watching this repository, which means this app did not
///   start it and must not stop it. With the switch on it still gets the value, because the
///   injection is a measured no-op there; with the switch off it gets the neutralisation, because
///   that half is a security mitigation rather than a performance choice.
/// * [`Capability::NotWatching`] — measured, and nothing is watching. Asking starts the daemon on
///   that status, which makes this app its owner (see [`FSMONITOR_STOP_ARGV`]); that is the one
///   fact this state contributes beyond [`Capability::Unknown`].
/// * [`Capability::Unmeasurable`] — the question was asked and git gave no answer this app could
///   take at its word for: the probe could not spawn, or printed neither sentence. The ask is
///   withheld for the rest of the session and the probe is not retried, because retrying per
///   status pays a spawn for an answer that is not going to change while the repository is open.
///   This is deliberately **not** folded into [`Capability::NotWatching`]: guessing "nothing is
///   watching" would hand a network share `true` on every status, and git's answer there is a
///   warning per call — `warning: remote repository '//localhost/D$/…' is incompatible with
///   fsmonitor` (`.tmp/r81o-lanesites/r81o-safety2.log`, `c2-flag`; the same log's `c2-plain`
///   proves the change list itself is identical either way).
///
/// This is the only state with the switch **on** that answers "inject nothing" ([`WatchPolicy::status_env`]).
/// With the switch off the state is not consulted at all: that half injects
/// [`FSMONITOR_VALUE_PLAIN`] whatever it says, because it is a security mitigation and a mitigation
/// that waits for a measurement is not a mitigation.
///
/// There is deliberately **no** version or platform table here. git's documentation states the
/// daemon's availability as a property of the *platform* (「currently available only on a limited
/// set of supported platforms」) and of the repository (network mounts refuse unless
/// `fsmonitor.allowRemote` is set), and it refuses silently — so the only reliable question is
/// the one the probe asks. The version is checked separately because there the question is not
/// whether the daemon exists but whether the *spelling* is safe ([`BOOLEAN_FLOOR_MAJOR`] carries
/// that derivation).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    /// No observation yet.
    Unknown,
    /// A watcher is running for this repository right now.
    Watching,
    /// Measured: nothing is watching this repository.
    NotWatching,
    /// The probe ran and produced no interpretable answer.
    Unmeasurable,
}

/// Cell encoding: two bits, with `0b00` meaning "nothing measured yet" so a zero-initialised cell
/// needs no seeding.
const STATE_UNKNOWN: u8 = 0b00;
const STATE_WATCHING: u8 = 0b01;
const STATE_NOT_WATCHING: u8 = 0b10;
const STATE_UNMEASURABLE: u8 = 0b11;

/// One repository's watcher measurement, held by the lane that serves that repository.
///
/// Separate from [`WatchPolicy`] on purpose: the setting is global and changes when the user
/// saves the settings panel, the measurement belongs to one repository and changes when a daemon
/// starts or stops. A single type carrying both would have to be per-repository (measurements
/// are) or global (settings are), and either choice makes one of the two wrong.
///
/// Cloning shares the measurement, which is what a lane that hands a handle to a background
/// probe needs.
#[derive(Clone)]
pub struct CapabilityCell {
    state: Arc<AtomicU8>,
    /// Whether a probe is in flight, so that two lanes serving the same repository pay at most one
    /// spawn. Kept *out* of `state` because `state` is a four-value code and an in-flight flag is a
    /// second, orthogonal question: mixing them is what makes a cell report "watching" for a
    /// repository that is merely being asked.
    probing: Arc<AtomicBool>,
    /// Whether *this app* started the daemon, so that only what we started is stopped.
    started_by_us: Arc<AtomicBool>,
}

impl Default for CapabilityCell {
    fn default() -> Self {
        Self::new()
    }
}

impl CapabilityCell {
    /// An unmeasured repository.
    pub fn new() -> Self {
        Self {
            state: Arc::new(AtomicU8::new(STATE_UNKNOWN)),
            probing: Arc::new(AtomicBool::new(false)),
            started_by_us: Arc::new(AtomicBool::new(false)),
        }
    }

    /// What this app currently believes about this repository.
    ///
    /// Decoded by equality rather than by masking: the states are two-bit codes, so `0b11`
    /// ([`Capability::Unmeasurable`]) satisfies any single-bit test and a mask-based read would
    /// report it as [`Capability::Watching`] — the one misreading that would suppress the
    /// neutralisation on a repository whose watcher cannot be queried.
    pub fn get(&self) -> Capability {
        match self.state.load(Ordering::Relaxed) {
            STATE_WATCHING => Capability::Watching,
            STATE_NOT_WATCHING => Capability::NotWatching,
            STATE_UNMEASURABLE => Capability::Unmeasurable,
            _ => Capability::Unknown,
        }
    }

    /// Records one probe answer and releases the in-flight claim.
    ///
    /// The answer is recorded once and not retried per status, because it costs a spawn and does
    /// not change while the repository is open. A repository on an unsupported platform, or on a
    /// git predating the daemon, settles on [`Capability::NotWatching`] and stays there.
    ///
    /// A network share is the one case where the classification is a judgment rather than a
    /// reading, and the honest position is that this app has not measured what git prints for
    /// `fsmonitor--daemon status` on a UNC path (`.tmp/r81u-probe.log` lists it as untested: no
    /// share in the sandbox). What *is* measured bounds the consequence, which is why shipping
    /// either classification is acceptable: on a whitelisted UNC repository, being asked for a
    /// watcher prints `warning: remote repository '//localhost/D$/…' is incompatible with
    /// fsmonitor` per read, and the status answer itself is unaffected — `.tmp/r81o-lanesites/r81o-safety2.log`
    /// `c2-plain` and `c2-flag` have the same 89 600 bytes and the same `sha256_16` with and
    /// without the ask. So a share classified `NotWatching` costs warning noise on each read; one
    /// classified `Unmeasurable` costs the speed-up. Neither costs a correct change list, which is
    /// the only thing in this feature area that could destroy work.
    pub fn record_observation(&self, watching: bool) {
        self.state.store(
            if watching {
                STATE_WATCHING
            } else {
                STATE_NOT_WATCHING
            },
            Ordering::Relaxed,
        );
        self.probing.store(false, Ordering::Relaxed);
    }

    /// Records that the probe ran and git gave no answer this app could trust.
    pub fn record_unmeasurable(&self) {
        self.state.store(STATE_UNMEASURABLE, Ordering::Relaxed);
        self.probing.store(false, Ordering::Relaxed);
    }

    /// Claims the right to ask this repository the question, succeeding for exactly one caller.
    ///
    /// One extra spawn per repository per session is the honest price, and it is paid once, not per
    /// read: the claim also stops two lanes that share a repository — the CLI read lane and the
    /// submodule walk — from asking the same question twice.
    ///
    /// What the answer is *for* changed when the enable half stopped waiting on it
    /// ([`WatchPolicy::status_env`]): the probe no longer decides whether to inject, because
    /// `.tmp/r81u-probe.log` measured that injecting is safe unmeasured. It remains load-bearing
    /// for two things the injection cannot answer — whether a refusal-shaped answer means the
    /// ask should be withheld ([`Capability::Unmeasurable`]), and whether this app is the daemon's
    /// owner. It therefore runs **before the first status this lane serves**, inline, once per
    /// repository open: measured at ≈7–8 ms (`.tmp/r81u-probe.log`, and independent of repository
    /// size — 7.2 ms on the small fixture against 7.0 ms on the 20 000-file one), which is the
    /// price of making the observation in the state the app itself caused rather than one it merely
    /// arrived at. Asking afterwards cannot distinguish "a daemon an IDE started" from "the daemon
    /// our own first injected read started", and guessing wrong in that direction means closing a
    /// tab switches off somebody else's watcher.
    pub fn claim_probe(&self) -> bool {
        !self.probing.swap(true, Ordering::Relaxed)
    }

    /// Releases a probe that never reached [`Self::record_observation`], so a later read may ask
    /// again.
    ///
    /// Without this a repository is stranded by a single transient failure — a spawn refused by the
    /// operating system, a process table full — which would be indistinguishable from a
    /// permanently unsupported platform. Reaching a *recorded* answer also clears the claim, so
    /// calling this on a completed probe is a no-op rather than a licence to re-spawn: the answer
    /// is what stops the next caller, not the flag.
    pub fn release_probe(&self) {
        if self.state.load(Ordering::Relaxed) == STATE_UNKNOWN {
            self.probing.store(false, Ordering::Relaxed);
        }
    }

    /// Whether a probe is currently in flight, for a caller that would rather not wait.
    pub fn probe_in_flight(&self) -> bool {
        self.probing.load(Ordering::Relaxed)
    }

    /// Records that a status this app ran started the daemon, so closing the repository stops it.
    ///
    /// Ownership matters because the alternative is worse than the leak it prevents. If this app
    /// stopped a watcher it did not start, closing a tab would switch off a watcher the user's
    /// IDE or command line is relying on — an effect in someone else's session caused by ours.
    ///
    /// With the enable half injecting blindly, "did we start it" is *derived* rather than guessed:
    /// a daemon that exists but was not started by this app can only have been started by someone
    /// else, so `Watching` recorded **before** any injected status of ours has run is exactly the
    /// case where ownership stays unset, and a repository that was `NotWatching` and is `Watching`
    /// afterwards is exactly the case where it is set. The probe's placement before the first
    /// injected status ([`Self::claim_probe`]) is what makes the two cases distinguishable; a probe
    /// that runs afterwards finds `Watching` on a repository whose daemon it started itself, and
    /// then the only safe reading is to leave the daemon running — a leak, never a foreign kill.
    pub fn mark_started_by_us(&self) {
        self.started_by_us.store(true, Ordering::Relaxed);
    }

    /// Whether this repository's daemon has to be stopped on close, and clearing the claim.
    ///
    /// Consumes the flag rather than reading it: the stop is asked for once per start, so a
    /// close path that runs twice (tab close, then app quit) cannot double-stop, and a repository
    /// that is reopened re-measures from [`Capability::Unknown`] and re-earns the claim.
    pub fn take_ownership(&self) -> bool {
        self.started_by_us.swap(false, Ordering::Relaxed)
    }
}

/// The shared cell a [`WatchPolicy`] hands out and every lane holds a handle to.
type PolicyCell = Arc<AtomicBool>;

/// The app's answer to "may a spawned git use its own file-system watcher".
///
/// Two views over one [`PolicyCell`], mirroring [`crate::domain::hooks::HookPolicy`]: the cell is
/// written by the router on startup and on every settings save, and read by a lane at spawn time.
/// A snapshot taken at open time would make the switch apply only to repositories opened
/// afterwards, which is not what the setting's own text claims.
#[derive(Clone)]
pub struct WatchPolicy {
    setting: PolicyCell,
    /// Whether the git this policy was built for understands the boolean spelling — a **snapshot**.
    ///
    /// Read only by [`Self::status_env`], and through it by the settings panel's two wording
    /// methods, where a snapshot is the right shape: the panel describes the machine as the app
    /// last probed it. It is deliberately *not* what the spawn decision is built from, because the
    /// spawn path must answer about the executable it is about to run, and `settings.git.git_path`
    /// can be changed at any moment while every existing lane shares one `GitProgram` handle
    /// ([`crate::adapters::cli::current_program`]). A cached `true` describing a since-replaced
    /// executable would inject a spelling the running git reads as a hook pathname — below 2.26
    /// git's documented answer to that is an empty status with rc 0, which is precisely the failure
    /// [`BOOLEAN_FLOOR_MAJOR`] exists to make impossible. So a lane builds its injection through
    /// [`Self::status_env_for`], passing the version it measured for *this* executable, and the
    /// snapshot can never be the reason a command runs with a spelling it cannot parse.
    ///
    /// `false` means *unverified*, not "too old": an un-attached lane injects nothing at all, i.e.
    /// behaves exactly as it did before this feature.
    ///
    /// [`crate::adapters::cli::current_program`]: crate::adapters::cli::current_program
    boolean_safe: bool,
    /// The answer for a policy nobody configured, kept beside the rules it belongs to.
    fallback: bool,
}

impl WatchPolicy {
    /// A cell that answers `fallback` until something sets it, with the version floor unverified.
    pub fn with_default(fallback: bool) -> Self {
        Self {
            setting: Arc::new(AtomicBool::new(fallback)),
            boolean_safe: false,
            fallback,
        }
    }

    /// A policy that has been told which git it is talking to.
    ///
    /// Separate from [`Self::with_default`] so that "the version has been checked" is visible at
    /// the call site rather than assumed: a policy built through the other constructors answers
    /// "inject nothing", which is the safe reading of a policy that never said. The version stored
    /// here is the panel-facing snapshot — see [`Self::status_env_for`] for why a spawning lane
    /// re-derives it instead.
    pub fn with_git_version(fallback: bool, major: u32, minor: u32) -> Self {
        Self {
            setting: Arc::new(AtomicBool::new(fallback)),
            boolean_safe: understands_boolean_option(major, minor),
            fallback,
        }
    }

    /// The baseline answer this app starts with: [`WATCHLANE_BY_DEFAULT`].
    ///
    /// Lives in `domain` rather than `settings` for the layering reason recorded on
    /// [`crate::domain::hooks::HookPolicy::with_settings_default`]: settings depends on domain,
    /// never the reverse, so a lane needing the baseline must not reach upward for it.
    pub fn with_settings_default() -> Self {
        Self::with_default(WATCHLANE_BY_DEFAULT)
    }

    /// The baseline answer, narrowed by the git version actually found on this machine.
    pub fn with_settings_default_and_version(major: u32, minor: u32) -> Self {
        Self::with_git_version(WATCHLANE_BY_DEFAULT, major, minor)
    }

    /// A policy whose setting cannot change, for a test that wants one answer and wants the fact
    /// visible in its own text rather than in a shared default.
    pub fn fixed(enabled: bool) -> Self {
        Self::with_default(enabled)
    }

    /// The answer used when the cell was never written — for the settings panel's "is this the
    /// default" affordance and for tests, never as a spawn-time fallback.
    pub fn fallback(&self) -> bool {
        self.fallback
    }

    /// Installs the global answer, called wherever the 「Git 文件监听」 setting is applied, so
    /// the router's cell and every lane's handle cannot drift.
    pub fn set_setting(&self, enabled: bool) {
        self.setting.store(enabled, Ordering::Relaxed);
    }

    /// Reads the global setting. Use [`Self::status_env`] for anything about to spawn.
    pub fn setting(&self) -> bool {
        self.setting.load(Ordering::Relaxed)
    }

    /// Whether the user's answer differs from the documented baseline, for the settings panel's
    /// affordance. Reads the global cell only — "did the user change this" is not a
    /// per-repository question — and reports `false` while the version floor blocks the switch,
    /// because showing 「已修改」 for a switch that cannot take effect is a lie about state.
    pub fn setting_is_custom(&self) -> bool {
        self.boolean_safe && self.setting() != self.fallback
    }

    /// Whether the switch can have any effect on this machine at all, for the settings panel's
    /// explanation line.
    pub fn is_effective(&self) -> bool {
        self.boolean_safe
    }

    /// The pair for a spawn, built from the git version that spawn is about to use.
    ///
    /// Same rules as [`Self::status_env`], with the version supplied per call rather than read from
    /// the snapshot — see [`Self::boolean_safe`] for why that distinction is a correctness property
    /// and not a style preference. The CLI lane already resolves its executable through
    /// [`crate::adapters::cli::probe_cached`], whose `Option<String>` version is `None` precisely
    /// when the executable could not be run or did not answer in a parseable way; an unknown
    /// version means "not understood", which is the same `None` answer as an old one, for the same
    /// reason.
    ///
    /// [`crate::adapters::cli::probe_cached`]: crate::adapters::cli::probe_cached
    pub fn status_env_for(
        &self,
        major: u32,
        minor: u32,
        capability: Capability,
    ) -> Option<(&'static str, &'static str)> {
        self.decision(understands_boolean_option(major, minor), capability)
    }

    /// The environment pair a status-shaped spawn should inject, or `None` for no injection, using
    /// the version this policy was built with.
    ///
    /// The two settings values are not symmetric, and the asymmetry is the whole design.
    ///
    /// **Off injects [`FSMONITOR_VALUE_PLAIN`] unconditionally**, in every capability state, with
    /// no probe and no exception. It is the only way the read honours the switch at all: a
    /// repository whose watcher was started by the user's IDE keeps running whatever this app
    /// thinks, and `false` is what stops *our* reads from depending on it. It is also the
    /// vendor-recommended mitigation for the class of bug where a cloned repository names a script
    /// in its own `core.fsmonitor` and git spawns it during `git status` — a read this app starts
    /// unprompted. `.tmp/r81q2-neutralise.log` §1 proves such a hook really runs with nothing
    /// injected, §2 proves `false` silences it while `status` / `diff` / `ls-files` / `log` /
    /// `rev-parse` all still answer correctly, §4 proves nothing writes through
    /// (`local=[./fmon.sh]` unchanged while `effective=[true]`), and `.tmp/r81r-brokenhook.log`
    /// shows a repository whose hook cannot spawn, exits 7, or prints rubbish degrades to a full
    /// scan and still reports every change — so on this git the injection is a security measure,
    /// not a correctness fix, and is presented as such. Being unconditional is what makes the
    /// mitigation usable at all: a neutralisation that waits on a probe is a neutralisation that
    /// does not happen on the reads before the probe.
    ///
    /// **On asks for [`FSMONITOR_VALUE_WATCH`] on every read except one state**, and the reason it
    /// can is a measurement, not a hope. Because enabling happens by injecting through the
    /// environment and this design deliberately never writes the key into the repository
    /// (`.tmp/r81q2-neutralise.log` §4: `local=[./fmon.sh]` unchanged), the only way *our* read
    /// consults a watcher is by injecting on *that* read — a repository whose own config has no
    /// `core.fsmonitor` key will not consult a live daemon just because one exists. `.tmp/r81u-probe.log`
    /// measures the consequences of asking unconditionally on a local repository: on a repository
    /// already watched, injecting `true` versus nothing is byte-identical (390 B stdout, empty
    /// stderr, indistinguishable timing); on an unwatched one it starts exactly one daemon (0→1→1,
    /// same PID on a double inject); the spawn lands synchronously inside read #1 for ≈18 ms
    /// size-independent and then repays — watched reads on the large fixture run 22–27 ms against a
    /// 56 ms never-watched scan. So the ask is safe to make before any probe has run, and `Unknown`
    /// is not a reason to withhold a speed-up the user switched on. That is why the enable half no
    /// longer waits on the probe: a switch that only bites after an off-path measurement is a switch
    /// that is inert on the reads the user is actually waiting for.
    ///
    /// The single state that answers `None` with the switch on is [`Capability::Unmeasurable`] — the
    /// repository gave no answer this app could take at its word for. The concrete shape is a
    /// network share: being asked for a watcher git refuses prints
    /// `warning: remote repository '//localhost/D$/…' is incompatible with fsmonitor`
    /// (`.tmp/r81o-lanesites/r81o-safety2.log`, `c2-flag`), and the app has not measured what that
    /// refusal looks like for the *question* (`fsmonitor--daemon status` on a UNC path is listed
    /// untested in `.tmp/r81u-probe.log`). Declining there costs the speed-up on a repository that
    /// could not have used it; guessing would instead put a warning on the user's reads for a
    /// benefit git has said it will not provide.
    ///
    /// Ownership is not decided here. The probe, run once per repository open off the read path,
    /// is what lets [`CapabilityCell::take_ownership`] stop only a daemon this app caused; a read
    /// that injects while the state is still `Unknown` takes the speed-up and claims nothing —
    /// leaving a
    /// possibly-foreign daemon running is the status quo, never a regression.
    ///
    /// A git that does not understand the boolean answers `None` in both settings, because below
    /// 2.36 the value is read as a pathname and below 2.26 the documented answer to an unspawnable
    /// pathname is an empty status that exits 0 ([`BOOLEAN_FLOOR_MAJOR`]).
    pub fn status_env(&self, capability: Capability) -> Option<(&'static str, &'static str)> {
        self.decision(self.boolean_safe, capability)
    }

    /// The one place the two settings values are read, so the two public entry points above cannot
    /// drift into two tables.
    fn decision(
        &self,
        boolean_safe: bool,
        capability: Capability,
    ) -> Option<(&'static str, &'static str)> {
        if !boolean_safe {
            return None;
        }
        if !self.setting() {
            return Some((FSMONITOR_CONFIG_KEY, FSMONITOR_VALUE_PLAIN));
        }
        match capability {
            Capability::Unmeasurable => None,
            Capability::Unknown | Capability::NotWatching | Capability::Watching => {
                Some((FSMONITOR_CONFIG_KEY, FSMONITOR_VALUE_WATCH))
            }
        }
    }
}

/// Expands config pairs into git's *environment* channel.
///
/// The channel is `GIT_CONFIG_COUNT` plus `GIT_CONFIG_KEY_n` / `GIT_CONFIG_VALUE_n`, and it is
/// used instead of a leading `-c` for one reason: the three status argvs this is applied to are
/// built as fixed `&str` arrays at the call sites, and a `-c` prefix would turn each of them into
/// an owned `Vec` assembled per spawn — the same shape [`crate::domain::argv`] exists to avoid.
/// Measured equivalent to `-c` for this key (`.tmp/r81m-correct.log`), and
/// `.tmp/r81q2-neutralise.log` §0 proves the channel reaches git at all before any negative result
/// in that file is believed.
///
/// Empty input yields an empty vector, so a caller can pass the result straight to a spawn without
/// a branch.
pub fn config_env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut env = Vec::with_capacity(pairs.len() * 3);
    for (index, (key, value)) in pairs.iter().enumerate() {
        env.push((format!("GIT_CONFIG_KEY_{index}"), (*key).to_string()));
        env.push((format!("GIT_CONFIG_VALUE_{index}"), (*value).to_string()));
    }
    if !pairs.is_empty() {
        env.push(("GIT_CONFIG_COUNT".to_string(), pairs.len().to_string()));
    }
    env
}

/// Reads a `git fsmonitor--daemon status` answer that says the watcher is **not** running.
///
/// The negative is matched as positively as the positive because the two are different facts: a
/// repository the app failed to ask about must not be recorded as "nothing is watching" (see
/// [`Capability::Unmeasurable`]). Captured on git 2.56.0.windows.2 in `.tmp/r81s-str`:
/// `fsmonitor-daemon is not watching '<path>'`, rc 1.
pub fn daemon_reports_not_watching(text: &str) -> bool {
    text.to_ascii_lowercase()
        .contains("fsmonitor-daemon is not watching ")
}

/// Reads a `git fsmonitor--daemon status` answer that says the watcher **is** running for this
/// repository.
///
/// Matched on the full phrase rather than on the word "watching", against the two answers git
/// actually prints (captured on git 2.56.0.windows.2 in `.tmp/r81s-str`):
///
/// ```text
/// fsmonitor-daemon is watching 'D:/…/repo'          rc 0
/// fsmonitor-daemon is not watching 'D:/…/repo'      rc 1
/// ```
///
/// A substring test on `is watching` happens to be safe against the negative sentence, but the
/// `fsmonitor-daemon ` prefix is what makes it safe rather than accidentally so: the same helper
/// must not answer `true` for git's unknown-command line
/// (`git: 'fsmonitor--bogus' is not a git command.`), for a warning, or for a repository folder
/// named after the phrase. Case-insensitive because the message is git's own and git localises;
/// the spawn helper already forces `LC_ALL=C`, so in practice this reads English.
pub fn daemon_reports_watching(text: &str) -> bool {
    text.to_ascii_lowercase()
        .contains("fsmonitor-daemon is watching ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_matches_the_design_baseline() {
        // The baseline is an opt-out (see the constant's derivation): the daemon reaches no timed
        // read because the hot change list is the gix lane, which ignores the watcher token, so
        // shipping `true` would start one non-exiting daemon per open repo for nothing. This asserts
        // the pinned value rather than a literal so the settings-side assertion and this one cannot
        // drift apart; the pinned value itself is asserted by the compile-time pin
        // next to the constant. The neutralising spawn branch is independent of it
        // and stays on either way.
        assert!(!WatchPolicy::with_settings_default().setting());
        // Version unverified, so nothing is custom and nothing is effective yet.
        assert!(!WatchPolicy::with_settings_default().setting_is_custom());
        assert!(!WatchPolicy::with_settings_default().is_effective());
    }

    #[test]
    fn boolean_floor_is_the_documented_boundary() {
        // The derivation quotes 「2.35.1 and prior」, so 2.35 is out and 2.36 is in — not a
        // rounded 2.35 or 2.40.
        assert!(!understands_boolean_option(2, 25));
        assert!(!understands_boolean_option(2, 26));
        assert!(!understands_boolean_option(2, 30));
        assert!(!understands_boolean_option(2, 35));
        assert!(understands_boolean_option(2, 36));
        assert!(understands_boolean_option(2, 56));
        assert!(understands_boolean_option(3, 0));
    }

    #[test]
    fn an_unverified_git_version_injects_nothing() {
        // The floor protects against a spelling git reinterprets as a pathname, so a policy that
        // was never told the version must behave as it did before the feature existed.
        let policy = WatchPolicy::fixed(true);
        assert_eq!(policy.status_env(Capability::NotWatching), None);
        assert_eq!(policy.status_env(Capability::Watching), None);
        assert_eq!(policy.status_env(Capability::Unknown), None);
    }

    #[test]
    fn measured_repo_with_the_switch_on_asks_for_the_daemon() {
        let policy = WatchPolicy::with_git_version(true, 2, 56);
        assert_eq!(
            policy.status_env(Capability::NotWatching),
            Some((FSMONITOR_CONFIG_KEY, FSMONITOR_VALUE_WATCH))
        );
        assert!(policy.is_effective());
    }

    #[test]
    fn the_switch_on_asks_before_the_probe_returns() {
        // The enable half is blind by design: `.tmp/r81u-probe.log` proves injecting `true` is
        // byte-identical on a repository already watched and starts exactly one daemon on an
        // unwatched one, so an unmeasured repository is not a reason to withhold the speed-up the
        // user switched on. `Unknown` and `Watching` both get the ask; `Watching` gets it because
        // the injection is a no-op there, and the probe's only remaining job is to record
        // ownership, not to gate the read.
        let on = WatchPolicy::with_git_version(true, 2, 56);
        for capability in [
            Capability::Unknown,
            Capability::NotWatching,
            Capability::Watching,
        ] {
            assert_eq!(
                on.status_env(capability),
                Some((FSMONITOR_CONFIG_KEY, FSMONITOR_VALUE_WATCH)),
                "the on answer must hold for {capability:?}"
            );
        }
    }

    #[test]
    fn the_switch_on_declines_on_a_repository_git_refuses_to_watch() {
        // The one exclusion. `.tmp/r81o-lanesites/r81o-safety2.log` `c2-flag` is the concrete
        // shape: on a UNC repository, being asked for a watcher prints
        // `warning: remote repository '//localhost/D$/…' is incompatible with fsmonitor` — twice
        // for that one status, because the repository and its vendored submodule are each asked.
        // Declining costs the speed-up on a repository git has already refused; guessing would cost
        // the user a warning per read.
        let on = WatchPolicy::with_git_version(true, 2, 56);
        assert_eq!(on.status_env(Capability::Unmeasurable), None);
    }

    #[test]
    fn the_switch_off_neutralises_in_every_capability_state() {
        // The off answer must not depend on a measurement, or the mitigation is absent on every
        // read before the probe — which is every read of a repository the user is judging by its
        // Changes badge. This is the asymmetry between the two settings values, so it is asserted
        // state by state rather than in one representative arm. Note the contrast with the on half:
        // off is unconditional because it is a security mitigation; on keeps exactly one
        // measured-downside exclusion.
        let off = WatchPolicy::with_git_version(false, 2, 56);
        for capability in [
            Capability::Unknown,
            Capability::Watching,
            Capability::NotWatching,
            Capability::Unmeasurable,
        ] {
            assert_eq!(
                off.status_env(capability),
                Some((FSMONITOR_CONFIG_KEY, FSMONITOR_VALUE_PLAIN)),
                "the off answer must hold for {capability:?}"
            );
        }
    }

    #[test]
    fn old_git_with_the_switch_on_injects_nothing() {
        // 2.30 is supported for everything else this app does; it simply never gets the boolean.
        let on = WatchPolicy::with_git_version(true, 2, 30);
        assert_eq!(on.status_env(Capability::NotWatching), None);
        // And the panel must not claim the user's answer is anything other than the baseline.
        assert!(!on.is_effective());
        assert!(!on.setting_is_custom());
        let off = WatchPolicy::with_git_version(false, 2, 30);
        assert_eq!(off.status_env(Capability::NotWatching), None);
    }

    #[test]
    fn the_spawn_entry_point_uses_the_version_it_is_handed() {
        // Two directions, because the reason this method exists is that a policy's own snapshot can
        // be wrong in either. A policy built before any git was probed still injects once the caller
        // names a new enough executable; and a policy snapshotted against a new executable refuses
        // once the caller names the older one it is actually about to spawn — which is what happens
        // when `settings.git.git_path` changes under an already-open lane.
        let unverified = WatchPolicy::with_default(true);
        assert_eq!(
            unverified.status_env_for(2, 56, Capability::Unknown),
            Some((FSMONITOR_CONFIG_KEY, FSMONITOR_VALUE_WATCH))
        );
        assert_eq!(unverified.status_env(Capability::Unknown), None);
        let snapshotted_new = WatchPolicy::with_git_version(true, 2, 56);
        assert_eq!(
            snapshotted_new.status_env_for(2, 30, Capability::Unknown),
            None
        );
        // The off half follows the same version rule, because the spelling is the risk on both
        // values: below 2.36 `false` is a pathname, and below 2.26 an unspawnable pathname is the
        // documented empty-status-with-rc-0 answer.
        let off = WatchPolicy::with_git_version(false, 2, 56);
        assert_eq!(
            off.status_env(Capability::Unknown),
            Some((FSMONITOR_CONFIG_KEY, FSMONITOR_VALUE_PLAIN))
        );
        assert_eq!(off.status_env_for(2, 26, Capability::Unknown), None);
    }

    #[test]
    fn a_repo_already_watched_takes_the_no_op_ask_and_the_off_answer() {
        // On: `.tmp/r81u-probe.log` §Q2 measured that injecting `true` on a repository git is
        // already watching is byte-identical to injecting nothing, so the ask is a harmless no-op
        // and there is no branch here. The state still matters — it tells the probe this app did
        // not start the daemon, so `take_ownership` stays false and a tab close never stops a
        // watcher an IDE owns.
        let on = WatchPolicy::with_git_version(true, 2, 56);
        assert_eq!(
            on.status_env(Capability::Watching),
            Some((FSMONITOR_CONFIG_KEY, FSMONITOR_VALUE_WATCH))
        );
        // Off: the watcher is git's own binary, so neutralising it buys no *security* — but the
        // user's switch says our reads must not depend on it, and a repository that names a hook
        // script never measures as Watching, so this arm is a healthy external watcher. The
        // answer is still `false`, and the cost it pays (a full scan) is stated in the settings
        // text rather than hidden here.
        let off = WatchPolicy::with_git_version(false, 2, 56);
        assert_eq!(
            off.status_env(Capability::Watching),
            Some((FSMONITOR_CONFIG_KEY, FSMONITOR_VALUE_PLAIN))
        );
    }

    #[test]
    fn capability_starts_unmeasured() {
        // A default of NotWatching here would change every repository's first read, so the
        // pre-feature answer must be the initial state.
        let cell = CapabilityCell::new();
        assert_eq!(cell.get(), Capability::Unknown);
        assert!(!cell.take_ownership());
    }

    /// Unmeasurable stays unmeasurable forever, and the flag goes with it: a repository whose
    /// question cannot be answered must not be asked again on every read.
    #[test]
    fn unmeasurable_is_sticky() {
        let cell = CapabilityCell::new();
        assert!(cell.claim_probe());
        cell.record_unmeasurable();
        assert_eq!(cell.get(), Capability::Unmeasurable);
        assert!(!cell.probe_in_flight());
        // A release after an answer must not reopen the question.
        cell.release_probe();
        assert_eq!(cell.get(), Capability::Unmeasurable);
    }

    #[test]
    fn probe_is_claimed_by_exactly_one_caller() {
        let cell = CapabilityCell::new();
        assert!(cell.claim_probe());
        // A second status on the same repository must not spawn a second probe, and claiming must
        // not itself change the answer.
        assert!(!cell.claim_probe());
        assert!(cell.probe_in_flight());
        assert_eq!(cell.get(), Capability::Unknown);
    }

    #[test]
    fn release_probe_restores_the_right_to_measure() {
        // Without this the repository is stranded in "in flight" forever after one failed spawn,
        // which is indistinguishable from a permanently unsupported platform.
        let cell = CapabilityCell::new();
        assert!(cell.claim_probe());
        cell.release_probe();
        assert!(!cell.probe_in_flight());
        assert!(cell.claim_probe());
        assert_eq!(cell.get(), Capability::Unknown);
    }

    #[test]
    fn release_probe_never_reopens_an_answered_repository() {
        let cell = CapabilityCell::new();
        cell.release_probe();
        cell.record_observation(true);
        cell.release_probe();
        cell.release_probe();
        assert_eq!(cell.get(), Capability::Watching);
        // The answer, not the flag, is what stops a re-probe; a caller that respects the answer
        // never gets here, so the flag staying down is enough.
        assert!(!cell.probe_in_flight());
    }

    #[test]
    fn observation_clears_the_in_flight_flag() {
        let cell = CapabilityCell::new();
        assert!(cell.claim_probe());
        cell.record_observation(false);
        assert_eq!(cell.get(), Capability::NotWatching);
        assert!(!cell.probe_in_flight());
    }

    #[test]
    fn ownership_is_taken_once() {
        let cell = CapabilityCell::new();
        cell.mark_started_by_us();
        assert!(cell.take_ownership());
        // Tab close then app quit must not ask git to stop a daemon twice.
        assert!(!cell.take_ownership());
        // A daemon the app never started is never stopped: the user's own watcher, or an IDE's,
        // would otherwise switch off because a tab closed.
        let foreign = CapabilityCell::new();
        foreign.record_observation(true);
        assert!(!foreign.take_ownership());
    }

    #[test]
    fn setting_changes_reach_a_held_policy() {
        // The cell is shared, so a settings save must change the answer an already-open lane
        // gives — that aliasing is why the lane holds a policy rather than a bool. Started from
        // `true` explicitly rather than from the shipped baseline: this test is about aliasing, and
        // pinning it to WATCHLANE_BY_DEFAULT would make it fail every time the baseline is retuned.
        let policy = WatchPolicy::with_git_version(true, 2, 56);
        let lane = policy.clone();
        assert_eq!(
            lane.status_env(Capability::NotWatching),
            Some(("core.fsmonitor", "true"))
        );
        policy.set_setting(false);
        assert_eq!(
            lane.status_env(Capability::NotWatching),
            Some(("core.fsmonitor", "false"))
        );
        assert!(policy.setting_is_custom());
        policy.set_setting(true);
        assert!(!policy.setting_is_custom());
    }

    #[test]
    fn watching_answer_needs_the_whole_phrase() {
        assert!(daemon_reports_watching(
            "fsmonitor-daemon is watching 'D:/repo/work'\n"
        ));
        // The real negative answer, and the shapes that must not read as positive.
        assert!(!daemon_reports_watching(
            "fsmonitor-daemon is not watching 'D:/repo/work'\n"
        ));
        assert!(!daemon_reports_watching(""));
        assert!(!daemon_reports_watching(
            "warning: Empty last update token."
        ));
        assert!(!daemon_reports_watching(
            "git: 'fsmonitor--bogus' is not a git command. See 'git --help'."
        ));
        assert!(!daemon_reports_watching(
            "fatal: not a git repository (or any of the parent directories)"
        ));
    }

    #[test]
    fn reading_localised_output_does_not_panic() {
        // The helper is reached with bytes from another process, and a non-ASCII path inside the
        // quoted part of git's own message is ordinary data.
        assert!(daemon_reports_watching(
            "fsmonitor-daemon is watching 'D:/项目/仓库'\n"
        ));
    }

    #[test]
    fn a_negative_answer_is_not_read_as_no_answer() {
        // Both halves matter: recording `NotWatching` is what unlocks the enable half of
        // `status_env`, so a helper that cannot tell "not watching" from "I could not ask"
        // permanently leaves the watcher off on an eligible repository.
        assert!(daemon_reports_not_watching(
            "fsmonitor-daemon is not watching 'D:/repo/work'\n"
        ));
        assert!(!daemon_reports_not_watching(
            "fsmonitor-daemon is watching 'D:/repo/work'\n"
        ));
        assert!(!daemon_reports_not_watching(""));
        assert!(!daemon_reports_not_watching(
            "warning: remote repository '//localhost/D$/share/repo' is incompatible with fsmonitor"
        ));
        assert!(!daemon_reports_not_watching(
            "git: 'fsmonitor--bogus' is not a git command. See 'git --help'."
        ));
        // The two helpers must be mutually exclusive on git's own two answers, or a caller that
        // asks both could record a repository as both watched and not watched.
        for text in [
            "fsmonitor-daemon is watching 'D:/repo/work'\n",
            "fsmonitor-daemon is not watching 'D:/repo/work'\n",
        ] {
            assert!(
                daemon_reports_watching(text) != daemon_reports_not_watching(text),
                "{text}"
            );
        }
    }

    #[test]
    fn config_env_numbers_from_zero_and_counts_the_pairs() {
        // git's channel is positional: COUNT selects how many KEY_n/VALUE_n it reads, so an
        // off-by-one either drops the last pair or makes git read an unset key as an empty value.
        let env = config_env(&[(FSMONITOR_CONFIG_KEY, FSMONITOR_VALUE_PLAIN)]);
        assert_eq!(
            env,
            vec![
                ("GIT_CONFIG_KEY_0".to_string(), "core.fsmonitor".to_string()),
                ("GIT_CONFIG_VALUE_0".to_string(), "false".to_string()),
                ("GIT_CONFIG_COUNT".to_string(), "1".to_string()),
            ]
        );
        // Two pairs, because a numbering bug is invisible in a single-pair test: if the index never
        // advanced, git would read KEY_0/VALUE_0 plus COUNT=2 and treat the missing KEY_1 as an
        // empty key name — a wrong answer, not an error. The two pairs reuse this module's own
        // constants rather than inventing a second config key the app never injects.
        let two = config_env(&[
            (FSMONITOR_CONFIG_KEY, FSMONITOR_VALUE_WATCH),
            (FSMONITOR_CONFIG_KEY, FSMONITOR_VALUE_PLAIN),
        ]);
        assert_eq!(two.len(), 5);
        assert_eq!(two[2].0, "GIT_CONFIG_KEY_1");
        assert_eq!(two[3].0, "GIT_CONFIG_VALUE_1");
        assert!(two.iter().any(|(k, v)| k == "GIT_CONFIG_COUNT" && v == "2"));
    }

    #[test]
    fn empty_config_env_emits_no_count_at_all() {
        // An empty input must produce an empty vector, not `GIT_CONFIG_COUNT=0`: the caller passes
        // this straight to a spawn, and every state except "no injection" is represented by the
        // absence of the channel. Writing an explicit zero would also be a second, redundant way
        // to say the same thing — one that a future reader would have to prove equivalent.
        assert!(config_env(&[]).is_empty());
    }

    #[test]
    fn injected_values_are_the_two_documented_boolean_words() {
        // Not a free-form pair: git's text names exactly these two, and any other spelling turns
        // the value back into a pathname.
        assert_eq!(FSMONITOR_CONFIG_KEY, "core.fsmonitor");
        assert_eq!(FSMONITOR_VALUE_WATCH, "true");
        assert_eq!(FSMONITOR_VALUE_PLAIN, "false");
    }
}
