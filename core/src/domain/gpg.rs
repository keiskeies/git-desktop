//! Commit/tag signing failure classification (DESIGN.md 2.13.1 「Git: 签名」,
//! brief A1).
//!
//! The signing lane shells out to `git commit -S`/`git tag -s`; when that fails,
//! the user must not see raw gpg stderr. This module turns
//! `(stdout, stderr, exit_code, timed_out, gpg_program)` into a typed
//! [`SignFailure`] so the UI can render one localized sentence plus the raw
//! output in its details pane. Pure domain code: std-only, no spawn, no I/O
//! (DESIGN 4.12.2). The caller lane owns *running* git; it hands the finished
//! (or killed) result over here.
//!
//! # Evidence base
//! All fixtures in the test module are verbatim captures from this machine
//! (git 2.56.0.windows.2, gpg 2.4.9 at `/usr/bin/gpg`, `LC_ALL=C`, isolated
//! `GIT_CONFIG_GLOBAL`/`GIT_CONFIG_SYSTEM`/`GNUPGHOME` under
//! `.tmp/gpga1probe/`). Fixtures that could not be produced without creating a
//! keyring (expired/revoked keys, wrong passphrase, a real unanswered pinentry)
//! are labelled `UNMEASURED` and built from machine-readable status lines whose
//! *codes* were verified locally — see the source note below. The adapter pins
//! `LC_ALL=C`/`LANG=C` (same requirement as [`crate::domain::errorscan`]), so
//! the English wording matched here is stable; gpg's own gettext catalogue
//! honours the same locale variables.
//!
//! # Source of the gpg error-code mapping (measured, not guessed)
//! The numbers in the `GPG_ERR_*` constants were read from the `gpg-error
//! defines` command of `/usr/bin/gpg-error` shipped by this Git for Windows
//! install (libgpg-error 1.61 — the same library `/usr/bin/gpg` 2.4.9 links
//! against), which prints libgpg-error's canonical `src/err-codes.h` table.
//! That run *corrects* an early draft mapping in the project brief: the
//! no-secret-key failure measured at the head of this file ends in
//! `FAILURE sign 17`, and `17 = GPG_ERR_NO_SECKEY` — **not** "17 = canceled"
//! (canceled is `99`, measured live on this machine in probe P8:
//! `[GNUPG:] CANCELED_BY_USER` plus `[GNUPG:] FAILURE symencrypt 33554531`,
//! where `33554531 & 0x00FFFFFF = 99`). The `[GNUPG:]` status-line names
//! themselves are documented upstream in GnuPG's `doc/DETAILS`; here only the
//! lines that were *actually observed from this gpg 2.4.9* are relied on
//! (`INV_SGNR`, `NEED_PASSPHRASE`/`NEED_PASSPHRASE_SYM`, `CANCELED_BY_USER`,
//! `FAILURE`), and the verifier-side lines (`GOODSIG`/`BADSIG`/`EXPKEYSIG`/
//! `REVKEYSIG`) are accepted for reuse by the future verify lane even though a
//! signing run never emits them (see [`SignFailure::KeyExpiredOrRevoked`]).
//!
//! A `FAILURE` line's last field is a full `gpg_error_t`: source bits occupy
//! the high byte (`CANCELED` reaches us as `99`, `33554531` = source 2, or
//! `83886179` = source 5/pinentry — all decoded on this machine with
//! `gpg-error 99`, `gpg-error 33554531`, `gpg-error 83886179`), so the code
//! comparison masks to the low 24 bits.
//!
//! # Why line-prefix anchoring, never blob `contains`
//! The text `No secret key` appears on *two* lines of the measured block, and
//! both embed user-controlled content: `gpg: skipped "<identity>"` quotes the
//! commit author identity verbatim (probe P-A2 proved `--local-user "No secret
//! key <nsk@example.com>"` reproduces it inside the quoted span), and
//! `[GNUPG:] INV_SGNR 9 <user-id>` repeats it unquoted. A whole-blob
//! `contains("No secret key")` therefore lets a repository author name steer
//! the diagnosis (the D42/D43 accident class). Every rule here either (a)
//! parses a `[GNUPG:]` status *token*, whose payload fields are read at fixed
//! positions and never searched, or (b) matches a fixed line prefix combined
//! with an *exact* reason tail — the reason string is gpg's own strerror and
//! is the final field on every such line, so a quoted identity can sit in the
//! middle but can never change what the line ends with.
//! [`antispoof_poisoned_identity_does_not_flip_a_cancelled_run`] and
//! [`antispoof_poisoned_identity_gpgsm_shape`] (tests below) pin that property.

use crate::domain::errorscan::clip;

// ---------------------------------------------------------------------------
// git config protocol surface (brief A1: names live here and nowhere else).
// These five keys are the whole signing contract git exposes: the two booleans
// decide *whether* to sign, `user.signingkey` picks the key, `gpg.program`
// names the binary and `gpg.format` selects the signature format. The lane
// deliberately WRITES only the two booleans: `user.signingkey` is the user's
// identity decision and `gpg.format` changes the format of every future
// signature (brief A §4), so both are read-only for this product — they appear
// here so failure messages can name the exact key the user must edit.
// ---------------------------------------------------------------------------

/// Whether commits are signed by default. The lane writes this one (tri-state:
/// follow-global / force / skip per commit, same shape as `run_hooks`).
pub const CONFIG_COMMIT_GPGSIGN: &str = "commit.gpgsign";
/// Whether annotated tags are signed by default. Read-only for this lane
/// (tag signing is a later milestone, brief A §4 「不做」).
pub const CONFIG_TAG_GPGSIGN: &str = "tag.gpgsign";
/// Which key to sign with. Read-only: picking a key for the user via UI click
/// would rewrite their signing identity in every repository (brief A §4).
pub const CONFIG_USER_SIGNINGKEY: &str = "user.signingkey";
/// Path of the gpg binary. Read-only here; owned by the Git-environment
/// settings page. [`SignFailure::GpgNotFound`] points at it.
pub const CONFIG_GPG_PROGRAM: &str = "gpg.program";
/// Signature format (`openpgp`/`ssh`/`x509`). Read-only: this lane implements
/// the openpgp answer set only, which is why the ssh/x509 refusals classify as
/// [`SignFailure::SignatureFormatUnsupported`] instead of being "fixed".
pub const CONFIG_GPG_FORMAT: &str = "gpg.format";

/// Prefix every machine-readable gpg status line carries on stderr when git
/// runs gpg with `--status-fd 2` (the shape git 2.56 produces, measured).
/// The token set is case-sensitive by protocol; no lowercasing is applied.
const STATUS_PREFIX: &str = "[GNUPG:] ";
/// git's own spawn refusal (measured, brief §2): the configured
/// `gpg.program` could not be executed. The path in this line is
/// configuration-derived, so the classification carries the *caller's*
/// `gpg_program` input instead of re-deriving it from output — the same
/// "trust session state over parsed text" rule as errorscan's `TrustRepository`.
const LINE_CANNOT_SPAWN: &str = "error: cannot spawn ";
/// git refuses to even try for an unknown `gpg.format` value (measured probe
/// P6): `error: invalid value for 'gpg.format': 'weirdfmt'`.
const LINE_FORMAT_INVALID: &str = "error: invalid value for 'gpg.format': ";
/// The ssh-format refusal when neither a key nor a key command is configured
/// (measured probe P5). Exact-equality line, no payload to parse.
const LINE_SSH_KEY_REQUIRED: &str =
    "fatal: either user.signingkey or gpg.ssh.defaultKeyCommand needs to be configured";
/// gpg's summary line of *why* signing failed; the trailing reason is gpg's
/// own strerror and carries no user content (measured).
const LINE_GPG_SIGNING_FAILED: &str = "gpg: signing failed: ";
/// The x509/smartcard sibling of the summary line (`gpgsm`, measured probe P7
/// emits the per-uid variant below instead; this prefix costs nothing and
/// gpgsm prints it on other failures).
const LINE_GPGSM_SIGNING_FAILED: &str = "gpgsm: signing failed: ";
/// Per-identity gpg refusal. The quoted span is user-controlled; only the
/// exact `": <reason>` tail after it is matched.
const LINE_GPG_SKIPPED: &str = "gpg: skipped \"";
/// Per-identity gpgsm refusal (measured probe P7), same tail-anchored rule.
const LINE_GPGSM_CANT_SIGN: &str = "gpgsm: can't sign using '";

// `gpg_error_t` codes, low 24 bits. Source: `gpg-error defines` from the
// installed libgpg-error 1.61 (see module doc for why that is the right
// oracle), cross-checked against live gpg 2.4.9 runs where producible.
const GPG_ERR_NO_PUBKEY: u32 = 9; // "No public key" (measured in the gpgsm/x509 shape).
const GPG_ERR_BAD_PASSPHRASE: u32 = 11; // UNMEASURED here (no keyring); name decoded by gpg-error.
const GPG_ERR_NO_SECKEY: u32 = 17; // measured: `FAILURE sign 17` on the no-key fixture.
const GPG_ERR_INV_PASSPHRASE: u32 = 31; // same meaning class as BAD_PASSPHRASE.
const GPG_ERR_NO_PASSPHRASE: u32 = 177; // "No passphrase given" — same class (gpg-error defines).
const GPG_ERR_CERT_REVOKED: u32 = 94; // "Certificate revoked".
const GPG_ERR_CANCELED: u32 = 99; // measured: P8 FAILURE tail masked to 99; pinentry source 83886179.
const GPG_ERR_CERT_EXPIRED: u32 = 101; // "Certificate expired".
const GPG_ERR_KEY_EXPIRED: u32 = 153; // "Key expired".
const GPG_ERR_FULLY_CANCELED: u32 = 198; // user quit the whole operation.
const GPG_ERR_SUBKEYS_EXP_OR_REV: u32 = 217; // "All subkeys are expired or revoked".

/// Mask selecting the error code inside a `gpg_error_t` carried by a
/// `[GNUPG:] FAILURE` line; the high byte is the error *source* (gpg,
/// pinentry, …) and must not participate in code comparison — measured: the
/// same CANCELED reaches us as 99, 33554531 or 83886179.
const GPG_CODE_MASK: u32 = 0x00FF_FFFF;

/// One finished (or aborted) signing invocation, exactly as the spawn lane
/// knows it after the child died. Borrowed in, never stored.
///
/// `timed_out` is caller-supplied *by design*: an unanswered pinentry hangs
/// until the caller kills the child, and no output line distinguishes "the
/// user never answered" from "gpg was still busy" — only the caller's own
/// deadline observation does. `stdout` exists because the spawn lane holds it
/// anyway and an empty stderr must not silently lose the message (gix/git2
/// lanes may hand either stream); the ladder reads stderr first and falls
/// back to stdout for the [`SignFailure::Unknown`] payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigningAttempt<'a> {
    pub exit_code: i32,
    pub stdout: Option<&'a str>,
    pub stderr: &'a str,
    /// The caller killed the child after its own deadline without any output
    /// change (the pinentry-never-answered shape).
    pub timed_out: bool,
    /// The configured `gpg.program` (or `None` = the default `gpg` on PATH).
    /// Carried by [`SignFailure::GpgNotFound`] / [`SignFailure::GpgTimeout`]
    /// so the message can name the program without parsing it back out of
    /// git's text.
    pub gpg_program: Option<&'a str>,
}

impl<'a> SigningAttempt<'a> {
    /// The usual shape: system git puts the whole failure report on stderr
    /// (measured across every fixture in this file — `git commit -S` leaves
    /// stdout empty).
    pub fn new(exit_code: i32, stderr: &'a str) -> Self {
        Self {
            exit_code,
            stdout: None,
            stderr,
            timed_out: false,
            gpg_program: None,
        }
    }
}

/// Why a signing commit/tag failed, one arm per actionable answer. Every arm
/// maps to exactly one [`SignFailure::message_key`]; the arm's payload is
/// whatever the localized sentence needs beyond the raw output the caller
/// puts into `ApiError.context` (DESIGN 5 rule 4 — no second stderr pipeline).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SignFailure {
    /// The configured `gpg.program` cannot be executed — measured fixture:
    /// `error: cannot spawn C:/Program Files/Git/nonexistent: No such file or
    /// directory` followed by `(no gpg output)`, rc 128. `program` echoes the
    /// caller's configured value (`None` = default `gpg`), pointing at the
    /// Git-environment settings page; re-deriving it from git's echo was
    /// rejected for the errorscan `TrustRepository` reason.
    GpgNotFound { program: Option<String> },
    /// The caller's deadline fired before gpg finished — in practice an
    /// unanswered passphrase/OTP prompt. Caller-supplied, never text-derived
    /// (see [`SigningAttempt::timed_out`]). `passphrase_prompted` records the
    /// `[GNUPG:] NEED_PASSPHRASE`/`NEED_PASSPHRASE_SYM` token (prompt shapes
    /// measured in probe P8): true means "a prompt was requested and never
    /// answered", false means the user never even saw a prompt — two different
    /// next steps (wait/retry vs. check the gpg-agent setup).
    GpgTimeout {
        program: Option<String>,
        passphrase_prompted: bool,
    },
    /// The identity has no usable secret key *on this machine* — measured
    /// fixture (`[GNUPG:] INV_SGNR 9 …` + `FAILURE sign 17`). Note the
    /// measured negative that shapes this arm: a configured
    /// `user.signingkey` that does not exist produces the *same*
    /// `NO_SECKEY`/17 shape (probe P1), so "unknown key id" is honestly
    /// reported here too and the message must mention both fixes (pick a key /
    /// set `user.signingkey`). Never collapse this into a generic gpg failure
    /// (brief A §4: it would send users to reinstall gpg).
    NoSecretKey,
    /// The signing path was reached with only public material — measured in
    /// the `gpg.format=x509` shape (probe P7: `gpgsm: can't sign using
    /// '<uid>': No public key`, `[GNUPG:] INV_SGNR 1 …`, no FAILURE line at
    /// all). The openpgp unknown-keyid case does *not* land here (measured:
    /// it lands on [`SignFailure::NoSecretKey`], see that arm's doc).
    NoPublicKey,
    /// The key exists but is expired or revoked. Detected from verifier-side
    /// status lines (`EXPKEYSIG`/`REVKEYSIG`, documented in GnuPG DETAILS and
    /// accepted here so the future verify lane reuses one classifier) and
    /// from the signer-side failure codes 94/101/153/217. UNMEASURED end to
    /// end on this machine: producing it requires an expired keyring, which
    /// this project's rules forbid creating here; the failure *codes*
    /// themselves are decoded from the installed libgpg-error. `key_id` is
    /// only filled from the fixed keyid field of an `EXPKEYSIG`/`REVKEYSIG`
    /// line and only when it is pure hex — a uid-looking or poisoned field is
    /// dropped rather than displayed.
    KeyExpiredOrRevoked { key_id: Option<String> },
    /// The user actively declined (pinentry Cancel / Ctrl-C): measured on
    /// this machine via a forced-cancel probe (P8): `[GNUPG:]
    /// CANCELED_BY_USER` plus `[GNUPG:] FAILURE symencrypt 33554531`
    /// (masked code 99 = `GPG_ERR_CANCELED`). The answer is "nothing was
    /// wrong, you said no" — deliberately distinct from a timeout.
    CancelledByUser,
    /// The passphrase itself was wrong (or absent in a non-interactive run):
    /// failure codes 11/31/177. UNMEASURED end to end (needs a protected key;
    /// code names decoded from the installed libgpg-error). Split from
    /// [`SignFailure::GpgTimeout`] because the retry is different: type it
    /// again, not "waited too long" — and from [`SignFailure::CancelledByUser`]
    /// because declining is not a typo.
    GpgPassphraseRejected,
    /// The repository/user selected a signature format this lane does not
    /// implement. Both shapes measured: unknown value (`error: invalid value
    /// for 'gpg.format': 'weirdfmt'`, probe P6) and the ssh-format missing-key
    /// refusal (probe P5). The format value is deliberately *not* parsed out
    /// of the message: the raw output already shows it and config echoes are
    /// not parsed (brief A §4: ssh signing is out of scope this round, the
    /// answer text points at `gpg.format`).
    SignatureFormatUnsupported,
    /// Honest fallback: not in the measured catalogue. Carries the clipped raw
    /// output (same ceiling as every other captured git text, via
    /// [`crate::domain::errorscan::clip`]) and must never fold into a
    /// plausible arm — an old/new gpg will word things differently and a
    /// wrong-but-confident cause is worse than "see details" (DESIGN 5 rule 5).
    Unknown { exit_code: i32, detail: String },
}

impl SignFailure {
    /// Stable dotted i18n key, one per variant; the signing dialog pairs each
    /// with an actionable next step (brief A §1). All nine keys are new —
    /// errorscan's `commit.gpg_failed` stays its own generic CLI answer and is
    /// *not* reused, because a signing failure always deserves the specific
    /// cause here.
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::GpgNotFound { .. } => "commit.sign.gpg_not_found",
            Self::GpgTimeout { .. } => "commit.sign.timeout",
            Self::NoSecretKey => "commit.sign.no_secret_key",
            Self::NoPublicKey => "commit.sign.no_public_key",
            Self::KeyExpiredOrRevoked { .. } => "commit.sign.key_expired_or_revoked",
            Self::CancelledByUser => "commit.sign.cancelled",
            Self::GpgPassphraseRejected => "commit.sign.bad_passphrase",
            Self::SignatureFormatUnsupported => "commit.sign.format_unsupported",
            Self::Unknown { .. } => "commit.sign.unknown",
        }
    }

    /// `E_…` code in the `ports/mod.rs` convention. Only [`Self::GpgNotFound`]
    /// and [`Self::Unknown`] reuse the existing `E_GPG_FAILED` (that constant
    /// already means "git reported a gpg failure", its corpus capture is the
    /// same spawn-refusal block this arm classifies — see
    /// [`crate::domain::errorscan`]'s `gpg_missing` test); the specific causes
    /// map to the `E_GPG_*` constants published in `ports/mod.rs` (registry
    /// closure — every engine error code is minted there).
    pub fn code(&self) -> &'static str {
        match self {
            Self::GpgNotFound { .. } | Self::Unknown { .. } => crate::ports::E_GPG_FAILED,
            Self::GpgTimeout { .. } => crate::ports::E_GPG_TIMEOUT,
            Self::NoSecretKey => crate::ports::E_GPG_NO_SECRET_KEY,
            Self::NoPublicKey => crate::ports::E_GPG_NO_PUBLIC_KEY,
            Self::KeyExpiredOrRevoked { .. } => crate::ports::E_GPG_KEY_EXPIRED_OR_REVOKED,
            Self::CancelledByUser => crate::ports::E_GPG_CANCELLED,
            Self::GpgPassphraseRejected => crate::ports::E_GPG_BAD_PASSPHRASE,
            Self::SignatureFormatUnsupported => crate::ports::E_GPG_FORMAT_UNSUPPORTED,
        }
    }

    /// `false` only for [`SignFailure::Unknown`]: the representable "we do not
    /// know", so the UI shows the raw output prominently instead of a
    /// confident localized lie (errorscan's `is_recognized` contract).
    pub fn is_recognized(&self) -> bool {
        !matches!(self, Self::Unknown { .. })
    }

    /// The one action this app can offer for this cause, or `None` when the user
    /// already did the deciding thing.
    ///
    /// DESIGN.md 2.10.4's 签名失败 row offers 「打开签名设置 / 本次不签名（确认）」, and
    /// this maps the *cause* onto the first verb. Every arm reaches the same page
    /// because every arm is a config fact that page reports: the program that will
    /// not start, the key that is absent, the key that expired, the passphrase that
    /// was refused (which the user changes outside this app, but confirms is set on
    /// the signing tool the settings page names), the format git will not accept, and
    /// the timeout — whose common cause on Windows is a pinentry that could not
    /// appear, i.e. a signing-tool setup problem, not a slow disk. `Unknown` gets it
    /// too: an unrecognized cause is still a cause to inspect a config for, and
    /// 「打开签名设置」 is more useful than 「无可用操作」 when the details pane is
    /// gpg prose.
    ///
    /// [`Self::CancelledByUser`] alone returns `None`. The user pressed Cancel in
    /// their own passphrase dialog: nothing is misconfigured, so a button that
    /// implies a broken setting would be a false accusation — and the second verb,
    /// 「本次不签名」, is the surface's own retry-with-`sign:false` and needs no engine
    /// action to exist (see [`crate::domain::errorscan::Recovery::OpenSigningSettings`]
    /// for why it is not an arm).
    pub fn recovery(&self) -> Option<crate::domain::errorscan::Recovery> {
        match self {
            Self::CancelledByUser => None,
            _ => Some(crate::domain::errorscan::Recovery::OpenSigningSettings),
        }
    }
}

/// Why a [`SigningAttempt`] failed. The single entry point.
///
/// The ladder is ordered by *who can be wrong*, not by specificity:
/// 1. git-level refusals first — a spawn or config refusal means gpg never
///    ran, so no gpg-side signal can legitimately coexist with it, and they
///    outrank even `timed_out` (a child that could not start cannot hang;
///    such an input is a caller bug and the text is the older, firmer fact);
/// 2. the caller's timeout observation — unfalsifiable from text, so it wins
///    over any *text* cause below;
/// 3. `[GNUPG:]` machine lines in cause-priority order (cancelled → expired →
///    failure code → verifier lines → `INV_SGNR` flag), prose only as
///    fallback — a prose line can quote user content, a status token cannot;
/// 4. [`SignFailure::Unknown`] with the raw text. No rule maps onto a
///    plausible-looking arm to avoid an unknown.
pub fn classify(attempt: &SigningAttempt<'_>) -> SignFailure {
    // rc 0 is out of protocol: this classifier answers failures only, and a
    // caller that re-checks after a *successful* commit must not get a cause
    // invented for it. (errorscan has a Success arm; the signing lane's
    // success path never calls here, so the honest fallback is the right
    // answer for a misuse, and it carries the raw text.)
    if attempt.exit_code == 0 && !attempt.timed_out {
        return unknown(attempt);
    }

    let text = if attempt.stderr.is_empty() {
        attempt.stdout.unwrap_or(attempt.stderr)
    } else {
        attempt.stderr
    };
    let program = || attempt.gpg_program.map(str::to_string);

    // Pass 1 over the lines: git-level refusals beat everything (see ladder
    // doc), so they short-circuit before any gpg status parsing.
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if line.starts_with(LINE_CANNOT_SPAWN) {
            return SignFailure::GpgNotFound { program: program() };
        }
        if line.starts_with(LINE_FORMAT_INVALID) || line == LINE_SSH_KEY_REQUIRED {
            return SignFailure::SignatureFormatUnsupported;
        }
    }

    // Pass 2: parse the status tokens at fixed field positions. One struct
    // holds everything observed; the decision order lives in one place below
    // so the priority is auditable.
    let mut cancelled = false;
    let mut expired = false;
    let mut prompted = false;
    let mut failure_code: Option<u32> = None;
    let mut inv_sgnr_no_seckey = false;
    let mut inv_sgnr_no_pubkey = false;
    let mut expired_key_id: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        let Some(status) = line.strip_prefix(STATUS_PREFIX) else {
            continue;
        };
        // Status payloads may contain spaces (the user id in INV_SGNR), so
        // only the leading fields are ever indexed; `skip` keeps the uid out
        // of every comparison.
        let mut fields = status.split_whitespace();
        match fields.next() {
            // CANCELED_BY_USER is gpg's explicit "the user said no" —
            // measured live (probe P8).
            Some("CANCELED_BY_USER") => cancelled = true,
            Some("NEED_PASSPHRASE") | Some("NEED_PASSPHRASE_SYM") => prompted = true,
            // Verifier-side lines; on a signing run their absence is measured,
            // their presence comes from a future verify lane (arm doc). Field
            // layout (DETAILS): `EXPKEYSIG <keyid> <user-id…>`.
            Some("EXPKEYSIG") | Some("REVKEYSIG") => {
                expired = true;
                if let Some(k) = fields.next() {
                    // Fixed keyid field only, and only as hex: a poisoned or
                    // uid-shaped value is dropped, never rendered.
                    if (8..=40).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_hexdigit()) {
                        expired_key_id = Some(k.to_ascii_uppercase());
                    }
                }
            }
            Some("INV_SGNR") => {
                // Flag semantics observed on this machine: gpg emits 9 for the
                // no-secret-key block (fixture above), gpgsm 1 for the x509
                // no-public-key block (probe P7, ignored here — the prose tail
                // decides that case); 11 is DETAILS' documented "no pubkey".
                // Tertiary signal only, see the decision block.
                match fields.next().and_then(|f| f.parse::<u32>().ok()) {
                    Some(9) => inv_sgnr_no_seckey = true,
                    Some(11) => inv_sgnr_no_pubkey = true,
                    _ => {}
                }
            }
            // `FAILURE <op> <gpg_error_t>`: last field is the error value,
            // masked to the code before comparison (module doc).
            Some("FAILURE") => {
                failure_code = fields
                    .last()
                    .and_then(|f| f.parse::<u32>().ok())
                    .map(|v| v & GPG_CODE_MASK);
            }
            _ => {}
        }
    }

    // Decision order (auditable in one place; the ladder doc above is the
    // prose version).
    if attempt.timed_out {
        return SignFailure::GpgTimeout {
            program: program(),
            passphrase_prompted: prompted,
        };
    }
    if cancelled
        || matches!(
            failure_code,
            Some(GPG_ERR_CANCELED) | Some(GPG_ERR_FULLY_CANCELED)
        )
    {
        return SignFailure::CancelledByUser;
    }
    if expired
        || matches!(
            failure_code,
            Some(
                GPG_ERR_CERT_REVOKED
                    | GPG_ERR_CERT_EXPIRED
                    | GPG_ERR_KEY_EXPIRED
                    | GPG_ERR_SUBKEYS_EXP_OR_REV
            )
        )
    {
        return SignFailure::KeyExpiredOrRevoked {
            key_id: expired_key_id,
        };
    }
    match failure_code {
        Some(GPG_ERR_NO_SECKEY) => return SignFailure::NoSecretKey,
        Some(GPG_ERR_NO_PUBKEY) => return SignFailure::NoPublicKey,
        Some(GPG_ERR_BAD_PASSPHRASE | GPG_ERR_INV_PASSPHRASE | GPG_ERR_NO_PASSPHRASE) => {
            return SignFailure::GpgPassphraseRejected
        }
        // Explicit no-match list instead of `_ =>` so a new constant above
        // cannot silently change what an unmapped code does.
        Some(_) | None => {}
    }
    // Pass 3: prose fallback, prefix + exact reason tail only (module doc
    // explains why that is spoof-resistant).
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if let Some(kind) = prose_reason(line) {
            return kind;
        }
    }
    // INV_SGNR without any reason text: measured gpg blocks always carry a
    // prose/FAILURE reason, so this fires only on a future gpg that drops
    // them; still the token is machine-readable while the flag mapping is
    // only *partly* observed here, hence the last position before Unknown.
    if inv_sgnr_no_seckey {
        return SignFailure::NoSecretKey;
    }
    if inv_sgnr_no_pubkey {
        return SignFailure::NoPublicKey;
    }
    unknown(attempt)
}

/// Line-anchored prose rule: returns a cause only when the line *starts* with
/// one of the fixed refusal prefixes and *ends* with the exact gpg strerror
/// tail. The quoted identity (where present) sits strictly between the two
/// anchors, so it can neither create a match on its own (the prefixes are
/// gpg's, not the user's to print mid-line) nor flip the reason (the line
/// ends with gpg's own strerror, always the final field).
fn prose_reason(line: &str) -> Option<SignFailure> {
    // `gpg: signing failed: <reason>` and `gpgsm: signing failed: <reason>`
    // carry no user content at all: exact concatenation.
    for prefix in [LINE_GPG_SIGNING_FAILED, LINE_GPGSM_SIGNING_FAILED] {
        if let Some(rest) = line.strip_prefix(prefix) {
            // rest is the whole reason; exact-match strings below, no contains.
            if let Some(tag) = REASONS.iter().find(|(r, _)| *r == rest).map(|(_, t)| *t) {
                return Some(cause_of(tag));
            }
        }
    }
    // `gpg: skipped "<uid>": <reason>` / `gpgsm: can't sign using '<uid>':
    // <reason>`: match the closing-quote + ": <reason>" tail exactly.
    for (quote_prefix, quote) in [(LINE_GPG_SKIPPED, '"'), (LINE_GPGSM_CANT_SIGN, '\'')] {
        if !line.starts_with(quote_prefix) {
            continue;
        }
        for (reason, tag) in REASONS {
            let tail = format!("{}: {}", quote, reason);
            if line.ends_with(tail.as_str()) {
                return Some(cause_of(*tag));
            }
        }
    }
    None
}

/// Which cause a prose reason tail stands for. A tag rather than a stored
/// [`SignFailure`] because the expired arm carries a `key_id` the prose
/// never has (always `None` there).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReasonTag {
    NoSecretKey,
    NoPublicKey,
    Cancelled,
    BadPassphrase,
    ExpiredOrRevoked,
}

fn cause_of(tag: ReasonTag) -> SignFailure {
    match tag {
        ReasonTag::NoSecretKey => SignFailure::NoSecretKey,
        ReasonTag::NoPublicKey => SignFailure::NoPublicKey,
        ReasonTag::Cancelled => SignFailure::CancelledByUser,
        ReasonTag::BadPassphrase => SignFailure::GpgPassphraseRejected,
        ReasonTag::ExpiredOrRevoked => SignFailure::KeyExpiredOrRevoked { key_id: None },
    }
}

/// gpg strerror tails this build can print for signing failures (the strings
/// are the second tuple element of `gpg-error <code>` on this machine; the
/// "No secret key"/"No public key"/"Operation cancelled" shapes are additionally
/// measured verbatim in the fixtures). Kept in cause order for readability;
/// matching is exact-equality, never substring.
const REASONS: &[(&str, ReasonTag)] = &[
    ("No secret key", ReasonTag::NoSecretKey),
    ("No public key", ReasonTag::NoPublicKey),
    ("Operation cancelled", ReasonTag::Cancelled),
    ("Bad passphrase", ReasonTag::BadPassphrase),
    ("Key expired", ReasonTag::ExpiredOrRevoked),
    ("Certificate expired", ReasonTag::ExpiredOrRevoked),
    ("Certificate revoked", ReasonTag::ExpiredOrRevoked),
    (
        "All subkeys are expired or revoked",
        ReasonTag::ExpiredOrRevoked,
    ),
];

/// The honest fallback with the raw text preserved (clipped to the shared
/// ceiling, module docs).
fn unknown(attempt: &SigningAttempt<'_>) -> SignFailure {
    let text = if attempt.stderr.is_empty() {
        attempt.stdout.unwrap_or(attempt.stderr)
    } else {
        attempt.stderr
    };
    SignFailure::Unknown {
        exit_code: attempt.exit_code,
        detail: clip(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verbatim `git commit -S` with an identity that has no secret key,
    /// rc 128, no commit object written (measured twice: brief ground truth
    /// and probe re-run on this machine; the INV_SGNR user-id field is
    /// redacted exactly as in the brief).
    const FIX_NO_SECRET_KEY: &str = "error: gpg failed to sign the data:\n\
gpg: skipped \"P <p@example.com>\": No secret key\n\
[GNUPG:] INV_SGNR 9 <redacted>\n\
[GNUPG:] FAILURE sign 17\n\
gpg: signing failed: No secret key\n\
\n\
fatal: failed to write commit object\n";

    /// Verbatim `git -c gpg.program=/nonexistent commit -S`, rc 128.
    const FIX_CANNOT_SPAWN: &str =
        "error: cannot spawn C:/Program Files/Git/nonexistent: No such file or directory\n\
error: gpg failed to sign the data:\n\
(no gpg output)\n\
fatal: failed to write commit object\n";

    /// Probe P7 verbatim (`git -c gpg.format=x509 commit -S`, rc 128,
    /// GNUPGHOME path lines kept as captured).
    const FIX_X509_NO_PUBKEY: &str = "error: gpg failed to sign the data:\n\
gpgsm: keyblock resource '/d/item/ai-git/.tmp/gpga1probe/r2/D:\\\\item\\\\ai-git\\\\.tmp\\\\gpga1probe\\\\gnupg/pubring.kbx': No such file or directory\n\
[GNUPG:] ERROR add_keyblock_resource 50364497\n\
[GNUPG:] ERROR keydb_search 50331661\n\
gpgsm: can't sign using 'P <p@example.com>': No public key\n\
[GNUPG:] INV_SGNR 1 P <p@example.com>\n\
[GNUPG:] INV_RECP 1 P <p@example.com>\n\
\n\
fatal: failed to write commit object\n";

    /// Probe P6 verbatim (`git -c gpg.format=weirdfmt commit -S`, rc 128).
    const FIX_FORMAT_INVALID: &str = "error: invalid value for 'gpg.format': 'weirdfmt'\n\
fatal: unable to parse 'gpg.format' from command-line config\n";

    /// Probe P5 verbatim (`git -c gpg.format=ssh commit -S`, rc 128).
    const FIX_SSH_NO_KEY: &str =
        "fatal: either user.signingkey or gpg.ssh.defaultKeyCommand needs to be configured\n";

    /// Composed from machine-verified pieces only: the git-level wrapper
    /// lines (measured in FIX_NO_SECRET_KEY) around the canceled-run status
    /// lines measured live in probe P8 (`CANCELED_BY_USER`,
    /// `FAILURE <op> 33554531` with 33554531 & 0xFFFFFF = 99 per
    /// `gpg-error 83886179`/`gpg-error 33554531`, `Operation cancelled` from
    /// P8's prose). A real signing cancel differs only in the `<op>` word.
    const FIX_CANCELLED: &str = "error: gpg failed to sign the data:\n\
gpg: skipped \"P <p@example.com>\": Operation cancelled\n\
[GNUPG:] CANCELED_BY_USER\n\
[GNUPG:] FAILURE sign 33554531\n\
gpg: signing failed: Operation cancelled\n\
\n\
fatal: failed to write commit object\n";

    /// The anti-spoofing fixture: a real *cancelled* run whose identity
    /// string is the literal words `No secret key`. Both user-controlled
    /// carriers reproduce it verbatim (probe P-A2 proved gpg quotes it into
    /// `skipped` and `INV_SGNR` unchanged). A whole-blob `contains` would
    /// report NoSecretKey here.
    const FIX_SPOOFED_IDENTITY_CANCELLED: &str = "error: gpg failed to sign the data:\n\
gpg: skipped \"No secret key <spoof@example.com>\": Operation cancelled\n\
[GNUPG:] INV_SGNR 9 No secret key <spoof@example.com>\n\
[GNUPG:] CANCELED_BY_USER\n\
[GNUPG:] FAILURE sign 33554531\n\
gpg: signing failed: Operation cancelled\n\
\n\
fatal: failed to write commit object\n";

    fn attempt<'a>(code: i32, stderr: &'a str) -> SigningAttempt<'a> {
        SigningAttempt::new(code, stderr)
    }

    #[test]
    fn no_secret_key_measured_fixture() {
        let d = classify(&attempt(128, FIX_NO_SECRET_KEY));
        assert_eq!(d, SignFailure::NoSecretKey);
        assert_eq!(d.message_key(), "commit.sign.no_secret_key");
        assert_eq!(d.code(), "E_GPG_NO_SECRET_KEY");
        assert!(d.is_recognized());
    }

    #[test]
    fn gpg_not_found_carries_configured_program_and_existing_code() {
        use crate::ports;
        let a = SigningAttempt {
            gpg_program: Some("/nonexistent"),
            ..attempt(128, FIX_CANNOT_SPAWN)
        };
        let d = classify(&a);
        assert_eq!(
            d,
            SignFailure::GpgNotFound {
                program: Some("/nonexistent".into())
            }
        );
        // The one arm that reuses the existing constant: ports' E_GPG_FAILED
        // was minted for exactly this spawn-refusal corpus block.
        assert_eq!(d.code(), ports::E_GPG_FAILED);
        // Without caller context the arm still fires, program stays None.
        let bare = classify(&attempt(128, FIX_CANNOT_SPAWN));
        assert_eq!(bare, SignFailure::GpgNotFound { program: None });
    }

    #[test]
    fn cancelled_measured_status_tokens() {
        let d = classify(&attempt(128, FIX_CANCELLED));
        assert_eq!(d, SignFailure::CancelledByUser);
        assert_eq!(d.message_key(), "commit.sign.cancelled");
        assert_eq!(d.code(), "E_GPG_CANCELLED");
    }

    #[test]
    fn no_public_key_from_measured_x509_shape() {
        // The x509 block has no FAILURE line at all: only the tail-anchored
        // prose and INV_SGNR flag 1 (ignored) are available.
        let d = classify(&attempt(128, FIX_X509_NO_PUBKEY));
        assert_eq!(d, SignFailure::NoPublicKey);
        assert_eq!(d.message_key(), "commit.sign.no_public_key");
    }

    #[test]
    fn format_unsupported_both_measured_shapes() {
        assert_eq!(
            classify(&attempt(128, FIX_FORMAT_INVALID)),
            SignFailure::SignatureFormatUnsupported
        );
        let ssh = classify(&attempt(128, FIX_SSH_NO_KEY));
        assert_eq!(ssh, SignFailure::SignatureFormatUnsupported);
        assert_eq!(ssh.message_key(), "commit.sign.format_unsupported");
    }

    #[test]
    fn antispoof_poisoned_identity_does_not_flip_a_cancelled_run() {
        // The failure IS cancelled; the identity quotes "No secret key" in
        // both user-controlled carriers. Falsifies any contains()-style rule.
        let d = classify(&attempt(128, FIX_SPOOFED_IDENTITY_CANCELLED));
        assert_eq!(d, SignFailure::CancelledByUser);
    }

    #[test]
    fn antispoof_poisoned_identity_gpgsm_shape() {
        // gpgsm `can't sign using '<poisoned>': <reason>`: the real reason is
        // No public key and must win over nothing else; poisoning with a
        // *different* embedded cause must not override it either.
        let fixture = "error: gpg failed to sign the data:\n\
gpgsm: can't sign using 'No secret key <a@b>': No public key\n\
[GNUPG:] INV_SGNR 1 No secret key <a@b>\n\
fatal: failed to write commit object\n";
        assert_eq!(classify(&attempt(128, fixture)), SignFailure::NoPublicKey);
        // And the mirrored poison: real reason cancelled, embedded
        // no-secret-key text inside the quoted span including its own quote.
        let mirrored = "error: gpg failed to sign the data:\n\
gpgsm: can't sign using 'x: No secret key': Operation cancelled\n\
fatal: failed to write commit object\n";
        assert_eq!(
            classify(&attempt(128, mirrored)),
            SignFailure::CancelledByUser
        );
    }

    #[test]
    fn antispoof_identity_cannot_classify_unknown_output() {
        // No status token, no recognized prose: a blob stuffed with the
        // magic words still lands in Unknown.
        let fixture = "error: gpg failed to sign the data:\n\
gpg: hmm \"No secret key No public key Operation cancelled\": something new\n\
fatal: failed to write commit object\n";
        let d = classify(&attempt(128, fixture));
        assert!(matches!(d, SignFailure::Unknown { .. }));
        assert!(!d.is_recognized());
    }

    #[test]
    fn timeout_is_caller_supplied_and_carries_prompt_hint() {
        // Partial output from an unanswered prompt (prompt lines measured in
        // probe P8; the composition labelled as such). The classification is
        // keyed on timed_out, not on this text.
        let a = SigningAttempt {
            timed_out: true,
            gpg_program: Some("gpg"),
            ..attempt(128, "[GNUPG:] NEED_PASSPHRASE_SYM 9 3 10\n")
        };
        let d = classify(&a);
        assert_eq!(
            d,
            SignFailure::GpgTimeout {
                program: Some("gpg".into()),
                passphrase_prompted: true,
            }
        );
        assert_eq!(d.code(), "E_GPG_TIMEOUT");
        // Silent hang: prompted flag false — a different next step.
        let silent = SigningAttempt {
            timed_out: true,
            ..attempt(128, "")
        };
        assert_eq!(
            classify(&silent),
            SignFailure::GpgTimeout {
                program: None,
                passphrase_prompted: false,
            }
        );
    }

    #[test]
    fn timeout_outranks_text_causes_but_not_git_level_refusals() {
        // A hang is reported as a hang even if stale text names a cause —
        // only the caller saw the clock.
        let a = SigningAttempt {
            timed_out: true,
            ..attempt(128, FIX_NO_SECRET_KEY)
        };
        assert!(matches!(
            classify(&a),
            SignFailure::GpgTimeout {
                passphrase_prompted: false,
                ..
            }
        ));
        // A child that never started cannot hang: the spawn refusal wins.
        let b = SigningAttempt {
            timed_out: true,
            ..attempt(128, FIX_CANNOT_SPAWN)
        };
        assert!(matches!(classify(&b), SignFailure::GpgNotFound { .. }));
        // Same for the format refusal (git exited before gpg could prompt).
        let c = SigningAttempt {
            timed_out: true,
            ..attempt(128, FIX_FORMAT_INVALID)
        };
        assert!(matches!(
            classify(&c),
            SignFailure::SignatureFormatUnsupported
        ));
    }

    #[test]
    fn key_expired_via_failure_code_and_verifier_lines() {
        // UNMEASURED end-to-end (creating an expired keyring is forbidden on
        // this machine); failure code 153 decoded by installed libgpg-error.
        let by_code = classify(&attempt(
            128,
            "error: gpg failed to sign the data:\n[GNUPG:] FAILURE sign 153\n\
gpg: signing failed: Key expired\nfatal: failed to write commit object\n",
        ));
        assert_eq!(by_code, SignFailure::KeyExpiredOrRevoked { key_id: None });
        assert_eq!(by_code.message_key(), "commit.sign.key_expired_or_revoked");
        // Verifier-side REVKEYSIG line, keyid from the fixed field.
        let by_line = classify(&attempt(
            1,
            "[GNUPG:] REVKEYSIG 0123456789abcdef somebody <a@b>\n",
        ));
        assert_eq!(
            by_line,
            SignFailure::KeyExpiredOrRevoked {
                key_id: Some("0123456789ABCDEF".into())
            }
        );
        // Poisoned keyid field (not hex) is dropped, never rendered.
        let poisoned = classify(&attempt(1, "[GNUPG:] EXPKEYSIG not-a-keyid uid <a@b>\n"));
        assert_eq!(poisoned, SignFailure::KeyExpiredOrRevoked { key_id: None });
    }

    #[test]
    fn bad_passphrase_from_failure_code() {
        // UNMEASURED end-to-end; code 11 decoded by installed libgpg-error.
        let d = classify(&attempt(128, "[GNUPG:] FAILURE sign 11\n"));
        assert_eq!(d, SignFailure::GpgPassphraseRejected);
        assert_eq!(d.message_key(), "commit.sign.bad_passphrase");
        // And the prose tail, exact match.
        assert_eq!(
            classify(&attempt(128, "gpg: signing failed: Bad passphrase\n")),
            SignFailure::GpgPassphraseRejected
        );
    }

    #[test]
    fn unknown_preserves_raw_text_verbatim() {
        let fixture = "error: gpg failed to sign the data:\n\
gpg: brand-new refusal nobody has ever seen: No secret key\n\
fatal: failed to write commit object\n";
        let d = classify(&attempt(128, fixture));
        match &d {
            SignFailure::Unknown { exit_code, detail } => {
                assert_eq!(*exit_code, 128);
                assert_eq!(detail, fixture); // clip is a no-op below the ceiling.
            }
            other => panic!("expected Unknown, got {other:?}"),
        }
        assert_eq!(d.message_key(), "commit.sign.unknown");
        assert_eq!(d.code(), "E_GPG_FAILED");
        assert!(!d.is_recognized());
    }

    #[test]
    fn unknown_falls_back_to_stdout_and_rc0_is_out_of_protocol() {
        // Empty stderr must not lose the message.
        let a = SigningAttempt {
            stdout: Some("weird stdout"),
            ..attempt(128, "")
        };
        match classify(&a) {
            SignFailure::Unknown { detail, .. } => assert_eq!(detail, "weird stdout"),
            other => panic!("expected Unknown, got {other:?}"),
        }
        // rc 0 never gets an invented cause.
        let ok = attempt(0, FIX_NO_SECRET_KEY);
        assert!(matches!(classify(&ok), SignFailure::Unknown { .. }));
    }

    #[test]
    fn config_keys_match_the_git_protocol_surface() {
        // These five strings are git's documented config names (brief A1):
        // renaming one silently detaches the lane from git.
        assert_eq!(CONFIG_COMMIT_GPGSIGN, "commit.gpgsign");
        assert_eq!(CONFIG_TAG_GPGSIGN, "tag.gpgsign");
        assert_eq!(CONFIG_USER_SIGNINGKEY, "user.signingkey");
        assert_eq!(CONFIG_GPG_PROGRAM, "gpg.program");
        assert_eq!(CONFIG_GPG_FORMAT, "gpg.format");
    }

    #[test]
    fn message_key_is_unique_per_variant() {
        // One dotted key per arm, so the i18n catalogue cannot alias two
        // causes onto one sentence. (Codes deliberately share E_GPG_FAILED
        // for GpgNotFound/Unknown — documented on `code`.)
        let all = [
            SignFailure::GpgNotFound { program: None },
            SignFailure::GpgTimeout {
                program: None,
                passphrase_prompted: false,
            },
            SignFailure::NoSecretKey,
            SignFailure::NoPublicKey,
            SignFailure::KeyExpiredOrRevoked { key_id: None },
            SignFailure::CancelledByUser,
            SignFailure::GpgPassphraseRejected,
            SignFailure::SignatureFormatUnsupported,
            SignFailure::Unknown {
                exit_code: 128,
                detail: String::new(),
            },
        ];
        let keys: std::collections::BTreeSet<&str> = all.iter().map(|d| d.message_key()).collect();
        assert_eq!(keys.len(), all.len());
        assert!(keys.iter().all(|k| k.starts_with("commit.sign.")));
    }

    #[test]
    fn every_cause_except_a_user_cancel_offers_the_signing_settings() {
        // DESIGN.md 2.10.4's 签名失败 row is 「打开签名设置 / 本次不签名（确认）」. The
        // second verb belongs to the caller, so the engine's whole contribution is
        // this mapping — and the one arm that must not produce a button is the one
        // where nothing is broken. Enumerated explicitly rather than "all but one"
        // so a new arm cannot silently inherit a recovery without being thought about.
        use crate::domain::errorscan::Recovery;
        let causes = [
            SignFailure::GpgNotFound { program: None },
            SignFailure::GpgTimeout {
                program: None,
                passphrase_prompted: true,
            },
            SignFailure::NoSecretKey,
            SignFailure::NoPublicKey,
            SignFailure::KeyExpiredOrRevoked { key_id: None },
            SignFailure::GpgPassphraseRejected,
            SignFailure::SignatureFormatUnsupported,
            SignFailure::Unknown {
                exit_code: 128,
                detail: "some prose a future gpg invented".to_string(),
            },
        ];
        for cause in &causes {
            assert_eq!(
                cause.recovery(),
                Some(Recovery::OpenSigningSettings),
                "{:?} must reach the page that shows the signing config",
                cause.message_key()
            );
        }
        assert_eq!(SignFailure::CancelledByUser.recovery(), None);
    }

    #[test]
    fn good_sig_tokens_never_classify_as_a_cause() {
        // GOODSIG/BADSIG belong to the verifier lane; a signing run emitting
        // one must not get a signing cause from it (BAD_PASSPHRASE is 11,
        // BAD_SIGNATURE 8 is verifier-side and unmapped on purpose).
        let d = classify(&attempt(128, "[GNUPG:] BADSIG 4 0123456789abcdef name\n"));
        assert!(matches!(d, SignFailure::Unknown { .. }));
    }
}
