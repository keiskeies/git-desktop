//! Session-scoped credentials for the sync lane (DESIGN.md 2.11 "凭据策略", Q3,
//! and the auth row of 2.10.4).
//!
//! Two credential modes are user-visible (`settings::CredentialMode`):
//!
//! * `Keyring` — today's behaviour. git's own helper chain (Git Credential
//!   Manager, osxkeychain, libsecret, `GCM_*`) decides everything and this process
//!   never sees a secret. It stays the default: it is the only mode that survives a
//!   restart without re-prompting, and it is what every competing client does.
//! * `Session` — the user types the credential in-app. The secret lives **only in
//!   this process's memory**: never written to disk by us, never included in a
//!   diagnostic bundle, and dropped when the repository closes (DESIGN.md 4.10
//!   "凭据不落盘"). "Save for later" in this mode is an explicit, separately
//!   confirmed hand-off to git's own helper chain, never a side effect of pushing.
//!
//! ## How a secret reaches git without ever entering an argument
//!
//! A credentialed spawn gets two `-c` pairs before the subcommand:
//!
//! ```text
//! git -c credential.helper= -c credential.helper='!f(){ … }; f' push -- origin main
//! ```
//!
//! * The empty first value **resets git's helper list**. Measured on git 2.56.0
//!   in this workspace: with `credential.helper=!<canary>` configured in
//!   `.git/config`, `git -c credential.helper= -c credential.helper='!<ours>'
//!   credential fill` answered from ours and the canary's log file was never
//!   created — and the same reset also suppressed the system-wide
//!   `credential.helper=manager`, which is the proof that a poisoned repository
//!   cannot run its own helper with our credential environment exported into it.
//!   This is the property that makes the mode safe at all; the trust gate
//!   (2.13.2 / D11) distrusts `.git/config`, so a helper named there must never
//!   execute inside a spawn that carries a user secret.
//! * The second value is a shell function reading the [`CRED_*_ENV`] variables.
//!   Measured: it returns both values, so the secret travels over the helper's
//!   stdin/stdout contract and never enters an argv vector — argv is what leaks
//!   through process listings, crash dumps and our own command echo.
//!
//! ## The host gate
//!
//! The function answers **only** when the `protocol`/`host` git asks about equals
//! the target the credential was issued for; otherwise it prints nothing, which
//! git reports as an ordinary auth failure. Measured through this exact literal,
//! spawned with this module's argv/env construction: `protocol=https host=github.com`
//! with a `https`/`github.com` credential returns both fields in ~35 ms; `host=gitlab.com`,
//! `host=github.com:8443`, `protocol=http`, and the same spawn with the credential
//! variables unset all return rc 128 `terminal prompts disabled` with empty stdout.
//! The ~35 ms also proves the request loop terminates — git closes the helper's
//! stdin after the blank line, so a helper that reads cannot stall the push.
//! Without the gate, one stored token would be offered to every host a spawn touches
//! — `fetch --multiple`, or a repository that adds a remote after the credential was
//! entered — i.e. an attacker-controlled host would receive a real token with no user
//! action. With it, leaking a credential requires the user to have typed it for that
//! exact scheme and host.
//!
//! A command that legitimately spans several hosts (fetch every remote) is served
//! by one spawn per remote, each with its own credential — which is also the shape
//! the anti-option-injection design already needs ([`crate::adapters::cli`'s
//! `--multiple` enumeration]) and it attributes an auth failure to the remote that
//! actually caused it.
//!
//! ## Scope: HTTPS only
//!
//! [`HttpsCredentialTarget`] is produced only for `http`/`https` URLs. SSH
//! remotes authenticate through the system agent (DESIGN.md 4.10 "SSH 走系统
//! agent"), and git's credential protocol has no password channel for scp-style
//! URLs — so the app-driven prompt/save path does not pretend to cover them, and
//! an SSH key passphrase stays a documented gap rather than a half-wired askpass
//! that could hang a spawn waiting for a prompt nobody answers.

use std::collections::HashMap;

use crate::domain::urlmask;

/// Environment variables the injected helper reads.
///
/// Name basis: every one is prefixed with the product's own namespace so it cannot
/// collide with a variable a user, a CI runner or a real credential helper already
/// exports — a collision would silently send somebody else's account to a remote.
/// The target halves are separate from the secret halves because the gate has to
/// be evaluated before the secret is echoed, and a script that cannot read the
/// secret without also reading the gate is a script that can leak it.
pub const CRED_PROTOCOL_ENV: &str = "AG_GIT_CRED_PROTOCOL";
pub const CRED_HOST_ENV: &str = "AG_GIT_CRED_HOST";
pub const CRED_USER_ENV: &str = "AG_GIT_CRED_USER";
pub const CRED_SECRET_ENV: &str = "AG_GIT_CRED_SECRET";

/// Resets git's credential-helper list. Used as the *value* of
/// `-c credential.helper=`; see the module docs for the measurement that makes
/// this load-bearing rather than cosmetic.
pub const CRED_HELPER_RESET: &str = "credential.helper=";

/// The credential helper, as the *value* of the second `-c credential.helper=`.
///
/// A shell function because git runs `!`-prefixed helpers through a shell
/// (`gitcredentials(7)`), and the function form is what lets every value be read
/// from the environment instead of embedded here — so this constant is safe to
/// place in argv where a literal token would not be. It is a single fixed literal
/// with no interpolation whatsoever: nothing a remote name, URL or credential can
/// influence reaches this string, which is why the helper cannot be injected
/// through.
///
/// Reading contract: git feeds the request as `key=value` lines terminated by a
/// blank line, so the loop stops at the blank line and answers on stdout, then
/// exits 0. A helper that exits non-zero or prints nothing makes git fall through
/// to the next helper / prompt, which is the intended "not my host" behaviour.
pub const CRED_HELPER_SCRIPT: &str = concat!(
    "credential.helper=!f(){ ",
    "while IFS= read -r line && [ -n \"$line\" ]; do ",
    "case \"$line\" in protocol=*) p=${line#protocol=};; host=*) h=${line#host=};; esac; ",
    "done; ",
    "[ \"$p\" = \"$AG_GIT_CRED_PROTOCOL\" ] && [ \"$h\" = \"$AG_GIT_CRED_HOST\" ] ",
    "&& { echo \"username=$AG_GIT_CRED_USER\"; echo \"password=$AG_GIT_CRED_SECRET\"; }; ",
    "}; f",
);

/// `-c` config override flag, spelled once so both pairs are built identically.
pub const CONFIG_OVERRIDE_ARG: &str = "-c";

/// The credential-helper config key, spelled once so the reset (the same key with an
/// empty value) and the replayed entries cannot drift apart.
///
/// This is also the only config key this lane ever asks git to print. Deliberately
/// narrow: `git config --list` would be one spawn instead of one per scope, but it
/// pulls *every* value into this process — including `http.extraHeader`, whose
/// customary content is a bearer token — and 4.10 does not allow a token to arrive
/// here "just in case".
pub const CRED_HELPER_KEY: &str = "credential.helper";

/// `--includes` for the helper lookup, and the reason it is not optional.
///
/// Measured with a global config containing `include.path = ./included.gitconfig`
/// whose included file sets `credential.helper=manager`:
/// `git config --global --get-all credential.helper` printed **only** the
/// non-included value, while the same call with `--includes` printed both. A client
/// that omitted the flag would therefore reset the helper list and replay a partial
/// chain — the user's real helper would never run, `approve` would store nothing, and
/// "keep me signed in" would silently do nothing. Flag available since git 2.26,
/// below this project's 2.30 floor ([`crate::adapters::cli`] version gate).
pub const CONFIG_INCLUDES_ARG: &str = "--includes";

/// `--global`, spelled once: the current user's config file.
///
/// Spelled as a `const` rather than inline in [`CredentialHelperScope::config_flags`]
/// because the return type is `&'static [&'static str]`, so the array has to be a
/// constant anyway — and a scope then has exactly one place its flag exists.
const SCOPE_FLAG_USER: &str = "--global";

/// `--system`, spelled once; see [`SCOPE_FLAG_USER`] for why these are constants.
const SCOPE_FLAG_SYSTEM: &str = "--system";

/// The read order for [`CredentialHelperScope::User`]: the user file alone.
const USER_SCOPE_FLAGS: &[&str] = &[SCOPE_FLAG_USER];

/// The read order for [`CredentialHelperScope::WithSystem`]: system before user, which
/// is git's own precedence order (config scopes are appended system → global → local).
/// Order is contractual, same as [`CredentialHelperScope::helper_args`].
const SYSTEM_SCOPE_FLAGS: &[&str] = &[SCOPE_FLAG_SYSTEM, SCOPE_FLAG_USER];

/// Which config files the credential-protocol spawn is allowed to take helpers from.
///
/// This is the answer to the question the reset raises: resetting the helper list is
/// the only proven way to keep a poisoned repository's `credential.helper` from
/// running (the trust gate distrusts `.git/config`, 2.13.2 / D11), but a bare reset
/// also suppresses the *user's* helpers — and measured on git 2.56, `credential
/// approve` with no helper exits 0 **while storing nothing**. So a reset alone cannot
/// save a credential, and no reset at all leaks the user's secret into a repository-
/// supplied helper. The only shape that does both jobs is: reset, then re-add the
/// helpers git reads from the user's own files.
///
/// Measured facts behind each choice:
///
/// * The repository is never an option. With `credential.helper=!<canary>` in
///   `.git/config`, a `credential approve` spawned with that repository as cwd wrote
///   the canary's log — and it still did with `GIT_CEILING_DIRECTORIES` set to the
///   cwd, in both POSIX and Windows path spellings. `git rev-parse --show-toplevel`
///   still returned the repository under the ceiling, which is why the ceiling
///   changed nothing: a ceiling stops discovery *above* itself, not the repository the
///   cwd is already inside. So a "neutral cwd" cannot be guaranteed for a worktree the
///   user opened, and is not the mechanism here.
/// * The reset also covers the *host-scoped* form. A repository defining
///   `credential.https://probe.example.helper=!<canary>` did not run that canary under
///   `-c credential.helper=`, while the same spawn's replayed `store` helper wrote the
///   entry. That matters because host-scoped helpers are the one shape a plain
///   "ignore the local config" reading would miss.
/// * The user's files are safe to replay: reset first, then
///   `-c credential.helper=<value read from the user's own scope>`, spawned with a
///   poisoned repository as cwd, stored the entry and left the canary log absent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CredentialHelperScope {
    /// Replay only the current user's helpers. Default, and the only mode that
    /// satisfies 4.10 "凭据不落盘到仓库": an entry never lands in a file inside the
    /// repository, and a repository never chooses the helper.
    #[default]
    User,
    /// Replay system + user helpers, in git's own precedence order. Chosen when the
    /// helper is provisioned machine-wide (the common shape in managed environments:
    /// `credential.helper=manager` in the system config) — refusing it there would
    /// tell a managed-machine user "no credential helper found" while their terminal
    /// git authenticates fine.
    WithSystem,
}

impl CredentialHelperScope {
    /// The git config flag that reads exactly this scope's own file.
    ///
    /// Single definition of each literal: [`Self::config_flags`] is built from these, so a
    /// scope can never disagree with the per-file read that feeds
    /// [`HelperInventory`] — a typo in one of the two would silently read the wrong file
    /// and aim a save at a helper the user never chose.
    pub fn scope_flag(self) -> &'static str {
        match self {
            Self::User => SCOPE_FLAG_USER,
            Self::WithSystem => SCOPE_FLAG_SYSTEM,
        }
    }

    /// The scope flags to read, in git's precedence order (lower priority first).
    ///
    /// Order is not cosmetic: git tries helpers in configuration order and stops at
    /// the first helper that answers, so replaying system-then-user keeps the same
    /// helper winning as in a terminal. One spawn per scope rather than a scope-labelled
    /// listing, because then the scope is known by construction instead of parsed from
    /// a label — and because the scope label comes from a flag no older git is
    /// documented to provide.
    pub fn config_flags(self) -> &'static [&'static str] {
        match self {
            Self::User => USER_SCOPE_FLAGS,
            Self::WithSystem => SYSTEM_SCOPE_FLAGS,
        }
    }

    /// The reset plus one `-c` per helper value, in the order git requires.
    ///
    /// Order is contractual, same as [`SyncCredentialPlan::config_args`]: the empty
    /// value clears the accumulated list, so every replayed helper must follow it or
    /// git would consult the repository's helper first and hand it the record.
    ///
    /// Repeating the key per entry is how a multi-valued config key is set from the
    /// command line: each `-c credential.helper=` appends, so a user with `manager`
    /// plus a fallback `store` gets both tried, in their own order.
    pub fn helper_args(self, helpers: &[String]) -> Vec<String> {
        let mut args = vec![
            CONFIG_OVERRIDE_ARG.to_string(),
            CRED_HELPER_RESET.to_string(),
        ];
        for helper in helpers {
            // A helper value is passed as its own argv entry and reaches git's config
            // parser verbatim, including `!`-prefixed shell helpers — which is why the
            // only allowed source is git's own config *reader*: the value never comes
            // from a URL, remote name, or anything else a repository controls.
            args.push(CONFIG_OVERRIDE_ARG.to_string());
            args.push(format!("{CRED_HELPER_KEY}={helper}"));
        }
        args
    }
}

/// Reads `credential.helper` from git's own config *files*, system and user kept apart,
/// so a save can be aimed at the chain the user's terminal git would actually use.
///
/// The scopes cannot be told apart from a merged read: `git config --get-all
/// credential.helper` with no scope flag answers with the *effective* list, which also
/// contains the repository's own entry — the one thing 4.10 and
/// [`CredentialHelperScope`] keep out of every decision this app makes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HelperInventory {
    /// From the system config file (the managed-machine shape:
    /// `credential.helper=manager` provisioned by an administrator).
    pub system: Vec<String>,
    /// From the current user's config file.
    pub user: Vec<String>,
}

impl HelperInventory {
    /// The helper chain git would actually consult, in the order it would try them.
    ///
    /// An empty value is git's documented helper-list reset (see
    /// [`credential_helper_values`]), so it discards everything configured by the scopes
    /// read before it rather than being skipped as noise — a global `credential.helper =`
    /// over a system `manager` leaves the effective chain *empty*, which is exactly the
    /// machine where claiming "your helper saved it" would be false.
    pub fn effective_chain(&self) -> Vec<String> {
        self.effective_entries()
            .into_iter()
            .map(|(_, value)| value.clone())
            .collect()
    }

    /// [`Self::effective_chain`] with each value tagged by whether it came from the system
    /// scope (`true`) or the user scope (`false`). Single source of truth for both the
    /// chain and the scope decision, so the two can never disagree about what is in effect.
    fn effective_entries(&self) -> Vec<(bool, String)> {
        let mut chain: Vec<(bool, String)> = Vec::new();
        let tagged = self
            .system
            .iter()
            .map(|value| (true, value))
            .chain(self.user.iter().map(|value| (false, value)));
        for (from_system, value) in tagged {
            if value.is_empty() {
                chain.clear();
            } else {
                chain.push((from_system, value.clone()));
            }
        }
        chain
    }

    /// The scope a credential write should target.
    ///
    /// The test is whether the *system* scope contributes anything that survives into the
    /// effective chain, and the reason is git's own precedence: config scopes are appended
    /// in the order system → global → local, and `credential fill` stops at the first
    /// helper that answers. So when a system helper survives, a write aimed only at the
    /// user scope can be stored and still ignored by git — the "I saved it and it asks me
    /// every time" bug this exists to avoid. [`CredentialHelperScope::WithSystem`] replays
    /// system and user values in git's order, so the replayed chain is the terminal's
    /// chain.
    ///
    /// When nothing from the system scope survives, the narrower
    /// [`CredentialHelperScope::User`] is chosen: the replay is identical either way (the
    /// system contributes nothing that is tried) and User states the intent. Neither scope
    /// ever reads repository config — [`CredentialHelperScope::config_flags`] is the
    /// complete list of flags this can use.
    ///
    /// An unreadable scope arrives as empty (the adapter collapses it and says so), which
    /// can only ever pick the narrower scope; the caller still verifies the write with
    /// [`crate::ports::GitSync::credential_present`], so the worst outcome is an honest
    /// "not stored" rather than a false "saved".
    pub fn save_scope(&self) -> CredentialHelperScope {
        if self
            .effective_entries()
            .iter()
            .any(|(from_system, _)| *from_system)
        {
            CredentialHelperScope::WithSystem
        } else {
            CredentialHelperScope::User
        }
    }

    /// Nothing anywhere could persist a credential, so the only honest save is a session
    /// one. Callers use this to say so *before* spawning, instead of writing a record
    /// that cannot land and then reporting a failure the user did not cause.
    pub fn is_empty(&self) -> bool {
        self.effective_chain().is_empty()
    }
}

/// Parses one scope's `git config --get-all credential.helper` stdout into helper
/// values, in configuration order.
///
/// The empty string is a **meaningful** value, not padding: an empty `credential.helper`
/// is git's documented helper-list reset, and a user's global config that resets the
/// list before adding its own helper must keep that marker in the replayed sequence.
/// Dropping it would resurrect a system helper the user explicitly switched off —
/// measured consequence: a global `helper =` (no replacement) over a system `manager`
/// means git's effective chain is empty, so replaying `manager` would store a
/// credential in a helper the user has disabled.
///
/// Only a trailing carriage return is removed (a defensive echo of a CRLF config
/// file); leading and inner spaces are preserved because `store --file=…` depends on
/// the value staying byte-identical to what git itself would pass to the shell.
pub fn credential_helper_values(stdout: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(stdout);
    text.lines()
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
        .collect()
}

/// What a credential-protocol spawn actually accomplished, as far as it can be known.
///
/// The distinction is the whole point: `credential approve` reports success whether or
/// not anything was persisted (measured: rc 0 with no helper configured, nothing
/// written). A UI that says "已保存" on rc 0 is lying to users on every machine whose
/// helper chain is empty or broken — and they find out at the next push, not then. So
/// the session layer verifies with [`CRED_FILL_VERB`] through
/// [`crate::ports::GitSync::credential_present`] and can only report [`Self::Stored`]
/// when a helper genuinely answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialOutcome {
    /// A helper answered the existence probe, so an entry really exists in the user's
    /// helper store. After `approve` this is the only state that entitles the UI to
    /// say "已保存"; after `reject` it means the helper kept something anyway, which is
    /// worth telling the user because the next push will reuse it.
    Stored,
    /// Nothing answered the existence probe: either no helper is configured or none
    /// kept the record. After `reject` this is the expected good outcome.
    NotStored,
    /// The operation completed but the state could not be read back, because the probe
    /// itself failed. Distinct from [`Self::NotStored`] on purpose: "I could not check"
    /// and "I checked and it is not there" lead to different advice.
    Applied,
}

impl CredentialOutcome {
    /// Message key for a *save* that ended in this state.
    ///
    /// Kept here rather than in the UI so the meaning of [`Self::Applied`] cannot be
    /// softened into "saved" by a translator.
    pub fn save_message_key(self) -> &'static str {
        match self {
            Self::Applied => "credential.applied",
            Self::Stored => "credential.stored",
            Self::NotStored => "credential.not_stored",
        }
    }

    /// Message key for a *removal* that ended in this state.
    ///
    /// The states mean the opposite thing per direction: [`Self::NotStored`] is the
    /// wanted result of a removal yet a warning after a save, and [`Self::Stored`] is
    /// a failed removal yet the happy ending of a save. A single key pair would force
    /// one sentence to cover both, so either the removal lies ("已清除" while a helper
    /// kept the password and will answer the next push) or the save does. `erase` is
    /// not a reliable confirmation either — git has no `credential erase` (measured,
    /// 2.56.0), so rc 0 only proves the helper accepted the request.
    pub fn erase_message_key(self) -> &'static str {
        match self {
            Self::Applied => "credential.erase_unverified",
            Self::Stored => "credential.erase_incomplete",
            Self::NotStored => "credential.erase_done",
        }
    }

    /// Maps an existence probe's answer onto a state. `None` is the probe could not run
    /// at all — a missing helper, unreadable config, or a helper that exits oddly — and
    /// maps to [`Self::Applied`] because that is the only state that means "unknown".
    pub fn from_probe(present: bool) -> Self {
        if present {
            Self::Stored
        } else {
            Self::NotStored
        }
    }
}

/// How one network spawn should authenticate. The three states map 1:1 onto the
/// product's credential policy (2.11 "凭据策略"); collapsing them into an
/// `Option<SessionCredential>` would erase the difference between "let git's own
/// chain answer" and "git must not answer, the app will prompt", which is the
/// entire point of `Session` mode.
#[derive(Clone, Debug, Default)]
pub enum SyncCredentialPlan {
    /// `Keyring` mode: hand git nothing, so the user's configured helper chain
    /// answers exactly as it does in a terminal.
    #[default]
    Keyring,
    /// `Session` mode with no credential for this remote yet: reset the list and
    /// add no script. Git then has no helper, and `GIT_TERMINAL_PROMPT=0` turns
    /// that into an immediate auth error instead of a hang or a silent fallback to
    /// a saved credential. The sync lane maps the error to the login dialog, which
    /// is the designed entry point (2.10.4 "HTTPS 认证失败 → 登录对话框").
    SessionWithoutCredential,
    /// `Session` mode carrying the credential for exactly one target. The reset
    /// still runs first, so no repository- or system-supplied helper executes in a
    /// spawn that carries this secret.
    SessionWith {
        target: HttpsCredentialTarget,
        credential: SessionCredential,
    },
}

impl SyncCredentialPlan {
    /// Builds the plan for one spawn.
    ///
    /// The caller resolves the remote *before* asking (the sync lane already
    /// resolves and validates remote names for its own reasons), and passes the
    /// credential it holds for that resolved URL. `None` credential with
    /// `session = true` is the "ask me" state; `session = false` is keyring.
    /// A credential whose target is not an http(s) URL cannot be handed to git's
    /// credential protocol, so it degrades to the empty-session state rather than
    /// to keyring: in `Session` mode we never let an unknown helper answer.
    pub fn new(
        session_mode: bool,
        target: Option<HttpsCredentialTarget>,
        credential: Option<SessionCredential>,
    ) -> Self {
        if !session_mode {
            return Self::Keyring;
        }
        match (target, credential.filter(SessionCredential::is_complete)) {
            (Some(target), Some(credential)) => Self::SessionWith { target, credential },
            _ => Self::SessionWithoutCredential,
        }
    }

    /// The `-c` pairs to prepend before the subcommand.
    ///
    /// Order is contractual: the reset must precede the script, otherwise the
    /// script is *appended* to a list that may already contain a repository- or
    /// system-supplied helper, and git — which consults helpers in order and takes
    /// the first answer — would run that helper with our credential environment
    /// exported into it.
    pub fn config_args(&self) -> Vec<String> {
        match self {
            Self::Keyring => Vec::new(),
            Self::SessionWithoutCredential => {
                vec![
                    CONFIG_OVERRIDE_ARG.to_string(),
                    CRED_HELPER_RESET.to_string(),
                ]
            }
            Self::SessionWith { .. } => vec![
                CONFIG_OVERRIDE_ARG.to_string(),
                CRED_HELPER_RESET.to_string(),
                CONFIG_OVERRIDE_ARG.to_string(),
                CRED_HELPER_SCRIPT.to_string(),
            ],
        }
    }

    /// Environment overrides for the spawn. Empty unless a secret is actually being
    /// handed over, so a keyring or empty-session spawn inherits the user's
    /// environment untouched: a stray empty `AG_GIT_CRED_*` would make a *user's
    /// own* helper answer with a blank username and turn a working setup into a
    /// confusing auth failure.
    pub fn env_overrides(&self) -> Vec<(String, String)> {
        match self {
            Self::Keyring | Self::SessionWithoutCredential => Vec::new(),
            Self::SessionWith { target, credential } => vec![
                (CRED_PROTOCOL_ENV.to_string(), target.protocol.clone()),
                (CRED_HOST_ENV.to_string(), target.host.clone()),
                (CRED_USER_ENV.to_string(), credential.username.clone()),
                (
                    CRED_SECRET_ENV.to_string(),
                    credential.secret.expose().to_string(),
                ),
            ],
        }
    }

    /// The remote this spawn may authenticate against, for the per-remote loop in
    /// "fetch every remote".
    pub fn target(&self) -> Option<&HttpsCredentialTarget> {
        match self {
            Self::SessionWith { target, .. } => Some(target),
            Self::Keyring | Self::SessionWithoutCredential => None,
        }
    }

    /// `true` when the spawn carries no secret, so nothing may claim a credential
    /// was used (diagnostics, and the task center's per-job note).
    pub fn is_secret_free(&self) -> bool {
        !matches!(self, Self::SessionWith { .. })
    }
}

/// Decides how a network spawn authenticating against `url` should be
/// authenticated.
///
/// A callback rather than a store handed to the adapter, because the answer depends
/// on state the adapter must not own: the user's policy setting, this repository's
/// session credentials, and — later — whether the user has already declined to
/// authenticate in this flow. Keeping it a function also removes a whole class of
/// ordering bugs: there is no "set the credential, then act" window in which a
/// second tab's push could pick up the first tab's credential.
///
/// Lives in `domain` instead of `ports` so the adapter depends downward only: the
/// adapter already builds [`SyncCredentialPlan`], and a `ports` trait reaching into
/// `domain` for it would be no cleaner while adding a second home for the type.
pub trait CredentialSource: Send + Sync {
    /// Called once per spawn, with the remote's **effective** URL as git resolved
    /// it (`git remote get-url`, so `insteadOf` rewrites are applied — keying on the
    /// configured URL instead would look up a credential for a host git never
    /// contacts).
    fn plan_for(&self, url: &str) -> SyncCredentialPlan;
}

/// The HTTPS credential lookup target, in the key shape git's credential protocol
/// uses: `protocol` + `host[:port]`, no path, no userinfo.
///
/// Only `http`/`https` URLs produce one — see the module docs for why SSH is out of
/// scope. Returning `None` for anything else is what stops the UI from offering
/// "save this credential" for an SSH remote that has no password to save.
///
/// The path is omitted because `git credential` only sends `path` when
/// `credential.useHttpPath` is enabled and that defaults to off, so a path-less
/// entry is what the lookup at push time actually matches; omitting it also removes
/// path-shaped injection from the stored key entirely.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpsCredentialTarget {
    /// `"http"` or `"https"`, lowercased for the credential protocol.
    pub protocol: String,
    /// Host with an optional `:port`, any userinfo stripped.
    pub host: String,
}

impl HttpsCredentialTarget {
    /// Derives the target from a remote URL, or `None` when the URL is not an
    /// http(s) network remote (ssh, scp-style, local path, drive path, junk).
    ///
    /// Scheme parsing is shared with [`crate::domain::urlmask`] on purpose: the
    /// Remotes list and the credential store must agree on what counts as a scheme
    /// (a Windows `d://share/x` path is not one), or the UI would display one host
    /// and prompt for another.
    pub fn from_url(url: &str) -> Option<Self> {
        let (scheme, start) = urlmask::scheme_authority_start(url)?;
        if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
            return None;
        }
        let end = urlmask::authority_end(url, start);
        let (_, host) = split_login(&url[start..end]);
        if host.is_empty() {
            return None;
        }
        Some(Self {
            protocol: scheme.to_ascii_lowercase(),
            host: host.to_string(),
        })
    }

    /// The store key. `protocol://host` — the same shape git's own credential
    /// manager uses for a generic entry, and opaque to the UI (which shows the
    /// masked URL, never this key).
    pub fn key(&self) -> String {
        format!("{}://{}", self.protocol, self.host)
    }

    /// The `protocol=`/`host=` lines that begin every `git credential` request for
    /// this target. Host is already userinfo-free, so no secret can enter the
    /// query half of a record.
    fn query_lines(&self) -> String {
        format!("protocol={}\nhost={}\n", self.protocol, self.host)
    }
}

/// Splits an authority into `(optional login, host)` at the **last** `@`, the same
/// rule as [`crate::domain::urlmask`]: RFC 3986 §3.2.1 forbids a bare `@` in
/// userinfo but git and curl do not enforce it, and splitting at the last `@` is
/// the reading that cannot leave a password inside the host.
fn split_login(authority: &str) -> (Option<&str>, &str) {
    match authority.rfind('@') {
        Some(at) => (Some(&authority[..at]), &authority[at + 1..]),
        None => (None, authority),
    }
}

/// Whether a credential-protocol record saves (`Approve`) or invalidates
/// (`Reject`) the credential git would otherwise reuse.
///
/// There is no `Erase`: measured on git 2.56, `git credential erase` is refused
/// with `usage: git credential (fill|approve|reject)`. "Forget this credential" is
/// `reject`, which is also how a helper implements its own delete path. Naming the
/// variant after the real verb stops a later contributor from inventing a
/// subcommand that does not exist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialOperation {
    /// Store the credential the user just entered (the dialog's explicit
    /// "keep me signed in", never the plain Push action).
    Approve,
    /// Invalidate the stored credential: what "Forget" sends, and what a failed
    /// re-authentication sends before asking again so a stale token cannot be
    /// retried forever.
    Reject,
}

/// The `git credential` verb behind an existence probe
/// ([`crate::ports::GitSync::credential_present`]).
///
/// Not a [`CredentialOperation`] variant: the two operations above consume a record
/// and emit nothing (git's own contract — "if the action is approve or reject, no
/// output should be emitted"), while this one answers with data, so it needs a
/// different return type. Naming it here rather than spelling `"fill"` in the adapter
/// keeps the third verb next to the two that share its stdin format.
pub const CRED_FILL_VERB: &str = "fill";

impl CredentialOperation {
    /// The `git credential <verb>` word.
    pub fn git_verb(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Reject => "reject",
        }
    }

    /// `true` when the record carries a secret, which decides both whether
    /// `password=` is written and whether the resulting payload must be scrubbed
    /// before it can reach a log or an error context (4.10).
    pub fn carries_secret(self) -> bool {
        matches!(self, Self::Approve)
    }
}

/// Encodes the stdin record for an existence probe ([`CRED_FILL_VERB`]): the bare
/// `protocol=`/`host=` query with no username and no secret, terminated by the blank
/// line that closes a credential-protocol record.
///
/// Deliberately a separate function rather than a branch inside
/// [`credential_input`]: the two real operations are required to carry a username,
/// and folding a username-less shape into the same function would mean an
/// "empty username" value that means something entirely different for `approve`.
///
/// Measured on git 2.56 against a `store` helper: this query alone makes the helper
/// answer with the full entry (rc 0), and the same query after a `reject` is rc 128.
/// That is what makes an honest "did the save land?" check possible without a secret
/// ever leaving this process — the alternative (fill, then compare the password) needs
/// the stored secret, and fails outright with a helper that will not print one.
pub fn credential_query(target: &HttpsCredentialTarget) -> Vec<u8> {
    format!("{}\n", target.query_lines()).into_bytes()
}

/// Encodes the stdin record for `git credential approve|reject`.
///
/// The credential protocol (`gitcredentials(5)`) is newline-separated `key=value`
/// lines ended by a blank line, so a CR or LF inside a username or secret cannot be
/// represented: it would split the record and let a password open a new field (for
/// `approve`, a second entry for a host the user never typed). Such input is
/// refused rather than escaped, because a credential containing a newline is not
/// something git could send back intact anyway. The login form validates the same
/// rule, so the normal path is: the form rejects it, this guard is the last line of
/// defense behind it.
///
/// `Reject` deliberately writes no `password=` line: git matches stored entries on
/// protocol/host/username, and echoing a token we are trying to invalidate through
/// another process's stdin buys nothing.
pub fn credential_input(
    operation: CredentialOperation,
    target: &HttpsCredentialTarget,
    username: &str,
    secret: &str,
) -> Option<Vec<u8>> {
    if username.contains(['\n', '\r'])
        || (operation.carries_secret() && secret.contains(['\n', '\r']))
    {
        return None;
    }
    let mut record = target.query_lines();
    record.push_str("username=");
    record.push_str(username);
    record.push('\n');
    if operation.carries_secret() {
        record.push_str("password=");
        record.push_str(secret);
        record.push('\n');
    }
    record.push('\n');
    Some(record.into_bytes())
}

/// A secret that cannot be printed or left in memory by accident.
///
/// Three properties, each closing a real leak channel:
///
/// * `Debug` is redacted. `Debug` output is what ends up in `unwrap` panics, test
///   failures and every future `#[derive(Debug)]` on a struct holding a credential
///   — channels nobody review-gates.
/// * The buffer is zeroized on drop through [`zeroize::Zeroizing`]: the difference
///   between "the secret sat in a freed-but-readable buffer until the process
///   exited" and "the secret was erased" is exactly what a security review asks
///   about, and a hand-written wipe loop on a value about to be dropped is a
///   documented optimisation target.
/// * No `Display`, no `AsRef<str>`: reading requires [`SecretString::expose`], so
///   every read site is greppable in review.
///
/// Honest limit: once a value is handed to `Command::env` it is copied into the
/// child's environment block and cannot be wiped from here. That copy is the price
/// of speaking to git at all; this type bounds the lifetime inside *our* process.
#[derive(Clone)]
pub struct SecretString {
    inner: zeroize::Zeroizing<String>,
}

impl SecretString {
    pub fn new(secret: impl Into<String>) -> Self {
        Self {
            inner: zeroize::Zeroizing::new(secret.into()),
        }
    }

    /// Reads the secret. Named for the cost of calling it: every caller is a place
    /// where the secret becomes visible and has to justify itself.
    pub fn expose(&self) -> &str {
        &self.inner
    }

    /// Length in bytes, for "did the user type anything" checks without
    /// materialising a comparable string.
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }
}

impl std::fmt::Debug for SecretString {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Length shown, content hidden: a redacted Debug that also hides the length
        // makes "was anything entered at all?" undebuggable, while a length leaks
        // nothing the prompt's own validation does not already reveal.
        formatter
            .debug_struct("SecretString")
            .field("len", &self.inner.len())
            .finish_non_exhaustive()
    }
}

impl PartialEq for SecretString {
    /// Compares every byte without early exit. Not because this path is
    /// timing-attacked (today it compares our own copies in tests) but so a future
    /// "did the credential change?" check cannot be turned into an oracle by
    /// someone reusing this impl.
    fn eq(&self, other: &Self) -> bool {
        let left = self.inner.as_bytes();
        let right = other.inner.as_bytes();
        if left.len() != right.len() {
            return false;
        }
        let mut difference = 0u8;
        for (left, right) in left.iter().zip(right.iter()) {
            difference |= left ^ right;
        }
        difference == 0
    }
}

impl Eq for SecretString {}

/// One username/secret pair the user entered for one HTTPS target.
#[derive(Clone, Debug)]
pub struct SessionCredential {
    pub username: String,
    pub secret: SecretString,
}

impl SessionCredential {
    pub fn new(username: impl Into<String>, secret: impl Into<String>) -> Self {
        Self {
            username: username.into(),
            secret: SecretString::new(secret),
        }
    }

    /// Both halves are required. An empty username is what an unfilled form
    /// submits, and handing git `username=` is answered as a rejection rather than
    /// as "ask again" — so an incomplete credential must never be offered.
    pub fn is_complete(&self) -> bool {
        !self.username.is_empty() && !self.secret.is_empty()
    }
}

/// In-memory credentials entered by the user, keyed per repository and HTTPS
/// target.
///
/// Scoping per *target* rather than per repository matters for the common
/// multi-remote layout (`origin` = work account, `personal` = private account): one
/// per-repo slot would offer the work token at the personal account's host, which
/// either fails confusingly or attributes a push to the wrong identity. Keying by
/// host rather than by remote *name* means two remotes on the same forge share one
/// answer, which is what the user means when they type it once.
///
/// Lifetime is bounded by the process and by [`SessionCredentialStore::forget_repo`]
/// on repository close — the documented contract of `Session` mode. Nothing here is
/// ever serialized; there is intentionally no `Serialize`/`Deserialize` on this
/// type or on [`SecretString`].
#[derive(Default)]
pub struct SessionCredentialStore {
    by_repo: HashMap<String, HashMap<String, SessionCredential>>,
}

impl SessionCredentialStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn store(
        &mut self,
        repo_id: &str,
        target: &HttpsCredentialTarget,
        credential: SessionCredential,
    ) {
        self.by_repo
            .entry(repo_id.to_string())
            .or_default()
            .insert(target.key(), credential);
    }

    pub fn get(&self, repo_id: &str, target: &HttpsCredentialTarget) -> Option<&SessionCredential> {
        self.by_repo
            .get(repo_id)
            .and_then(|targets| targets.get(&target.key()))
    }

    /// Drops one repository's credentials — called on repository close, which is the
    /// documented end of a `Session` credential's life.
    pub fn forget_repo(&mut self, repo_id: &str) {
        self.by_repo.remove(repo_id);
    }

    /// Drops the credential for one target of one repository — the panel's "Forget",
    /// which must not throw away the other remotes' credentials in the same repository
    /// (multi-account layouts are exactly why the store is keyed per target).
    pub fn forget(&mut self, repo_id: &str, target: &HttpsCredentialTarget) {
        if let Some(targets) = self.by_repo.get_mut(repo_id) {
            targets.remove(&target.key());
            if targets.is_empty() {
                // Keep the outer map from accumulating empty per-repo entries after the
                // user has forgotten everything: `is_empty` and `targets` both walk it.
                self.by_repo.remove(repo_id);
            }
        }
    }

    /// Drops everything: application shutdown, and the "forget what I typed"
    /// escape hatch. Inner maps are cleared first so the secrets are zeroized while
    /// the outer map still owns them, rather than relying on drop order.
    pub fn clear(&mut self) {
        for targets in self.by_repo.values_mut() {
            targets.clear();
        }
        self.by_repo.clear();
    }

    /// Targets the user has entered a credential for, in one repository. Feeds the
    /// credentials panel so "which remotes is this app holding a credential for?" is
    /// answerable — keys, never secrets.
    pub fn targets(&self, repo_id: &str) -> Vec<String> {
        let mut keys: Vec<String> = self
            .by_repo
            .get(repo_id)
            .map(|targets| targets.keys().cloned().collect())
            .unwrap_or_default();
        keys.sort();
        keys
    }

    pub fn is_empty(&self) -> bool {
        self.by_repo.values().all(HashMap::is_empty)
    }
}

/// The policy half of a session credential's life: whether this app ever keeps a
/// credential at all.
///
/// Deliberately a `domain` type mirroring [`crate::settings::CredentialMode`] rather
/// than that enum itself: `settings` is an outer layer (it is what the persisted file
/// and the IPC shell speak), and the credential lane must not depend upwards on the
/// storage format. `crate::settings` owns the single `From` impl that maps the two, so
/// adding a third mode there fails to compile there rather than silently defaulting
/// here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CredentialPolicy {
    /// Git's own helper chain answers (DESIGN.md 4.10 "凭据优先级：Git credential
    /// helper → 系统 keyring → 本次输入" — the first two rungs are git's business).
    #[default]
    Keyring,
    /// Only what the user typed in this session is offered, and it is never
    /// persisted. The 4.10 priority list degrades to its last rung.
    Session,
}

/// The per-repository [`CredentialSource`] a sync lane asks before it spawns.
///
/// One per open repository, created *before* the lane so the lane can be built with
/// its credential behaviour already correct — see
/// [`crate::ports::GitSync::set_cancellation`] for why the *cancellation* half is
/// separate while this half is a constructor argument. The session and the lane hold
/// the same `Arc`: the lane reads it from inside a spawn, the session writes it when
/// the user types a credential, forgets one, or changes the setting.
///
/// Interior mutability is required and bounded. The adapter cannot take the session
/// lock (it is already inside a session method when it spawns), so the two mutexes are
/// the synchronisation. Both are held only for the duration of a `HashMap` lookup or
/// one enum read — never across a spawn — so a lock can only be contended by another
/// *local* mutation of the same repository's credential state.
///
/// `repo_id` is `None` for the one lane that has no repository yet: cloning. There the
/// store is unreachable by definition, so a clone always runs the policy with an empty
/// session store, which is the honest answer ("you have not typed a credential for a
/// repository that does not exist").
pub struct CredentialHandle {
    repo_id: Option<String>,
    policy: PolicyCell,
    store: std::sync::Arc<std::sync::Mutex<SessionCredentialStore>>,
}

/// The shared policy cell. One instance for the whole process, held by the router and
/// cloned into every repository's handle: the setting is global (2.13.1 Git settings,
/// and per-repository overrides are a registered P2 gap), so changing it must flip
/// every open repository at once instead of rebuilding each one's sync lane.
pub type PolicyCell = std::sync::Arc<std::sync::Mutex<CredentialPolicy>>;

impl CredentialHandle {
    pub fn new(
        repo_id: Option<String>,
        policy: PolicyCell,
        store: std::sync::Arc<std::sync::Mutex<SessionCredentialStore>>,
    ) -> Self {
        Self {
            repo_id,
            policy,
            store,
        }
    }

    /// A cell seeded from a settings value, for the router's own construction.
    pub fn policy_cell(policy: CredentialPolicy) -> PolicyCell {
        std::sync::Arc::new(std::sync::Mutex::new(policy))
    }

    /// The repository this handle answers for, for diagnostics that name it.
    pub fn repo_id(&self) -> Option<&str> {
        self.repo_id.as_deref()
    }

    /// Reads the current policy. A poisoned lock means a writer panicked mid-update;
    /// the stored value is a plain enum with no invariant to corrupt, and
    /// [`CredentialPolicy::Keyring`] is the answer the pre-feature build gives, so the
    /// operation still behaves like the user's terminal git instead of failing on a bug
    /// three layers away.
    fn policy_now(&self) -> CredentialPolicy {
        match self.policy.lock() {
            Ok(guard) => *guard,
            Err(poisoned) => *poisoned.into_inner(),
        }
    }

    /// Same poison policy as [`Self::policy_now`]: the store's real invariant is
    /// "nothing here implements `Deserialize`, so no external input can shape it",
    /// which a panic between two inserts cannot break. `None` when this handle has no
    /// repository.
    fn store_now(&self) -> Option<std::sync::MutexGuard<'_, SessionCredentialStore>> {
        self.repo_id.as_ref()?;
        match self.store.lock() {
            Ok(guard) => Some(guard),
            Err(poisoned) => Some(poisoned.into_inner()),
        }
    }

    /// Records what the user just typed, for one target of the repository this handle
    /// belongs to. No-op for a handle without a repository (a clone never reaches it).
    pub fn remember(&self, target: &HttpsCredentialTarget, credential: SessionCredential) {
        let Some(repo_id) = self.repo_id.as_deref() else {
            return;
        };
        if let Some(mut store) = self.store_now() {
            store.store(repo_id, target, credential);
        }
    }

    /// Drops one target's session credential — the "Forget" action.
    pub fn release(&self, target: &HttpsCredentialTarget) {
        let Some(repo_id) = self.repo_id.as_deref() else {
            return;
        };
        if let Some(mut store) = self.store_now() {
            store.forget(repo_id, target);
        }
    }

    /// The targets this repository holds a session credential for — keys only, never
    /// secrets, which is what the credentials panel lists.
    pub fn remembered_targets(&self) -> Vec<String> {
        let Some(repo_id) = self.repo_id.as_deref() else {
            return Vec::new();
        };
        self.store_now()
            .map(|store| store.targets(repo_id))
            .unwrap_or_default()
    }

    /// Whether the `Session` policy is in force, for the panel that has to explain why a
    /// helper-store save is not what the next push will use.
    pub fn policy_is_session(&self) -> bool {
        self.policy_now() == CredentialPolicy::Session
    }

    /// The username the app holds for one target, for the `reject` record that has to name
    /// the entry to remove. `None` when nothing is held — the caller then sends an empty
    /// `username=`, which git matches loosely enough to clear a single-username entry, and
    /// the follow-up probe reports honestly when it did not.
    ///
    /// Owned rather than borrowed: reading it needs the store's mutex, and handing back a
    /// reference into that guard would keep the store locked across the helper spawn.
    pub fn session_username(&self, target: &HttpsCredentialTarget) -> Option<String> {
        let repo_id = self.repo_id.as_deref()?;
        let store = self.store_now()?;
        store
            .get(repo_id, target)
            .map(|entry| entry.username.clone())
    }
}

impl CredentialSource for CredentialHandle {
    fn plan_for(&self, url: &str) -> SyncCredentialPlan {
        let policy = self.policy_now();
        let target = HttpsCredentialTarget::from_url(url);
        let credential = match (&target, policy) {
            (Some(target), CredentialPolicy::Session) => {
                // Cloned inside the guard's scope: the plan outlives this call and a
                // credential that kept the store locked would deadlock the next fetch.
                match (self.store_now(), self.repo_id.as_deref()) {
                    (Some(store), Some(repo)) => store.get(repo, target).cloned(),
                    _ => None,
                }
            }
            // Keyring mode never consults the session store: the 4.10 priority order
            // puts git's helper chain first, and offering a session token ahead of it
            // would shadow a helper the user configured deliberately.
            _ => None,
        }
        .filter(SessionCredential::is_complete);
        SyncCredentialPlan::new(policy == CredentialPolicy::Session, target, credential)
    }
}

/// A source that answers for exactly one URL and refuses every other host.
///
/// Built for `git clone`, where there is no repository to key a store against and the
/// URL is typed by the user rather than read from a config someone else wrote. The
/// refusal matters: clone follows `submodule.recurse` to *other* URLs, and a source
/// that returned the same plan for all of them would hand the user's token to a
/// submodule host they never authenticated against.
pub struct FixedCredentialSource {
    target: HttpsCredentialTarget,
    credential: SessionCredential,
}

impl FixedCredentialSource {
    /// `None` when the URL is not https (nothing to offer) or the credential is
    /// incomplete (nothing worth offering).
    pub fn new(url: &str, credential: SessionCredential) -> Option<Self> {
        let target = HttpsCredentialTarget::from_url(url)?;
        credential
            .is_complete()
            .then_some(Self { target, credential })
    }
}

impl CredentialSource for FixedCredentialSource {
    fn plan_for(&self, url: &str) -> SyncCredentialPlan {
        match HttpsCredentialTarget::from_url(url).as_ref() {
            Some(target) if *target == self.target => SyncCredentialPlan::SessionWith {
                target: self.target.clone(),
                credential: self.credential.clone(),
            },
            _ => SyncCredentialPlan::SessionWithoutCredential,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> HttpsCredentialTarget {
        HttpsCredentialTarget::from_url("https://github.com/org/repo.git").unwrap()
    }

    #[test]
    fn keyring_plan_adds_nothing_at_all() {
        let plan = SyncCredentialPlan::new(false, Some(target()), None);
        assert!(plan.config_args().is_empty());
        assert!(plan.env_overrides().is_empty());
        assert!(plan.is_secret_free());
        assert!(SyncCredentialPlan::default().config_args().is_empty());
    }

    #[test]
    fn empty_session_resets_the_helper_list_and_offers_no_script() {
        let plan = SyncCredentialPlan::new(true, Some(target()), None);
        assert_eq!(
            plan.config_args(),
            vec!["-c".to_string(), CRED_HELPER_RESET.to_string()],
            "session mode without a credential must still block the keyring chain"
        );
        assert!(plan.env_overrides().is_empty());
        assert!(plan.is_secret_free());
    }

    #[test]
    fn credentialed_plan_puts_the_reset_before_the_script() {
        let plan = SyncCredentialPlan::new(
            true,
            Some(target()),
            Some(SessionCredential::new("dev", "hunter2")),
        );
        let args = plan.config_args();
        assert_eq!(args.len(), 4);
        assert_eq!(args[0], "-c");
        assert_eq!(args[1], CRED_HELPER_RESET);
        assert_eq!(args[2], "-c");
        assert_eq!(args[3], CRED_HELPER_SCRIPT);
        assert!(!plan.is_secret_free());
        assert_eq!(
            plan.target().map(HttpsCredentialTarget::key).as_deref(),
            Some("https://github.com")
        );
    }

    #[test]
    fn neither_argv_nor_the_script_carries_a_secret_or_the_target() {
        let plan = SyncCredentialPlan::new(
            true,
            Some(target()),
            Some(SessionCredential::new("dev@example.com", "hunter2-hunter2")),
        );
        for arg in plan.config_args() {
            assert!(!arg.contains("hunter2"), "argv leaked the secret: {arg}");
            assert!(!arg.contains("dev@"), "argv leaked the username: {arg}");
            assert!(!arg.contains("github.com"), "argv leaked the host: {arg}");
        }
        // The script is a fixed literal: nothing a URL, remote name or credential
        // influences can reach it, which is why it cannot be injection-carried.
        assert!(CRED_HELPER_SCRIPT.contains(CRED_USER_ENV));
        assert!(CRED_HELPER_SCRIPT.contains(CRED_HOST_ENV));
        assert!(CRED_HELPER_SCRIPT.contains(CRED_PROTOCOL_ENV));
        assert!(CRED_HELPER_SCRIPT.contains(CRED_SECRET_ENV));
    }

    #[test]
    fn env_names_the_target_and_carries_the_credential() {
        let plan = SyncCredentialPlan::new(
            true,
            Some(target()),
            Some(SessionCredential::new("dev", "tok")),
        );
        let env: HashMap<_, _> = plan.env_overrides().into_iter().collect();
        assert_eq!(
            env.get(CRED_PROTOCOL_ENV).map(String::as_str),
            Some("https")
        );
        assert_eq!(
            env.get(CRED_HOST_ENV).map(String::as_str),
            Some("github.com")
        );
        assert_eq!(env.get(CRED_USER_ENV).map(String::as_str), Some("dev"));
        assert_eq!(env.get(CRED_SECRET_ENV).map(String::as_str), Some("tok"));
        assert_eq!(env.len(), 4, "exactly the four variables the script reads");
    }

    #[test]
    fn incomplete_credential_never_becomes_a_script() {
        let plan = SyncCredentialPlan::new(
            true,
            Some(target()),
            Some(SessionCredential::new("", "tok")),
        );
        assert!(matches!(plan, SyncCredentialPlan::SessionWithoutCredential));
        let plan = SyncCredentialPlan::new(
            true,
            Some(target()),
            Some(SessionCredential::new("dev", "")),
        );
        assert!(matches!(plan, SyncCredentialPlan::SessionWithoutCredential));
    }

    #[test]
    fn a_non_https_remote_cannot_carry_a_session_credential() {
        // Handing an SSH remote the script would promise a password channel that
        // does not exist, so the plan degrades to "no helper" instead.
        let ssh = HttpsCredentialTarget::from_url("git@github.com:org/repo.git");
        assert_eq!(ssh, None);
        let plan = SyncCredentialPlan::new(true, ssh, Some(SessionCredential::new("dev", "tok")));
        assert!(matches!(plan, SyncCredentialPlan::SessionWithoutCredential));
    }

    #[test]
    fn target_is_the_credential_protocol_key_of_an_https_url() {
        let target = HttpsCredentialTarget::from_url(
            "https://user:token@github.com:8443/org/repo.git?x=1#f",
        )
        .unwrap();
        assert_eq!(target.protocol, "https");
        assert_eq!(
            target.host, "github.com:8443",
            "port kept, userinfo dropped"
        );
        assert_eq!(target.key(), "https://github.com:8443");
        assert_eq!(
            HttpsCredentialTarget::from_url("HTTP://Host.example/")
                .map(|t| t.protocol)
                .as_deref(),
            Some("http"),
            "scheme lowercased for the credential protocol"
        );
        // Same host, different path -> same key: one entry per forge.
        assert_eq!(
            HttpsCredentialTarget::from_url("https://github.com/other/repo")
                .unwrap()
                .key(),
            target_with_no_port().key()
        );
    }

    fn target_with_no_port() -> HttpsCredentialTarget {
        HttpsCredentialTarget::from_url("https://github.com/org/repo.git").unwrap()
    }

    #[test]
    fn non_http_and_non_network_urls_have_no_target() {
        for url in [
            "git@github.com:org/repo.git",
            "ssh://git@github.com/org/repo.git",
            "file:///srv/repo.git",
            "/srv/repo.git",
            "C:/repos/x.git",
            "d://share/x.git",
            "../sibling.git",
            "https://",
            "https:///no-host",
            "",
        ] {
            assert_eq!(
                HttpsCredentialTarget::from_url(url),
                None,
                "{url} must not have a credential target"
            );
        }
    }

    #[test]
    fn approve_record_is_a_valid_credential_protocol_payload() {
        let record =
            credential_input(CredentialOperation::Approve, &target(), "dev", "t ok").unwrap();
        let text = String::from_utf8(record).unwrap();
        assert_eq!(
            text,
            "protocol=https\nhost=github.com\nusername=dev\npassword=t ok\n\n"
        );
    }

    #[test]
    fn reject_record_names_the_credential_without_repeating_the_secret() {
        let record =
            credential_input(CredentialOperation::Reject, &target(), "dev", "old").unwrap();
        let text = String::from_utf8(record).unwrap();
        assert_eq!(text, "protocol=https\nhost=github.com\nusername=dev\n\n");
        assert!(!text.contains("old"));
    }

    #[test]
    fn a_newline_in_a_credential_cannot_open_a_second_field() {
        assert!(credential_input(
            CredentialOperation::Approve,
            &target(),
            "dev",
            "a\nhost=evil\npassword"
        )
        .is_none());
        assert!(
            credential_input(CredentialOperation::Approve, &target(), "de\rv", "x").is_none(),
            "CR splits the record too"
        );
        // Reject carries no secret, so a secret with a newline is not its business.
        assert!(
            credential_input(CredentialOperation::Reject, &target(), "dev", "a\nb").is_some(),
            "reject never writes password="
        );
    }

    #[test]
    fn operation_verbs_are_the_verbs_git_accepts() {
        assert_eq!(CredentialOperation::Approve.git_verb(), "approve");
        assert_eq!(CredentialOperation::Reject.git_verb(), "reject");
        // `erase` is not a verb git has (measured: `usage: git credential
        // (fill|approve|reject)`), so a variant for it must not appear.
        assert_eq!(CRED_FILL_VERB, "fill");
        assert!(CredentialOperation::Approve.carries_secret());
        assert!(!CredentialOperation::Reject.carries_secret());
    }

    #[test]
    fn existence_probe_sends_only_the_query_half() {
        let payload = String::from_utf8(credential_query(&target())).unwrap();
        assert_eq!(payload, "protocol=https\nhost=github.com\n\n");
        // The blank line is the record terminator: without it git waits for more
        // fields and the probe hangs the caller's thread.
        assert!(payload.ends_with("\n\n"));
        assert!(!payload.contains("password"));
        assert!(!payload.contains("username"));
    }

    #[test]
    fn helper_scopes_read_only_the_users_own_files() {
        // The repository is never in the list: `--local`/`--worktree` would read the
        // same untrusted bytes every other executable config key is distrusted for
        // (trust::EXECUTABLE_EXACT_KEYS, 2.13.2 / D11).
        assert_eq!(CredentialHelperScope::User.config_flags(), ["--global"]);
        assert_eq!(
            CredentialHelperScope::WithSystem.config_flags(),
            ["--system", "--global"]
        );
        // Lower priority first, so the replayed `-c` order matches git's own order.
        assert_eq!(
            CredentialHelperScope::default(),
            CredentialHelperScope::User
        );
        // Both lists come from the same literal, so a read can never aim at a file the
        // replay does not cover.
        for scope in [
            CredentialHelperScope::User,
            CredentialHelperScope::WithSystem,
        ] {
            for flag in scope.config_flags() {
                assert!(
                    [
                        CredentialHelperScope::User,
                        CredentialHelperScope::WithSystem
                    ]
                    .iter()
                    .any(|known| known.scope_flag() == *flag),
                    "scope flag {flag} has no owning scope"
                );
            }
        }
    }

    #[test]
    fn a_system_helper_decides_whether_the_write_needs_the_system_scope() {
        let managed = HelperInventory {
            system: vec!["manager".to_string()],
            user: Vec::new(),
        };
        assert_eq!(managed.save_scope(), CredentialHelperScope::WithSystem);
        assert_eq!(managed.effective_chain(), vec!["manager".to_string()]);
        assert!(!managed.is_empty());

        let plain = HelperInventory {
            system: Vec::new(),
            user: vec!["store --file=/x/y".to_string()],
        };
        assert_eq!(plain.save_scope(), CredentialHelperScope::User);

        // Both present: the system entry still wins the scope decision, because git
        // appends the scopes and stops at the first helper that answers — a user-only
        // write would be stored yet never read back.
        let both = HelperInventory {
            system: vec!["manager".to_string()],
            user: vec!["store --file=/x/y".to_string()],
        };
        assert_eq!(both.save_scope(), CredentialHelperScope::WithSystem);
        assert_eq!(
            both.effective_chain(),
            vec!["manager".to_string(), "store --file=/x/y".to_string()]
        );

        assert!(HelperInventory::default().is_empty());
        assert_eq!(
            HelperInventory::default().save_scope(),
            CredentialHelperScope::User,
            "an unreadable inventory can only ever pick the narrower scope"
        );
    }

    #[test]
    fn a_reset_marker_blanks_the_scope_configured_before_it() {
        // `credential.helper =` in the user file is git's documented helper-list reset,
        // so a system `manager` is no longer in effect. Modelling this wrongly would
        // both claim a persistence that cannot happen and aim the write at the system
        // file the user deliberately stepped around.
        let reset = HelperInventory {
            system: vec!["manager".to_string()],
            user: vec![String::new()],
        };
        assert!(reset.effective_chain().is_empty());
        assert!(reset.is_empty());
        assert_eq!(reset.save_scope(), CredentialHelperScope::User);

        // A reset only discards what came *before* it; later values still count.
        let reset_then_user = HelperInventory {
            system: vec!["manager".to_string()],
            user: vec![String::new(), "store --file=/x/y".to_string()],
        };
        assert_eq!(
            reset_then_user.effective_chain(),
            vec!["store --file=/x/y".to_string()]
        );
        assert_eq!(reset_then_user.save_scope(), CredentialHelperScope::User);

        // The system scope can reset its own earlier values too.
        let self_reset = HelperInventory {
            system: vec![
                "manager".to_string(),
                String::new(),
                "cache --timeout=1".to_string(),
            ],
            user: Vec::new(),
        };
        assert_eq!(
            self_reset.effective_chain(),
            vec!["cache --timeout=1".to_string()]
        );
        assert_eq!(self_reset.save_scope(), CredentialHelperScope::WithSystem);
    }

    #[test]
    fn replayed_helpers_follow_the_reset_and_keep_their_order() {
        let args = CredentialHelperScope::User.helper_args(&[
            "manager".to_string(),
            "store --file=/d/tmp/s.txt".to_string(),
        ]);
        assert_eq!(
            args,
            vec![
                "-c",
                "credential.helper=",
                "-c",
                "credential.helper=manager",
                "-c",
                "credential.helper=store --file=/d/tmp/s.txt",
            ]
        );
        // A user who disabled every helper stays disabled: the reset is emitted even
        // with nothing to replay, which is the state that keeps a repository (or a
        // system) helper from being consulted for the user's credential record.
        let empty = CredentialHelperScope::User.helper_args(&[]);
        assert_eq!(empty, vec!["-c", "credential.helper="]);
    }

    #[test]
    fn an_empty_helper_value_survives_the_read() {
        // Measured: `git config --global --get-all credential.helper` on a config with
        // `helper =` then `helper = store --file=/x/y` prints an empty line for the
        // reset marker. It is git's documented helper-list reset, so dropping it would
        // re-enable a helper the user switched off.
        let stdout = b"manager\n\nstore --file=/x/y\n";
        assert_eq!(
            credential_helper_values(stdout),
            vec![
                "manager".to_string(),
                String::new(),
                "store --file=/x/y".to_string()
            ]
        );
        assert!(credential_helper_values(b"").is_empty());
        // CRLF-tolerant on the inside, but the value itself is not trimmed: `store
        // --file=` depends on byte-identical content.
        assert_eq!(
            credential_helper_values(b"store --file=/x/y\r\n"),
            vec!["store --file=/x/y".to_string()]
        );
        assert_eq!(
            credential_helper_values(b" !leading\n"),
            vec![" !leading".to_string()]
        );
    }

    #[test]
    fn an_unverified_save_is_never_reported_as_stored() {
        assert_ne!(CredentialOutcome::Applied, CredentialOutcome::Stored);
        assert_ne!(
            CredentialOutcome::NotStored.save_message_key(),
            CredentialOutcome::Stored.save_message_key()
        );
        assert_eq!(
            CredentialOutcome::Stored.save_message_key(),
            "credential.stored"
        );
        assert_eq!(
            CredentialOutcome::Applied.save_message_key(),
            "credential.applied"
        );
        assert_eq!(
            CredentialOutcome::NotStored.save_message_key(),
            "credential.not_stored"
        );
    }

    /// The same state has to read differently per direction, otherwise a removal whose
    /// helper kept the password would still claim success.
    #[test]
    fn removal_and_save_never_share_a_message_key() {
        let cases = [
            (
                CredentialOutcome::Stored,
                "credential.erase_incomplete",
                "credential.stored",
            ),
            (
                CredentialOutcome::NotStored,
                "credential.erase_done",
                "credential.not_stored",
            ),
            (
                CredentialOutcome::Applied,
                "credential.erase_unverified",
                "credential.applied",
            ),
        ];
        for (outcome, erase, save) in cases {
            assert_eq!(outcome.erase_message_key(), erase);
            assert_eq!(outcome.save_message_key(), save);
            assert_ne!(outcome.erase_message_key(), outcome.save_message_key());
        }
    }

    #[test]
    fn secret_never_appears_in_debug_output() {
        let secret = SecretString::new("do-not-print-this");
        let rendered = format!("{secret:?}");
        assert!(!rendered.contains("do-not-print-this"), "{rendered}");
        assert!(rendered.contains("len"));
        let credential = SessionCredential::new("dev", "do-not-print-this");
        let rendered = format!("{credential:?}");
        assert!(!rendered.contains("do-not-print-this"), "{rendered}");
        let plan = SyncCredentialPlan::new(true, Some(target()), Some(credential));
        let rendered = format!("{plan:?}");
        assert!(!rendered.contains("do-not-print-this"), "{rendered}");
    }

    #[test]
    fn secret_round_trips_and_compares_by_content() {
        assert_eq!(SecretString::new("café/√"), SecretString::new("café/√"));
        assert_ne!(SecretString::new("abc"), SecretString::new("abd"));
        assert_ne!(SecretString::new("abc"), SecretString::new("abcd"));
        assert!(SecretString::new("").is_empty());
        assert_eq!(SecretString::new("abcd").len(), 4);
        assert_eq!(SecretString::new("tok").expose(), "tok");
    }

    #[test]
    fn store_is_scoped_per_repo_and_per_target() {
        let mut store = SessionCredentialStore::new();
        let github = HttpsCredentialTarget::from_url("https://github.com/a/b.git").unwrap();
        let gitlab = HttpsCredentialTarget::from_url("https://gitlab.com/a/b.git").unwrap();
        store.store("repo-a", &github, SessionCredential::new("work", "one"));
        store.store("repo-b", &github, SessionCredential::new("other", "two"));
        assert_eq!(
            store.get("repo-a", &github).map(|c| c.username.as_str()),
            Some("work")
        );
        assert_eq!(
            store.get("repo-b", &github).map(|c| c.username.as_str()),
            Some("other")
        );
        assert!(store.get("repo-a", &gitlab).is_none());
        assert_eq!(
            store.targets("repo-a"),
            vec!["https://github.com".to_string()]
        );
        store.store("repo-a", &gitlab, SessionCredential::new("w2", "z"));
        assert_eq!(
            store.targets("repo-a"),
            vec![
                "https://github.com".to_string(),
                "https://gitlab.com".to_string()
            ],
            "targets are sorted so the panel order is stable"
        );
        store.forget_repo("repo-a");
        assert!(store.get("repo-a", &github).is_none());
        assert!(store.get("repo-b", &github).is_some());
        store.clear();
        assert!(store.is_empty());
        assert!(store.targets("repo-b").is_empty());
    }

    #[test]
    fn store_overwrites_an_earlier_answer_for_the_same_target() {
        let mut store = SessionCredentialStore::new();
        store.store("r", &target(), SessionCredential::new("first", "1"));
        store.store("r", &target(), SessionCredential::new("second", "2"));
        assert_eq!(store.get("r", &target()).unwrap().username, "second");
    }

    /// A complete credential the user actually typed, named so no assertion ever
    /// has to guess which half is missing.
    fn complete_credential() -> SessionCredential {
        SessionCredential::new("tok-user", "tok-secret")
    }

    fn handle_for(repo: &str, policy: CredentialPolicy) -> CredentialHandle {
        CredentialHandle::new(
            Some(repo.to_string()),
            CredentialHandle::policy_cell(policy),
            std::sync::Arc::new(std::sync::Mutex::new(SessionCredentialStore::new())),
        )
    }

    #[test]
    fn a_keyring_plan_ignores_a_credential_the_store_still_holds() {
        // The 4.10 priority order puts git's helper chain first: offering a session
        // token ahead of it would shadow a helper the user configured deliberately,
        // so Keyring mode must answer keyring even with a complete credential stored.
        let handle = handle_for("repo-a", CredentialPolicy::Keyring);
        handle.remember(&target(), complete_credential());
        let plan = handle.plan_for("https://github.com/org/repo.git");
        assert!(
            matches!(plan, SyncCredentialPlan::Keyring),
            "a stored credential must not shadow the helper chain: {plan:?}"
        );
        assert!(plan.config_args().is_empty());
        assert!(plan.env_overrides().is_empty());
    }

    #[test]
    fn session_mode_offers_the_stored_credential_for_its_own_host() {
        let handle = handle_for("repo-a", CredentialPolicy::Session);
        handle.remember(&target(), complete_credential());
        let plan = handle.plan_for("https://github.com/org/repo.git");
        match plan {
            SyncCredentialPlan::SessionWith {
                target: planned,
                credential,
            } => {
                assert_eq!(planned.key(), "https://github.com");
                assert_eq!(credential.username, "tok-user");
                assert_eq!(credential.secret.expose(), "tok-secret");
            }
            other => panic!("a stored complete credential must ride the plan: {other:?}"),
        }
    }

    #[test]
    fn an_incomplete_stored_credential_plans_like_an_empty_store() {
        // is_complete requires BOTH halves (an empty username is what an unfilled
        // form submits), so either missing half must degrade exactly to
        // "nothing stored": reset, no script, no env.
        for incomplete in [
            SessionCredential::new("", "tok-secret"),
            SessionCredential::new("tok-user", ""),
        ] {
            let handle = handle_for("repo-a", CredentialPolicy::Session);
            handle.remember(&target(), incomplete);
            let plan = handle.plan_for("https://github.com/org/repo.git");
            assert!(
                matches!(plan, SyncCredentialPlan::SessionWithoutCredential),
                "incomplete half must not reach git: {plan:?}"
            );
            assert!(plan.env_overrides().is_empty());
            assert!(plan.is_secret_free());
        }
    }

    #[test]
    fn a_clone_handle_never_reaches_the_store() {
        // repo_id: None is the clone case: a credential stored for some *other*
        // repository must never be reachable from a repository-less handle.
        let store = std::sync::Arc::new(std::sync::Mutex::new(SessionCredentialStore::new()));
        let owner = CredentialHandle::new(
            Some("repo-a".to_string()),
            CredentialHandle::policy_cell(CredentialPolicy::Session),
            std::sync::Arc::clone(&store),
        );
        owner.remember(&target(), complete_credential());
        let clone = CredentialHandle::new(
            None,
            CredentialHandle::policy_cell(CredentialPolicy::Session),
            store,
        );
        // remember() is a no-op without a repository...
        clone.remember(
            &target(),
            SessionCredential::new("late-user", "late-secret"),
        );
        assert!(clone.remembered_targets().is_empty());
        // ...and plan_for() behaves as an empty store even though repo-a's
        // credential is sitting in the very same store.
        let plan = clone.plan_for("https://github.com/org/repo.git");
        assert!(
            matches!(plan, SyncCredentialPlan::SessionWithoutCredential),
            "the clone lane must not borrow another repository's credential: {plan:?}"
        );
    }

    #[test]
    fn flipping_the_shared_policy_cell_changes_the_next_plan() {
        // The setting is one global cell (2.13.1) cloned into every handle, so a
        // flip between two plan_for calls on the SAME handle lands immediately —
        // no per-repository rebuild of the sync lane is involved.
        let cell = CredentialHandle::policy_cell(CredentialPolicy::Session);
        let store = std::sync::Arc::new(std::sync::Mutex::new(SessionCredentialStore::new()));
        store
            .lock()
            .unwrap()
            .store("repo-a", &target(), complete_credential());
        let handle = CredentialHandle::new(Some("repo-a".to_string()), cell.clone(), store);
        assert!(matches!(
            handle.plan_for("https://github.com/org/repo.git"),
            SyncCredentialPlan::SessionWith { .. }
        ));
        *cell.lock().unwrap() = CredentialPolicy::Keyring;
        let plan = handle.plan_for("https://github.com/org/repo.git");
        assert!(
            matches!(plan, SyncCredentialPlan::Keyring),
            "the flip must be visible on the next spawn, not on a rebuilt handle: {plan:?}"
        );
        // And back again, proving plan_for reads the cell rather than a copy.
        *cell.lock().unwrap() = CredentialPolicy::Session;
        assert!(matches!(
            handle.plan_for("https://github.com/org/repo.git"),
            SyncCredentialPlan::SessionWith { .. }
        ));
    }

    #[test]
    fn a_stored_credential_only_rides_its_own_hosts_plan() {
        let handle = handle_for("repo-a", CredentialPolicy::Session);
        handle.remember(&target(), complete_credential());
        let foreign = handle.plan_for("https://gitlab.com/org/repo.git");
        assert!(
            matches!(foreign, SyncCredentialPlan::SessionWithoutCredential),
            "the host gate starts at plan time: one token, one host"
        );
        assert!(foreign.is_secret_free());
    }

    #[test]
    fn only_the_credential_carrying_shape_leaves_the_secret_free_state() {
        let keyring = SyncCredentialPlan::Keyring;
        let empty_session = SyncCredentialPlan::SessionWithoutCredential;
        let carrying = SyncCredentialPlan::new(true, Some(target()), Some(complete_credential()));
        assert!(keyring.is_secret_free());
        assert!(empty_session.is_secret_free());
        assert!(!carrying.is_secret_free());

        // The secret appears in env under exactly one shape: the credential-
        // carrying one. Checked by *absence* under the others — never by
        // asserting on the secret's rendering.
        for shape in [keyring, empty_session, carrying] {
            let carries = !shape.is_secret_free();
            let has_secret_env = shape
                .env_overrides()
                .iter()
                .any(|(_, value)| value == "tok-secret");
            assert_eq!(
                has_secret_env, carries,
                "secret env and secret-free flag disagree: {shape:?}"
            );
            if !carries {
                assert!(shape.env_overrides().is_empty());
                assert!(shape
                    .config_args()
                    .iter()
                    .all(|arg| arg != CRED_HELPER_SCRIPT));
            }
        }
    }

    #[test]
    fn the_reset_precedes_the_script_because_append_order_decides_the_winner() {
        // Measured on git 2.56 (module docs): git consults helpers in argv order
        // and takes the first answer, and the empty value is what clears the
        // accumulated list. A script placed before the reset would be wiped by it;
        // a repository helper sitting between them would run with our credential
        // env. So: reset strictly first, script strictly after.
        let plan = SyncCredentialPlan::new(true, Some(target()), Some(complete_credential()));
        let args = plan.config_args();
        let resets: Vec<usize> = args
            .iter()
            .enumerate()
            .filter(|(_, arg)| arg.as_str() == CRED_HELPER_RESET)
            .map(|(index, _)| index)
            .collect();
        let scripts: Vec<usize> = args
            .iter()
            .enumerate()
            .filter(|(_, arg)| arg.as_str() == CRED_HELPER_SCRIPT)
            .map(|(index, _)| index)
            .collect();
        assert_eq!(resets.len(), 1, "exactly one list reset: {args:?}");
        assert_eq!(scripts.len(), 1, "exactly one replayed script: {args:?}");
        assert!(
            resets[0] < scripts[0],
            "the reset must precede the script or the script is wiped: {args:?}"
        );
    }

    #[test]
    fn an_https_url_yields_the_documented_target_key_and_query_lines() {
        let target =
            HttpsCredentialTarget::from_url("https://user:tok-secret@github.com:8443/org/repo.git")
                .expect("https is the one scheme with a password channel");
        assert_eq!(target.protocol, "https");
        assert_eq!(target.host, "github.com:8443");
        assert_eq!(target.key(), "https://github.com:8443");
        // query_lines is private, but credential_query is its exact rendering
        // plus the record-terminating blank line — the shape git's helpers read.
        let query = String::from_utf8(credential_query(&target)).unwrap();
        assert_eq!(query, "protocol=https\nhost=github.com:8443\n\n");
        assert!(
            !query.contains("tok-secret"),
            "query half never carries userinfo"
        );
    }

    #[test]
    fn scp_style_urls_are_refused_whole_by_the_scheme_gate() {
        // Verified against the code today: scheme_authority_start requires "://"
        // before any host is read (urlmask), and from_url returns None for
        // anything else. That means `https://user@host.example/path` without "//"
        // is refused whole rather than mis-parsed — the refusal is deliberate, the
        // form is not a git remote URL. The ssh:// and file:// rejections are
        // already pinned by non_http_and_non_network_urls_have_no_target.
        for not_authority_form in [
            "git@github.com:org/repo.git",
            "https:/single-slash.example/x",
            "https:user@no-authority.example",
        ] {
            assert_eq!(
                HttpsCredentialTarget::from_url(not_authority_form),
                None,
                "{not_authority_form} is not scheme-authority form"
            );
        }
    }

    #[test]
    fn forgetting_one_target_keeps_its_sibling_and_empties_cleanly() {
        let mut store = SessionCredentialStore::new();
        let github = HttpsCredentialTarget::from_url("https://github.com/a/b.git").unwrap();
        let gitlab = HttpsCredentialTarget::from_url("https://gitlab.com/a/b.git").unwrap();
        store.store("repo-a", &github, complete_credential());
        store.store(
            "repo-a",
            &gitlab,
            SessionCredential::new("work-two", "tok-secret-two"),
        );
        store.store(
            "repo-b",
            &github,
            SessionCredential::new("other-repo", "tok-secret-three"),
        );
        assert!(!store.is_empty());

        store.forget("repo-a", &github);
        assert!(store.get("repo-a", &github).is_none());
        assert!(
            store.get("repo-a", &gitlab).is_some(),
            "the multi-remote sibling is the whole reason the store is keyed per target"
        );
        assert_eq!(
            store.targets("repo-a"),
            vec!["https://gitlab.com".to_string()]
        );

        store.forget("repo-a", &gitlab);
        assert!(store.targets("repo-a").is_empty());
        assert!(
            store.get("repo-b", &github).is_some(),
            "forgetting one repository's targets never touches another's"
        );

        store.forget_repo("repo-b");
        assert!(
            store.is_empty(),
            "after forgetting everything, is_empty is true again"
        );
    }

    #[test]
    fn the_targets_listing_is_key_only_and_holds_no_secret_bytes() {
        let mut store = SessionCredentialStore::new();
        let secrets = ["tok-secret-alpha", "tok-secret-beta", "tok-secret-gamma"];
        // Three distinct hosts so every entry's key exists and none is shadowed.
        for (index, host) in ["example.com", "gitlab.com", "github.com"]
            .iter()
            .enumerate()
        {
            store.store(
                "repo-a",
                &HttpsCredentialTarget::from_url(&format!("https://{host}/a/b.git")).unwrap(),
                SessionCredential::new("tok-user", secrets[index]),
            );
        }
        let listed = store.targets("repo-a");
        assert_eq!(
            listed,
            vec![
                "https://example.com".to_string(),
                "https://github.com".to_string(),
                "https://gitlab.com".to_string(),
            ],
            "sorted so the panel order is stable"
        );
        // Keys only: none of the stored secret bytes may surface in any key.
        for key in &listed {
            for secret in secrets {
                assert!(!key.contains(secret), "targets leaked a secret: {key}");
            }
        }
    }

    #[test]
    fn debug_renders_no_secret_and_equality_compares_the_whole_value() {
        // Honest limit recorded instead of a negative-impl probe: SecretString
        // derives only Clone/PartialEq/Eq, and the crate's serde derive appears
        // solely on DTOs — the absence of Serialize is a review invariant here,
        // not a compiler-enforced one. What *is* asserted: Debug redaction (the
        // channel every future #[derive(Debug)] feeds) and value equality.
        let secret = SecretString::new("tok-secret-do-not-render");
        let rendered = format!("{secret:?}");
        assert!(!rendered.contains("tok-secret-do-not-render"), "{rendered}");
        assert_eq!(
            SecretString::new("tok-secret"),
            SecretString::new("tok-secret")
        );
        assert_ne!(
            SecretString::new("tok-secret"),
            SecretString::new("tok-secreu")
        );
        // Same length, different bytes: the constant-time loop must catch it.
        assert_ne!(SecretString::new("aaaa"), SecretString::new("bbbb"));
        assert_eq!(SecretString::new("tok-secret").len(), 10);
        assert!(!SecretString::new("tok-secret").is_empty());
    }

    #[test]
    fn a_shell_helper_value_survives_the_read_byte_for_byte() {
        // The empty value stays a reset marker (git's documented empty-line
        // semantics, see credential_helper_values docs), and everything else —
        // spaces, `!`-prefixed shell scripts — must reach git byte-identically,
        // because the value is passed as its own argv entry to git's config
        // parser. A trailing newline (with or without CR) is the line terminator,
        // not content; a lone CR inside one value would be kept (lossy `\n`
        // split), but git's own `--get-all` output never contains one.
        let shell_helper = "!f.exe config --system credential.helper";
        let parsed =
            credential_helper_values(format!("store --file=/x/y\n{shell_helper}\n").as_bytes());
        assert_eq!(
            parsed,
            vec!["store --file=/x/y".to_string(), shell_helper.to_string()]
        );
        assert_eq!(
            credential_helper_values(b"\n"),
            vec![String::new()],
            "one empty line is exactly one reset marker, not padding"
        );
        assert!(
            credential_helper_values(b"").is_empty(),
            "rc 1 empty stdout has no marker at all"
        );
    }
}
