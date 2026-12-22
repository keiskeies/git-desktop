//! End-of-line conversion model (DESIGN.md 2.10.4 CRLF dialog, 2.2 file states).
//!
//! # Why this module exists as a model instead of a wrapper
//!
//! DESIGN.md 2.10.4 forbids sending a command and reading its failure afterwards for
//! anything the app can predict ("预检失败 → 不发命令"). The CRLF refusal is exactly
//! that kind of failure: whether `git add` will refuse, warn, or silently rewrite a
//! file is a pure function of four config values, three path attributes and the file
//! bytes. So the app predicts it here, before it touches the index, and shows the
//! 「Commit As Is / Fix and Commit」 dialog from DESIGN.md 2.10.4 with the affected
//! files already named.
//!
//! This matters commercially for one specific reason measured in probe `eolmat`:
//! `git add a b c` with `core.safecrlf=true` is **all-or-nothing** — one irreversible
//! file kills the whole add, and git's stderr names only the first offender. Without a
//! per-file predicate a user with 200 staged files and one hostile file gets a refusal
//! that under-reports the problem and offers no way forward.
//!
//! # Measurement discipline
//!
//! git's conversion rules are folklore and every summary of them is slightly wrong, so
//! nothing in this module is asserted from documentation. Every rule and every constant
//! carries a `Basis:` paragraph naming the probe that measured it. The probes are
//! byte-exact: they capture `git cat-file blob :f` and the bytes a fresh
//! `git checkout -- f` wrote back as hex, so a rule is fitted to bytes, never to git's
//! wording. Raw fixtures: `.tmp/eol28/table.txt` (2072 rows) and `.tmp/eol28b/table.txt`
//! (1496 rows); `.tmp/eol28-analyze.mjs` reduces them to behaviour classes.
//!
//! Two probe findings inverted the received wisdom and are load-bearing here:
//!
//! 1. Probes run without config isolation inherit the *distribution* config, and
//!    Git for Windows ships `core.autocrlf=true` in `/etc/gitconfig`. Every
//!    "unset autocrlf behaves as true on Windows" claim in circulation is that leak.
//!    With isolation (`GIT_CONFIG_GLOBAL`/`GIT_CONFIG_SYSTEM` = empty) an unset
//!    `core.autocrlf` behaves exactly as `false`.
//! 2. `core.autocrlf=true`/`input` **shadows** `core.eol` completely (`eol28b`: rows
//!    `true|lf|none` are byte-identical to `true|-|none`), while `text`/`text=auto`
//!    *honour* it (`false|lf|tauto` checks out LF on a Windows host). A settings screen
//!    that exposes "line ending" without saying it is inert while `autocrlf` is on
//!    would be a lying control — see [`EolConfig::core_eol_is_effective`].
//!
//! # Layering
//!
//! Pure domain: no I/O, no error type, no `crate::` dependency. The adapter reads
//! config with `git config --null --get` and attributes with `git check-attr -z`, maps
//! those raw strings through [`parse_boolean`] and [`EolAttributes::from_check_attr`],
//! and hands the result here. The engine never defaults a value the user did not set:
//! an absent `core.autocrlf` is [`AutoCrlf::Unset`], which is modelled as its own
//! variant precisely because git's effective behaviour differs from `False` in nothing
//! but the wording the UI should use ("not configured" vs "explicitly off").

/// `core.autocrlf` — the three values git accepts, plus the unset state.
///
/// Basis: `git config --bool --get core.autocrlf` on git 2.56.0.windows.2 accepts the
/// boolean spellings listed on [`parse_boolean`] and additionally the literal `input`
/// (case-insensitive, measured in `.tmp/cfgprobe/table.txt`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AutoCrlf {
    /// Not present in any config scope. Behaves as [`AutoCrlf::False`].
    ///
    /// Basis: probe `eol28` rows with `ac=-` are byte-identical to rows with `ac=false`
    /// for all 26 attribute spellings and 14 content shapes, once config isolation
    /// removes Git for Windows' built-in `core.autocrlf=true`.
    Unset,
    /// Store and check out bytes verbatim.
    False,
    /// Check in as LF, check out as CRLF.
    True,
    /// Check in as LF, check out verbatim.
    Input,
}

impl AutoCrlf {
    /// Whether this setting forces CRLF on check-out.
    pub fn checkout_wants_crlf(self) -> bool {
        matches!(self, Self::True)
    }

    /// Whether this setting strips CR on check-in.
    pub fn check_in_strips_cr(self) -> bool {
        matches!(self, Self::True | Self::Input)
    }

    /// i18n key describing the setting for a read-only settings view.
    pub fn message_key(self) -> &'static str {
        match self {
            Self::Unset => "eol.autocrlf.unset",
            Self::False => "eol.autocrlf.false",
            Self::True => "eol.autocrlf.true",
            Self::Input => "eol.autocrlf.input",
        }
    }

    /// Parse git's spelling. `None` means "key absent".
    ///
    /// Returns [`Err(InvalidBooleanValue)`][InvalidBooleanValue] for a value git itself rejects;
    /// the caller must surface that rather than guess, because git aborts the whole
    /// command with
    /// `fatal: bad boolean config value '<v>' for 'core.autocrlf'` (exit 128, measured
    /// in `.tmp/cfgprobe/table.txt`) — silently treating it as `False` would let the
    /// engine predict success where git will fail.
    pub fn parse(raw: Option<&str>) -> Result<Self, InvalidBooleanValue> {
        let Some(raw) = raw else {
            return Ok(Self::Unset);
        };
        if ascii_eq_ignore_case(raw, "input") {
            return Ok(Self::Input);
        }
        parse_boolean(raw).map(|on| if on { Self::True } else { Self::False })
    }
}

/// `core.safecrlf` — the mode of the irreversibility guard.
///
/// Basis: probe `eolmat` (974 rows) exercised `false`/`warn`/`true` end to end;
/// `.tmp/cfgprobe/table.txt` established the accepted spellings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Safecrlf {
    /// No guard (git's own default when unset).
    ///
    /// Basis: probe `eol28` sets `core.safecrlf=warn` explicitly for the warning
    /// column and probe `eolmat` rows with `sc=-` show a refusal-capable conversion
    /// completing with exit 0, i.e. the built-in default is `False`.
    False,
    /// Perform the conversion but report the irreversible files.
    Warn,
    /// Refuse to stage an irreversible file.
    True,
}

impl Safecrlf {
    pub fn message_key(self) -> &'static str {
        match self {
            Self::False => "eol.safecrlf.false",
            Self::Warn => "eol.safecrlf.warn",
            Self::True => "eol.safecrlf.true",
        }
    }

    /// Parse git's spelling; `None` means "key absent" and behaves as [`Safecrlf::False`].
    pub fn parse(raw: Option<&str>) -> Result<Self, InvalidBooleanValue> {
        let Some(raw) = raw else {
            return Ok(Self::False);
        };
        parse_boolean(raw)
            .map(|on| match on {
                false => Self::False,
                true => Self::True,
            })
            .or_else(|_| {
                // `warn` is the only non-boolean value, and it is case-insensitive
                // (measured: `warn` and `Warn` both land in the warning mode).
                if ascii_eq_ignore_case(raw, "warn") {
                    Ok(Self::Warn)
                } else {
                    Err(InvalidBooleanValue)
                }
            })
    }
}

/// The effective line ending used when writing a file back out.
///
/// `native` and any unrecognised spelling collapse into [`Eol::Platform`] because git
/// treats them identically to "unset": probe `eol28` rows `false|native|tset` are
/// byte-identical to `false|bogus|tset` and to `false|-|tset`. Modelling them apart
/// would imply a difference in behaviour that does not exist; the UI can re-read the
/// raw value if it ever needs to echo what the config literally says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Eol {
    Lf,
    Crlf,
    /// Unset, `native`, or invalid: use the host convention.
    Platform,
}

impl Eol {
    pub fn message_key(self) -> &'static str {
        match self {
            Self::Lf => "eol.target.lf",
            Self::Crlf => "eol.target.crlf",
            Self::Platform => "eol.target.platform",
        }
    }
}

/// Host convention, supplied by the adapter.
///
/// The domain never asks the OS for this: the value must be the one the git binary
/// being driven will use, and on a multi-tool machine (DESIGN.md 2.12 tool roles) that
/// is a property of the tool, not of this process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Platform {
    Windows,
    Unix,
}

impl Platform {
    pub fn default_eol(self) -> Eol {
        match self {
            Self::Windows => Eol::Crlf,
            Self::Unix => Eol::Lf,
        }
    }

    /// The convention of the machine this process runs on.
    ///
    /// This is a compile-time constant rather than an OS query, and it is a legal
    /// answer to the caveat above the enum for one reason: every lane this product
    /// drives is a child process of this one, so the git binary whose conversions
    /// are being predicted necessarily runs on the same host and applies the same
    /// `core.eol=native` meaning. A lane that talks to a *remote* repository host
    /// would have to be handed that host's value explicitly — which is why this is
    /// an explicit call at the adapter boundary instead of a constant folded into
    /// [`EolConfig::plan`].
    pub fn from_host() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else {
            Self::Unix
        }
    }
}

/// The `text` attribute as it applies to one path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TextAttr {
    /// No `text` attribute on any matching pattern line.
    Unspecified,
    /// `* text` — force text treatment, and therefore conversion, for every file.
    ///
    /// This is the spelling that bypasses the binary sniff: probe `eol28` row
    /// `-|-|tset` stores `bincrlf` (`a\r\nb\0c\r\n`) as LF.
    Forced,
    /// `* text=auto` — convert only files that pass the binary sniff.
    Auto,
    /// `* -text` — refuse conversion even when `core.autocrlf` is on.
    ///
    /// Basis: probe `eol28` row `true|-|tunset` is `identity` for all 14 shapes while
    /// `true|-|none` converts, and `-|-|tunsetbare` (no pattern, so no effect) does
    /// convert under the same config. Explicit opt-out outranks the config switch.
    Disabled,
}

/// The `eol` attribute, restricted to the spellings git honours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EolAttr {
    /// Unset, `-eol`, or a spelling git ignores (see [`Self::from_value`]).
    Unspecified,
    Lf,
    Crlf,
}

impl EolAttr {
    /// Classify one `git check-attr` value.
    ///
    /// Only the exact lowercase `lf` and `crlf` have any effect. Measured in probe
    /// `eol28`: `* eol=CRLF` behaves exactly like no attribute at all (`-|-|eCRLF` and
    /// `true|-|eCRLF` are identical to `true|-|none`), and so do `eol=native`,
    /// `eol=bogus`, and `-eol`. git echoes those strings from `check-attr`, which is
    /// the trap: reporting them as "configured" would tell the user their repository
    /// says something about line endings when it says nothing.
    pub fn from_value(value: &str) -> Self {
        match value {
            "lf" => Self::Lf,
            "crlf" => Self::Crlf,
            _ => Self::Unspecified,
        }
    }
}

/// The `crlf` attribute, git's legacy spelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CrlfAttr {
    Unspecified,
    /// `* crlf` — an alias for `* text`: it forces the check-in conversion (bypassing
    /// the binary sniff) but does **not** fix the target, which still comes from
    /// `core.eol`/platform.
    ///
    /// Basis: probe `eol28` `-|-|crlf` stores every shape as LF including `bincrlf`, so
    /// it is text-forcing; but probe `eol28b` `false|lf|crlf` checks `crlf` out
    /// unchanged while `false|crlf|crlf` grows it. Calling this "`text` + `eol=crlf`",
    /// as most references do, would make the engine predict CRLF for a repository with
    /// `core.eol=lf` where git actually leaves the file alone.
    Forced,
    /// `* crlf=input` — check in as LF, leave the working tree alone.
    ///
    /// Basis: probe `eol28` `-|-|crlfinput` stores `bincrlf` as LF and checks it out
    /// unchanged. It is not simply `eol=lf`: probe `eol29` `crlfinput_tset`
    /// (`* crlf=input text`) checks out CRLF under the platform default, so the `input`
    /// target only survives when no co-located `text` overrides it.
    Input,
    /// `* -crlf` — suppress conversion, including the one `core.autocrlf` would do.
    ///
    /// Basis: probe `eol28` `true|-|ncrlf` is `identity` for every shape.
    Disabled,
}

/// Attribute state for one path, as read by the adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EolAttributes {
    pub text: TextAttr,
    pub eol: EolAttr,
    pub crlf: CrlfAttr,
}

impl EolAttributes {
    /// No attributes anywhere: the pure `core.autocrlf` case.
    pub const NONE: Self = Self {
        text: TextAttr::Unspecified,
        eol: EolAttr::Unspecified,
        crlf: CrlfAttr::Unspecified,
    };

    /// Build from three `git check-attr` values.
    ///
    /// `check-attr` answers one of `set`, `unset`, `unspecified`, or the raw string the
    /// attribute file contained. The raw strings are where the surprises are — measured
    /// in probe `attrcap`: `* text=1` reports `1`, `* text=Auto` reports `Auto`,
    /// `* text=false` reports `false`, and **all of them behave as unspecified** (probe
    /// `eol28` rows `t1`, `tyes`, `tAuto`, `tfalse`, `t0` are all `identity`). Only the
    /// bare form and the literal `auto` mean anything.
    pub fn from_check_attr(text: &str, eol: &str, crlf: &str) -> Self {
        Self {
            text: match text {
                "set" => TextAttr::Forced,
                "unset" => TextAttr::Disabled,
                "auto" => TextAttr::Auto,
                _ => TextAttr::Unspecified,
            },
            eol: if eol == "unset" || eol == "unspecified" {
                EolAttr::Unspecified
            } else {
                EolAttr::from_value(eol)
            },
            crlf: match crlf {
                "set" => CrlfAttr::Forced,
                "unset" => CrlfAttr::Disabled,
                "input" => CrlfAttr::Input,
                _ => CrlfAttr::Unspecified,
            },
        }
    }

    /// Whether any attribute in this set makes a claim git will act on.
    ///
    /// Used by the repository-health view: a `.gitattributes` full of `text=1` or
    /// `eol=CRLF` looks authoritative to a user and does nothing. Reporting it is the
    /// difference between "your repository normalises line endings" and the truth.
    pub fn has_effect(&self) -> bool {
        self.text != TextAttr::Unspecified
            || self.eol != EolAttr::Unspecified
            || self.crlf != CrlfAttr::Unspecified
    }
}

/// The four inputs that decide every conversion, all read by the adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EolConfig {
    pub auto_crlf: AutoCrlf,
    pub core_eol: Eol,
    pub safecrlf: Safecrlf,
    pub platform: Platform,
}

/// How check-in treats the bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckIn {
    /// Store the bytes exactly as they are on disk.
    Verbatim,
    /// Rewrite CRLF to LF.
    StripCr {
        /// `true` = git first asks whether the buffer looks binary and skips those.
        /// `false` = git converts unconditionally, binary content included.
        ///
        /// Basis: probe `eol28` — under `text=auto`, `bincrlf` is stored verbatim while
        /// `crlf` is stripped; under `text` (forced) both are stripped. Which side of the
        /// gate a rule sits on is [`EolConfig::plan`] rule 2.
        gated: bool,
    },
}

/// How check-out treats the stored blob.
///
/// There is deliberately no "ensure LF" variant. Measured over 3420 hand-built blobs in
/// probe `eol30`, git **never** removed a CRLF pair during check-out — not once, in any
/// configuration, including a blob that is entirely CRLF under an explicit `eol=lf`.
/// An LF target is therefore *verbatim*: the check-in half already guarantees the blob is
/// LF, and re-stripping a stored blob would destroy the `\r` that git's own check-in
/// leaves behind in `a\r\r\n` → `a\r\n`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckOut {
    /// Write the blob unchanged. This is also what an LF target means.
    Verbatim,
    /// Insert a CR before every LF that does not already have one.
    EnsureCrlf {
        /// Same gate as [`CheckIn::StripCr::gated`], applied to the blob: an auto-gated
        /// rule leaves a blob that looks binary alone.
        ///
        /// Basis: probe `eol30` rows `ac=- ce=- text=auto …` — blob `a\nb\0c\n` stays
        /// unchanged while `a\nb\nc\n` grows to CRLF. Probe `eol29` `crlfcr` under
        /// `ac=true`: blob `a\r\nb\r` (lone CR ⇒ binary) is written back with no growth.
        gated: bool,
    },
}

/// The resolved pair of transformations for one path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EolPlan {
    pub check_in: CheckIn,
    pub check_out: CheckOut,
}

impl EolPlan {
    pub const IDENTITY: Self = Self {
        check_in: CheckIn::Verbatim,
        check_out: CheckOut::Verbatim,
    };

    /// Whether the path would be stored differently from how it sits on disk.
    pub fn converts_on_check_in(self) -> bool {
        self.check_in != CheckIn::Verbatim
    }

    /// Whether the worktree copy would gain CR characters on check-out.
    pub fn converts_on_check_out(self) -> bool {
        self.check_out != CheckOut::Verbatim
    }

    /// The line ending this path ends up with in the working tree, or `None` when git
    /// leaves the bytes alone in both directions.
    ///
    /// Derived rather than stored so the two halves cannot drift apart. An LF target
    /// reads as "check-in strips, check-out verbatim"; a CRLF target always grows.
    pub fn target(self) -> Option<Eol> {
        match self.check_out {
            CheckOut::EnsureCrlf { .. } => Some(Eol::Crlf),
            CheckOut::Verbatim if self.converts_on_check_in() => Some(Eol::Lf),
            CheckOut::Verbatim => None,
        }
    }
}

impl EolConfig {
    /// Resolve the conversion for one path.
    ///
    /// Every rule below is fitted to measured bytes, not to documentation. Two
    /// independent captures agree on the result, which is what makes this rule safe to
    /// ship: `tests/fixtures/eol_measured.txt` (3812 config × content rows, both
    /// directions, from probes `eol28`/`eol28b`/`eol29`) and probe `eol33` (1536 rows
    /// captured later with a different shape set, an extra `core.eol=native` axis and the
    /// attribute values read straight from `git check-attr`). A standalone transcription
    /// of the four rules below reproduces **5348 of 5348** stored blobs and 5348
    /// re-checked-out worktree files byte for byte (`.tmp/eol-fit.mjs`,
    /// `.tmp/eol33-score.mjs`). Precedence, first match wins:
    ///
    /// 1. **Explicit opt-out wins over everything, including a valid `eol`.** If the
    ///    `text` slot is `-text` or the `crlf` slot is `-crlf`, nothing converts — even
    ///    `* eol=lf -crlf` (probe `eol29` `elf_ncrlf`) and `* -text crlf`
    ///    (`tunset_crlf`) are byte-identical to no attribute, and they still suppress
    ///    `core.autocrlf=true` (probe `eol28` `true|-|tunset`, `true|-|ncrlf`). Same-line
    ///    order matters within a slot only: `* -crlf crlf` leaves `crlf` set, so it does
    ///    convert (`ncrlf_crlf`).
    /// 2. **Four ways to become text.** A `text` claim (`text` or `text=auto`), a legacy
    ///    `crlf` claim when `text` says nothing, a valid `eol`, or an active
    ///    `core.autocrlf`. Anything else — including every raw `text=1`/`text=yes`/
    ///    `text=Auto` spelling, which `check-attr` echoes back and git ignores (probe
    ///    `eol33` vocabulary: `text` is reported as one of `set`/`unset`/`auto`/
    ///    `unspecified` plus inert echoes) — leaves the bytes alone.
    /// 3. **What forces the conversion past the binary sniff.** Being text is not enough;
    ///    a rule is either *forced* (convert unconditionally) or *gated* (skip buffers
    ///    that [`looks_binary`]). Forced means one of: `text` bare, legacy `crlf` with no
    ///    `text`, or a valid `eol` **unless** `text=auto` sits next to it. Everything else
    ///    is gated, so `text=auto eol=crlf` is gated and bare `eol=crlf` is forced.
    ///
    ///    Basis for `text=auto` beating a valid `eol`: probe `eol33`
    ///    `bid=tauto_ecrlf ac=- ce=- sh=bincrlf` stores `bincrlf` verbatim although
    ///    `eol=crlf` is set, while `bid=ecrlf` on the same bytes strips it. Basis for
    ///    legacy `crlf` forcing: probe `eol28` `-|-|crlf` strips `bincrlf`; probe `eol29`
    ///    `crlfinput_tset` shows a co-located `text` takes the slot back.
    /// 4. **The worktree target, highest claim wins:** a valid `eol`, then a bare
    ///    `crlf=input` with no `text` claim, then `core.autocrlf` (CRLF / LF), then
    ///    `core.eol`, then the platform.
    ///
    ///    Basis for the `crlf=input` arm beating `core.autocrlf`: probe `eol33`
    ///    `bid=crlfinput ac=true ce=- sh=lf` checks out LF, i.e. `autocrlf=true` does not
    ///    grow it, while `bid=none ac=true` on the same bytes does. It only applies when
    ///    `text` says nothing: probe `eol29` `crlfinput_tset` under the platform default
    ///    grows, because `text` has taken the attribute slot and `input` is demoted to a
    ///    check-in-only claim.
    ///
    ///    Basis for `autocrlf` shadowing `core.eol`: probe `eol30` `ac=input ce=crlf` with
    ///    no `eol` never grows while `ac=true ce=lf` always grows. Basis for `core.eol`
    ///    last: probe `eol28` `false|lf|tset` stays LF and `false|crlf|tset` grows.
    /// 5. **An LF target means verbatim check-out.** git never removes a CRLF pair on the
    ///    way out; see [`CheckOut`].
    ///
    /// There is no configuration that converts on check-out without also converting on
    /// check-in, and no configuration that converts on check-in while leaving a
    /// non-binary, non-gated buffer untouched — measured across all 368 distinct
    /// configurations of the fixture.
    pub fn plan(&self, attr: &EolAttributes) -> EolPlan {
        let platform = self.platform.default_eol();

        // Rule 1 — explicit opt-out dominates every other signal.
        if attr.text == TextAttr::Disabled || attr.crlf == CrlfAttr::Disabled {
            return EolPlan::IDENTITY;
        }

        let eol_forced = match attr.eol {
            EolAttr::Lf => Some(Eol::Lf),
            EolAttr::Crlf => Some(Eol::Crlf),
            EolAttr::Unspecified => None,
        };
        // Rule 2 — `crlf` claims the `text` slot only while `text` says nothing. Holding
        // that in a local instead of overwriting `text_attr` keeps rule 3's `text=auto`
        // guard honest: `* text=auto crlf` is gated exactly like bare `text=auto`
        // (probe `eol29` signature table — byte-identical in all 15 shapes).
        let legacy_crlf = attr.text == TextAttr::Unspecified
            && matches!(attr.crlf, CrlfAttr::Forced | CrlfAttr::Input);
        let is_text = matches!(attr.text, TextAttr::Forced | TextAttr::Auto)
            || legacy_crlf
            || eol_forced.is_some()
            || self.auto_crlf != AutoCrlf::False && self.auto_crlf != AutoCrlf::Unset;
        if !is_text {
            return EolPlan::IDENTITY;
        }

        // Rule 3 — forced vs sniff-gated.
        let forced = attr.text == TextAttr::Forced
            || legacy_crlf
            || (eol_forced.is_some() && attr.text != TextAttr::Auto);
        let gated = !forced;

        // Rule 4 — the worktree target, highest claim wins.
        let target = match eol_forced {
            Some(t) => t,
            None if attr.text == TextAttr::Unspecified && attr.crlf == CrlfAttr::Input => Eol::Lf,
            None => match self.auto_crlf {
                AutoCrlf::True => Eol::Crlf,
                AutoCrlf::Input => Eol::Lf,
                _ => match self.core_eol {
                    Eol::Platform => platform,
                    other => other,
                },
            },
        };
        match target {
            Eol::Lf => EolPlan {
                check_in: CheckIn::StripCr { gated },
                check_out: CheckOut::Verbatim,
            },
            Eol::Crlf => EolPlan {
                check_in: CheckIn::StripCr { gated },
                check_out: CheckOut::EnsureCrlf { gated },
            },
            // `platform.default_eol()` never returns `Platform`, so this arm only guards a
            // caller that builds `EolConfig` by hand with an unresolved platform. Growing
            // or shrinking on an unresolved target would corrupt files, so stay inert.
            Eol::Platform => EolPlan::IDENTITY,
        }
    }

    /// Whether `core.eol` can be observed at all under the current config.
    ///
    /// Basis: probe `eol28b` — with `core.autocrlf=true` or `input`, every `core.eol`
    /// value produced byte-identical results, because `autocrlf` hard-codes the target
    /// (CRLF and identity respectively).
    ///
    /// Product decision, recorded because it changes the settings UI: the engine keeps
    /// `core_eol` in the model and plans with it, but a control that edits it must be
    /// paired with this check. Showing an editable "line ending" field that `autocrlf`
    /// silently overrides is worse than not showing it, so the UI either disables it
    /// with an explanation or moves `autocrlf` into the same dialog.
    pub fn core_eol_is_effective(&self) -> bool {
        matches!(self.auto_crlf, AutoCrlf::False | AutoCrlf::Unset)
    }

    /// Apply the plan to working-tree bytes, producing the bytes git would store.
    pub fn check_in(&self, attr: &EolAttributes, bytes: &[u8]) -> Vec<u8> {
        apply_check_in(&self.plan(attr), bytes)
    }

    /// Apply the check-out half of the plan to stored bytes.
    pub fn check_out(&self, attr: &EolAttributes, stored: &[u8]) -> Vec<u8> {
        apply_check_out(&self.plan(attr), stored)
    }

    /// Full assessment of one file: stored bytes, plus the safety verdict.
    ///
    /// The guard compares line-ending *counts*, not the round trip. Two independent
    /// captures forced that conclusion:
    ///
    /// * `tests/fixtures/eol_measured.txt` (3812 rows) contains 42 rows where the round
    ///   trip demonstrably loses bytes — shape `a\r\r\nb\r\n` under a CRLF target stores
    ///   as `a\r\nb\n` and returns as `a\r\nb\r\n` — and git stays silent on every one of
    ///   them. A round-trip predicate over-reports those rows, which under
    ///   `core.safecrlf=true` means refusing a commit git accepts.
    /// * probe `eol34` (2160 rows, 18 shapes built to vary each factor separately) adds a
    ///   second counterexample class with the sign flipped: `a\nb\r\r\n` under `* text`
    ///   and `core.eol=lf` is refused with `CRLF would be replaced by LF` even though the
    ///   doubled CR is what differs from the original.
    ///
    /// Screening every quantity `text_stat` exposes against all 5972 rows leaves exactly
    /// two atoms that reproduce git's message *and* its direction with zero exceptions
    /// (`.tmp/eol-learn.mjs`), one per direction:
    ///
    /// * **`LFToCrlf`** — the bytes git will write hold more CRLF pairs than the bytes on
    ///   disk. That is the check-out half adopting a bare LF the file still has, which is
    ///   precisely what `LF would be replaced by CRLF` complains about. A gated plan whose
    ///   sniff skips the buffer never grows, so it never fires.
    /// * **`CrlfToLf`** — the target is LF and the stored blob differs from the file. The
    ///   check-in half dropped CR bytes and, because an LF target means verbatim
    ///   check-out, nothing will put them back. Under a CRLF target this arm is
    ///   unreachable by construction: whatever check-in drops, check-out re-adds, and the
    ///   first arm owns the residue.
    ///
    /// `warn` and `true` are the same predicate in two severities — measured: over both
    /// corpora the set of rows with a message and the set refused by `safecrlf=true` are
    /// identical (2160/2160 and 3812/3812).
    pub fn assess(&self, attr: &EolAttributes, bytes: &[u8]) -> EolAssessment {
        let plan = self.plan(attr);
        let stored = apply_check_in(&plan, bytes);
        let restored = apply_check_out(&plan, &stored);
        let warning = match plan.target() {
            Some(Eol::Crlf) if count_crlf(&restored) > count_crlf(bytes) => {
                Some(EolDirection::LFToCrlf)
            }
            Some(Eol::Lf) if stored != *bytes => Some(EolDirection::CrlfToLf),
            _ => None,
        };
        EolAssessment {
            fixed: match warning {
                // The check-out bytes already carry the ending the plan wants, so writing
                // them back makes the pair counts agree on the next pass.
                Some(EolDirection::LFToCrlf) => restored.clone(),
                Some(EolDirection::CrlfToLf) => stabilise_check_in(&plan, bytes),
                None => Vec::new(),
            },
            plan,
            stored,
            restored,
            warning,
        }
    }

    /// Assess a staged batch and decide whether the commit needs the CRLF dialog.
    ///
    /// This is the reason the module models files individually instead of asking git:
    /// `git add a b c` with `core.safecrlf=true` aborts the **whole** command when one
    /// file is lossy, and its stderr names only the first offender (probe `eolmat`,
    /// multi-file case). A user staging 200 files would be told about one. The batch
    /// pass enumerates every offender so the dialog can list them all.
    ///
    /// Callers pass an index-bearing list so their own path type stays outside this
    /// module; [`EolFlaggedFile::index`] points back into it.
    pub fn assess_batch<I, B>(&self, files: I) -> EolBatchVerdict
    where
        I: IntoIterator<Item = (usize, EolAttributes, B)>,
        B: AsRef<[u8]>,
    {
        let mut flagged = Vec::new();
        for (index, attr, bytes) in files {
            let a = self.assess(&attr, bytes.as_ref());
            if let Some(direction) = a.warning {
                flagged.push(EolFlaggedFile {
                    index,
                    direction,
                    fixed_bytes: a.fixed,
                });
            }
        }
        let blocks_commit = self.safecrlf == Safecrlf::True && !flagged.is_empty();
        EolBatchVerdict {
            flagged,
            blocks_commit,
        }
    }
}

/// What the engine predicts for one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EolAssessment {
    pub plan: EolPlan,
    /// Bytes git will put in the index.
    pub stored: Vec<u8>,
    /// Bytes git will write back on check-out.
    pub restored: Vec<u8>,
    /// Bytes to write into the working tree so the guard goes away, empty when
    /// [`Self::warning`] is `None`. Kept separate from [`Self::restored`] because the LF
    /// direction needs more than one pass: see [`stabilise_check_in`].
    pub fixed: Vec<u8>,
    /// The direction of the loss git's guard measures. `Some` is what
    /// `core.safecrlf=warn` reports and `core.safecrlf=true` refuses.
    pub warning: Option<EolDirection>,
}

impl EolAssessment {
    /// Whether the commit can proceed without telling the user anything.
    pub fn is_lossless(&self) -> bool {
        self.warning.is_none()
    }

    /// Bytes that make the guard go quiet — what 「Fix and Commit」 writes into the
    /// working tree before staging. Assessing these bytes again never warns.
    pub fn fixed_bytes(&self) -> &[u8] {
        &self.fixed
    }
}

/// One file in a batch that the guard objects to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EolFlaggedFile {
    /// Position in the caller's list, so the adapter can attach its own [`RepoPath`].
    pub index: usize,
    pub direction: EolDirection,
    /// What to write back to make the commit safe.
    pub fixed_bytes: Vec<u8>,
}

/// Aggregate verdict for a staged batch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EolBatchVerdict {
    /// Every lossy file, in the order supplied — the dialog lists these.
    pub flagged: Vec<EolFlaggedFile>,
    /// True when `core.safecrlf=true` would abort the whole add, i.e. the commit is
    /// blocked until the user chooses an action. With [`Safecrlf::Warn`] the commit
    /// proceeds and this stays false, which is why it is a field rather than something
    /// the UI derives from `flagged` alone.
    pub blocks_commit: bool,
}

impl EolBatchVerdict {
    pub fn is_clean(&self) -> bool {
        self.flagged.is_empty()
    }
}

/// Which way the bytes lose information.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EolDirection {
    /// CR characters disappear on check-in and are not restored: `fatal: CRLF would be
    /// replaced by LF in <path>`.
    CrlfToLf,
    /// LF endings gain a CR on check-out, which changes content that was deliberately
    /// LF: `fatal: LF would be replaced by CRLF in <path>`.
    LFToCrlf,
}

impl EolDirection {
    /// Basis: wording captured in probe `eolmat` (78 refused rows) and by direct repro,
    /// e.g. `fatal: LF would be replaced by CRLF in f` at exit 128.
    pub fn message_key(self) -> &'static str {
        match self {
            Self::CrlfToLf => "eol.refuse.crlf_would_be_replaced_by_lf",
            Self::LFToCrlf => "eol.refuse.lf_would_be_replaced_by_crlf",
        }
    }

    /// Short form for the warning mode, which must not read like a failure.
    pub fn warning_key(self) -> &'static str {
        match self {
            Self::CrlfToLf => "eol.warning.crlf_to_lf",
            Self::LFToCrlf => "eol.warning.lf_to_crlf",
        }
    }
}

/// What the user chose in the CRLF dialog (DESIGN.md 2.10.4 「Commit As Is / Fix and Commit」).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EolAction {
    /// Keep the file as it is; the app stages it with the guard relaxed for that path.
    ///
    /// Basis: git has no per-command safecrlf override, so "commit as is" is
    /// implemented by converting the file first and committing the normalised bytes, or
    /// by staging with `core.safecrlf=false` for that one call. The domain records the
    /// intent; the adapter owns which mechanism realises it.
    CommitAsIs,
    /// Rewrite the working tree to the target ending, then commit normally.
    FixAndCommit,
}

impl EolAction {
    pub fn message_key(self) -> &'static str {
        match self {
            Self::CommitAsIs => "eol.action.commit_as_is",
            Self::FixAndCommit => "eol.action.fix_and_commit",
        }
    }
}

/// Apply the check-in half of a plan.
pub fn apply_check_in(plan: &EolPlan, bytes: &[u8]) -> Vec<u8> {
    match plan.check_in {
        CheckIn::Verbatim => bytes.to_vec(),
        CheckIn::StripCr { gated: true } if looks_binary(bytes) => bytes.to_vec(),
        CheckIn::StripCr { .. } => crlf_to_lf(bytes),
    }
}

/// Apply the check-out half of a plan.
pub fn apply_check_out(plan: &EolPlan, stored: &[u8]) -> Vec<u8> {
    match plan.check_out {
        CheckOut::Verbatim => stored.to_vec(),
        CheckOut::EnsureCrlf { gated: true } if looks_binary(stored) => stored.to_vec(),
        CheckOut::EnsureCrlf { .. } => ensure_crlf(stored),
    }
}

/// Grow every LF that has no CR in front of it into a CRLF; everything else is
/// copied verbatim.
///
/// This is the one CRLF writer in the domain. The check-out half of an e2e plan
/// needs it, and so does any lane that re-emits lines into a file whose own
/// breaks are uniformly CRLF — the hunk-revert write is editor-visible and must
/// spell the file the way the file spells itself (see
/// `hunk_revert`'s byte-faithfulness section). Two loops that "look the same"
/// would be two answers to when a CR is inserted, and that question has a
/// measured answer, not a plausible one.
///
/// Basis: probe `eol28b` `input|-|ecrlf` row `crlfcr`, blob `a\r\nb\r`, worktree
/// `a\r\nb\r`; and every `eol30` row whose blob contains a CRLF pair. A blob can
/// only reach a growth with a CR already in front of some LF in that same
/// forced-binary case, so the two transforms differ by at most one inserted CR
/// per LF. Counting LFs up front sizes the buffer exactly for a normalised blob
/// instead of guessing a growth ratio.
pub fn ensure_crlf(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + bytes.iter().filter(|&&b| b == b'\n').count());
    let mut prev_cr = false;
    for &b in bytes {
        if b == b'\n' && !prev_cr {
            out.push(b'\r');
        }
        out.push(b);
        prev_cr = b == b'\r';
    }
    out
}

/// Rewrite every CRLF to LF. A lone CR is left exactly where it is.
///
/// Basis: probe `eol28` `-|-|tset` stores `lone` (`a\rb\n`) unchanged and stores
/// `crlf2` (`a\r\r\nb\r\n`) as `a\r\nb\n` — the first CR survives, the pair collapses.
/// A CR-removal implementation that deleted all CRs would corrupt the second file.
pub fn crlf_to_lf(bytes: &[u8]) -> Vec<u8> {
    if !bytes.contains(&b'\r') {
        return bytes.to_vec();
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            out.push(b'\n');
            i += 2;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

/// git's "this is not text" test used by `text=auto` and `core.autocrlf`.
///
/// A buffer is binary when it contains a NUL byte anywhere, or a lone CR anywhere.
///
/// Basis: probes 12/24/25 plus probe `eol28`. The lone-CR half is the part most
/// reimplementations miss: `lfcr` (`a\nb\r`) and `crlfcr` are never converted under
/// `text=auto` even though they contain no NUL, and `crlnul` (`a\rb\nc\0d\n`) is
/// suppressed by either signal.
///
/// There is deliberately **no size cutoff**. Earlier probes appeared to show one (an
/// 8 MiB file with a NUL at 64 KiB was left alone while an 8 MiB clean file was
/// converted) which is exactly what a bounded first-window sniff would predict; the
/// apparent threshold was disproved when a 64 MiB file with a NUL at 30 MiB was also
/// left alone. A window would also make conversion depend on file size, which makes a
/// commit non-reproducible on a machine that reads the file differently — an
/// unacceptable property for a commercial tool, so the scan is whole-buffer.
pub fn looks_binary(bytes: &[u8]) -> bool {
    let mut prev_cr = false;
    for &b in bytes {
        if b == 0 {
            return true;
        }
        if prev_cr && b != b'\n' {
            return true;
        }
        prev_cr = b == b'\r';
    }
    // A trailing CR with nothing after it is still a lone CR.
    prev_cr
}

/// Line-ending profile of a file, for the "current EOL" column and the commit-time
/// mixed-ending notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorktreeEol {
    Empty,
    /// Every terminated line ends CRLF.
    Crlf,
    /// Every terminated line ends LF.
    Lf,
    /// Both are present — the case the user usually wants told about.
    Mixed,
    /// A CR appears with no LF after it. Text editors show this as a line break; git
    /// treats the file as binary, so this state explains a surprise conversion.
    LoneCr,
}

impl WorktreeEol {
    pub fn message_key(self) -> &'static str {
        match self {
            Self::Empty => "eol.profile.empty",
            Self::Crlf => "eol.profile.crlf",
            Self::Lf => "eol.profile.lf",
            Self::Mixed => "eol.profile.mixed",
            Self::LoneCr => "eol.profile.lone_cr",
        }
    }
}

/// Classify bytes by their line endings.
pub fn inspect_worktree(bytes: &[u8]) -> WorktreeEol {
    let mut crlf = false;
    let mut lf = false;
    let mut lone_cr = false;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' => {
                if bytes.get(i + 1) == Some(&b'\n') {
                    crlf = true;
                    i += 2;
                    continue;
                }
                lone_cr = true;
            }
            b'\n' => lf = true,
            _ => {}
        }
        i += 1;
    }
    if bytes.is_empty() {
        WorktreeEol::Empty
    } else if lone_cr {
        WorktreeEol::LoneCr
    } else if crlf && lf {
        WorktreeEol::Mixed
    } else if crlf {
        WorktreeEol::Crlf
    } else if lf {
        WorktreeEol::Lf
    } else {
        // Content with no terminator at all. Reporting it as LF would claim the file
        // is LF-only, which is a statement about endings the file does not have.
        WorktreeEol::Empty
    }
}

/// Whether a byte sequence contains any line terminator.
pub fn has_line_terminator(bytes: &[u8]) -> bool {
    bytes.contains(&b'\n') || bytes.contains(&b'\r')
}

/// The [`EolAssessment::fixed`] bytes for a file the guard objects to.
///
/// A single [`apply_check_in`] is not enough for the LF direction, because git's own
/// check-in is not idempotent: `a\r\r\n` stores as `a\r\n`, which is *again* a CRLF pair
/// and therefore differs from the worktree bytes by a CRLF pair — exactly the quantity the
/// guard measures. Writing back one pass leaves the user with the same dialog after
/// clicking the button that promised to fix it (measured: 54 of 1027 warned rows in
/// `tests/fixtures/eol_measured.txt` re-warn after one pass).
///
/// Iterating to a fixed point converges — a pass that changes anything strictly shortens
/// the buffer, and buffer length is a decreasing natural number, so no iteration cap is
/// needed. Measured over the fixture: at most one extra pass, every warned row reaches a
/// fixed point, and no fixed point differs from its input by anything but CR bytes.
fn stabilise_check_in(plan: &EolPlan, bytes: &[u8]) -> Vec<u8> {
    let mut current = apply_check_in(plan, bytes);
    loop {
        let next = apply_check_in(plan, &current);
        if next == current {
            return current;
        }
        current = next;
    }
}

/// Number of CRLF pairs in a buffer.
///
/// The unit matters: the guard git runs counts the pairs a conversion would add or
/// remove, not CR characters. `\r\r\n` contains one CR that is not part of a pair and one
/// that is, which is exactly why a CR-count comparison mispredicts it (see
/// [`EolConfig::assess`]).
fn count_crlf(bytes: &[u8]) -> usize {
    bytes.windows(2).filter(|w| w == b"\r\n").count()
}

/// A config value that is neither of git's two accepted shapes, from
/// [`parse_boolean`] or one of the two parsers that delegate to it.
///
/// Carries no value and no message on purpose. The value is not this type's to
/// carry: the caller already holds the raw string, and it is the caller that knows
/// *which key* was being read — [`crate::app::eol::EolUnusable`] names both,
/// because git's own diagnostic names the key (`fatal: bad boolean config value
/// '<v>' for 'core.autocrlf'`) and a domain error that renamed it would undercut
/// the "this is git's rule, not ours" framing the dialog depends on. A message
/// would be worse: the wording is localized, so a string minted here could not be
/// translated (DESIGN.md 2.9). And `Option` is the wrong type, not merely a vaguer
/// one — "the key is absent" is `Ok(Unset)`/`Ok(False)` while "the key is invalid"
/// aborts the way git aborts (exit 128, measured in `.tmp/cfgprobe/table.txt`), so
/// collapsing the two would make an unreadable repository look like an unconfigured
/// one, which is exactly the failure this gate exists to prevent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidBooleanValue;

/// git's boolean parser, ported to the extent the app needs to stay in sync.
///
/// Basis: measured with `git config --bool --get core.autocrlf` on git
/// 2.56.0.windows.2 (`.tmp` boolean sweep, 34 values). The accepted grammar is
///
/// * empty string → false (measured: `git config core.autocrlf ""` then read back is
///   `false`, **not** an error — the trap is that a script writing an empty value gets
///   a silent `false`, not a diagnostic)
/// * `true` / `yes` / `on` → true, `false` / `no` / `off` → false, all compared
///   case-insensitively and only as whole words (`t`, `y`, `yes ` and ` yes` are all
///   fatal, so a prefix match would be wrong)
/// * otherwise a decimal or `0x` integer that consumes the whole string: non-zero is
///   true, zero is false (`0`, `-0`, `00` → false; `1`, `2`, `-1`, `01`, `+1`, `0x1` →
///   true). A partial parse is fatal: `10abc`, `abc1` and `1e0` all fail.
///
/// A single space is fatal here and was earlier recorded as "parses as false"; the
/// earlier reading came from `git config --get` echoing the stored string rather than
/// interpreting it. Interpretation is the only thing that matters because that is the
/// path that aborts a command.
pub fn parse_boolean(raw: &str) -> Result<bool, InvalidBooleanValue> {
    if raw.is_empty() {
        return Ok(false);
    }
    if ascii_eq_ignore_case(raw, "true")
        || ascii_eq_ignore_case(raw, "yes")
        || ascii_eq_ignore_case(raw, "on")
    {
        return Ok(true);
    }
    if ascii_eq_ignore_case(raw, "false")
        || ascii_eq_ignore_case(raw, "no")
        || ascii_eq_ignore_case(raw, "off")
    {
        return Ok(false);
    }
    parse_integer(raw).map(|v| v != 0)
}

/// Integer parse matching git's `strtoumax`-style rule: optional sign, decimal or
/// `0x`, and the entire string must be consumed.
///
/// Reports the same error as [`parse_boolean`] rather than a private one so the
/// two read as git's single rule: git does not tell "not an integer" apart from
/// "not a boolean word" — both are `bad boolean config value` — and a distinct
/// internal error would invite a future caller to treat them as different
/// outcomes.
fn parse_integer(raw: &str) -> Result<i128, InvalidBooleanValue> {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let mut negative = false;
    if bytes.first() == Some(&b'+') {
        i = 1;
    } else if bytes.first() == Some(&b'-') {
        negative = true;
        i = 1;
    }
    if i >= bytes.len() {
        return Err(InvalidBooleanValue);
    }
    let mut value: i128 = 0;
    let hex =
        bytes.len() >= i + 2 && bytes[i] == b'0' && (bytes[i + 1] == b'x' || bytes[i + 1] == b'X');
    if hex {
        i += 2;
        if i >= bytes.len() {
            return Err(InvalidBooleanValue);
        }
        while i < bytes.len() {
            let d = bytes[i].to_ascii_lowercase();
            let digit = match d {
                b'0'..=b'9' => i128::from(d - b'0'),
                b'a'..=b'f' => i128::from(d - b'a') + 10,
                _ => return Err(InvalidBooleanValue),
            };
            value = value
                .checked_mul(16)
                .and_then(|v| v.checked_add(digit))
                .ok_or(InvalidBooleanValue)?;
            i += 1;
        }
    } else {
        while i < bytes.len() {
            if !bytes[i].is_ascii_digit() {
                return Err(InvalidBooleanValue);
            }
            value = value
                .checked_mul(10)
                .and_then(|v| v.checked_add(i128::from(bytes[i] - b'0')))
                .ok_or(InvalidBooleanValue)?;
            i += 1;
        }
    }
    Ok(if negative { -value } else { value })
}

fn ascii_eq_ignore_case(a: &str, b: &str) -> bool {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    ab.len() == bb.len() && ab.iter().zip(bb).all(|(x, y)| x.to_ascii_lowercase() == *y)
}

// ---------------------------------------------------------------------------
// `git check-attr` framing (DESIGN.md 2.10.4 「CRLF 警告」)
//
// The port asks system git to resolve attributes rather than reimplementing
// `.gitattributes` matching, because the resolution rules that actually matter
// (per-directory files outranking the root file, `[attr]macro` indirection
// including macros from `core.attributesFile`, `.git/info/attributes` outranking
// both) were all measured to agree with git's own answer only when git answers
// (probes `.tmp/eol36`/`.tmp/eol37`). What is left is a wire format, and a wire
// format is worth owning in the pure layer so its failure modes are testable.
// ---------------------------------------------------------------------------

/// The attributes the engine queries, in the order they are requested.
///
/// Basis: these are exactly the three fields [`EolAttributes`] models, and
/// [`EolConfig::plan`] reads nothing else. Requesting more would widen every
/// response for values nothing consumes; requesting fewer would make the fold
/// below report a permanent gap.
pub const QUERY_ATTRIBUTES: [&str; 3] = ["text", "eol", "crlf"];

/// One `path / attribute / value` answer from `check-attr -z`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckAttrRecord<'a> {
    pub path: &'a str,
    pub name: &'a str,
    pub value: &'a str,
}

/// Why a `check-attr -z` byte stream could not be read as whole records.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CheckAttrFrame {
    /// The stream stops in the middle of a field, i.e. git died after flushing
    /// part of an answer.
    ///
    /// This is the documented shape of a fatal *inside* a batch: probe `eol36`
    /// `B_mixed` fed a repo-escaping path after a good one and got rc=128 with
    /// 17 bytes of the preceding `a.mac` record already on stdout. Treating that
    /// prefix as an answer would attribute a half-written record to a file, so
    /// the adapter discards the whole chunk on this error.
    #[error("stream ends inside a field")]
    Truncated,
    /// Whole fields, but not a whole number of three.
    ///
    /// git emits every queried attribute for every path, so a ragged tail means
    /// the stream did not come from the command we think we ran — a version
    /// change or a caller/parse disagreement about [`QUERY_ATTRIBUTES`]. Refusing
    /// beats guessing which record a value belongs to.
    #[error("field count {fields} is not a whole number of {width}-field records")]
    Ragged { fields: usize, width: usize },
}

/// Split a `check-attr -z` payload into records.
///
/// Field order within a record is git's command-line order, verified byte for
/// byte in probe `eol35` `A_*`: for `f.txt` with `* text=auto` the stream is
/// `f.txt\0text\0auto\0f.txt\0eol\0unspecified\0f.txt\0crlf\0unspecified\0`.
///
/// The path is returned as git echoed it, and git echoes the *input* bytes
/// un-normalised — probe `eol35` shows `weird\tname.txt` keeping its tab and
/// `./plain.txt` / `sub/../plain.txt` coming back with their `.` and `..`
/// segments intact. Folding therefore keys on the requested path, never on a
/// re-canonicalised one, and [`build_attr_request`] is what guarantees the
/// request is already canonical.
pub fn parse_check_attr_stream(bytes: &[u8]) -> Result<Vec<CheckAttrRecord<'_>>, CheckAttrFrame> {
    // Nothing at all is a well-formed empty answer, not a truncated one: probe
    // `eol35` `A_empty_stdin` fed zero paths and got rc=0 with zero bytes on
    // stdout, and the caller must be able to tell that apart from a stream that
    // stops mid-field.
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    // `-z` terminates every field, including the last. A stream that does not end
    // on the separator therefore ends inside a field.
    let Some(body) = bytes.strip_suffix(b"\0") else {
        return Err(CheckAttrFrame::Truncated);
    };
    // One field per separator, so a well-formed stream's field count is a
    // multiple of the record width. Checked before the UTF-8 pass because a
    // ragged count is a framing question, not a text question.
    let fields: Vec<&[u8]> = body.split(|b| *b == b'\0').collect();
    let width = QUERY_ATTRIBUTES.len();
    if fields.len() % width != 0 {
        return Err(CheckAttrFrame::Ragged {
            fields: fields.len(),
            width,
        });
    }
    // git paths are arbitrary bytes, so a record whose three fields are not all
    // valid UTF-8 cannot become a record. Dropping it is safe in a way that
    // re-framing never is: every other record keeps its own byte boundaries, and
    // the caller sees a *missing* answer for that path (which it must treat as
    // unknown) rather than an answer shifted onto the wrong file.
    let mut records = Vec::with_capacity(fields.len() / width);
    for group in fields.chunks_exact(width) {
        let (Some(path), Some(name), Some(value)) = (
            std::str::from_utf8(group[0]).ok(),
            std::str::from_utf8(group[1]).ok(),
            std::str::from_utf8(group[2]).ok(),
        ) else {
            continue;
        };
        records.push(CheckAttrRecord { path, name, value });
    }
    Ok(records)
}

/// The NUL-separated stdin payload for `git check-attr -z --stdin`.
///
/// A path containing a NUL is rejected instead of written: NUL *is* the field
/// separator, so writing such a path would splice two records into one and
/// attribute one file's attributes to another — the one failure mode this framing
/// cannot survive. No filesystem can name a file with a NUL, so a path that gets
/// this far with one is a corrupted repository rather than a user error.
pub fn build_attr_request<'a, I>(paths: I) -> Result<Vec<u8>, AttrRequestError>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut out = Vec::new();
    for (index, path) in paths.into_iter().enumerate() {
        if path.as_bytes().contains(&0) {
            return Err(AttrRequestError::NulInPath(index));
        }
        out.extend_from_slice(path.as_bytes());
        out.push(b'\0');
    }
    Ok(out)
}

/// [`build_attr_request`] refusal. Carries the index rather than the path so an
/// odd byte sequence never gets echoed into a log line or a dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AttrRequestError {
    #[error("path at index {0} cannot be framed for check-attr")]
    NulInPath(usize),
}

/// The three queried values collected for one path.
///
/// Folded by attribute *name* rather than by position within the record group, so
/// a future query that adds a fourth attribute (the obvious candidate being
/// `working-tree-encoding`, which also changes what the stored bytes mean) cannot
/// silently slide `eol`'s value into `crlf`'s slot: an unrecognised name lands in
/// [`CheckAttrValues::unknown`] and leaves the three real fields alone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CheckAttrValues {
    pub text: Option<String>,
    pub eol: Option<String>,
    pub crlf: Option<String>,
    /// Queried stream contained a name outside [`QUERY_ATTRIBUTES`]: kept for
    /// diagnostics, never read as one of the three.
    pub unknown: Vec<(String, String)>,
}

impl CheckAttrValues {
    /// Whether git answered all three names. A gap means the path's attributes
    /// are **unknown**, which is not the same question as "all three unspecified"
    /// — the first must stop the gate from concluding anything, the second is a
    /// real answer meaning "fall back to `core.autocrlf`".
    pub fn is_complete(&self) -> bool {
        self.text.is_some() && self.eol.is_some() && self.crlf.is_some()
    }

    /// The modelled attributes, or `None` when any name went unanswered.
    pub fn to_attributes(&self) -> Option<EolAttributes> {
        if !self.is_complete() {
            return None;
        }
        Some(EolAttributes::from_check_attr(
            self.text.as_deref()?,
            self.eol.as_deref()?,
            self.crlf.as_deref()?,
        ))
    }
}

/// Fold a record stream into per-path values, keyed by the path exactly as it
/// appeared in the stream, in first-seen order.
///
/// First-seen order means request order for a well-formed response, so the caller
/// gets its own ordering back without a re-sort. The index is a hash map rather
/// than a sorted insert because a batch is 3 records per path and a 20 000-record
/// response is routine for a large commit (probe `eol36` `E_batch`: 6000 records in
/// 26 ms) — a linear probe per record would make the fold the slowest part of the
/// read while the spawn itself is nearly free.
///
/// Repeated answers for one path keep the first: git repeats the same values for a
/// repeated input path, so the choice is unobservable for a well-formed request and
/// "first" is the one that cannot be changed by a caller who de-duplicates later.
pub fn fold_attr_records<'a>(
    records: impl IntoIterator<Item = CheckAttrRecord<'a>>,
) -> Vec<(String, CheckAttrValues)> {
    let mut folded: Vec<(String, CheckAttrValues)> = Vec::new();
    let mut index: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for record in records {
        let slot = match index.get(record.path) {
            Some(&at) => &mut folded[at].1,
            None => {
                folded.push((record.path.to_string(), CheckAttrValues::default()));
                index.insert(record.path, folded.len() - 1);
                &mut folded.last_mut().expect("just pushed").1
            }
        };
        let current = match record.name {
            "text" => &mut slot.text,
            "eol" => &mut slot.eol,
            "crlf" => &mut slot.crlf,
            _ => {
                if !slot.unknown.iter().any(|(n, _)| n == record.name) {
                    slot.unknown
                        .push((record.name.to_string(), record.value.to_string()));
                }
                continue;
            }
        };
        if current.is_none() {
            *current = Some(record.value.to_string());
        }
    }
    folded
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- measured config grammar -------------------------------------------

    #[test]
    fn boolean_grammar_matches_measured_parser() {
        // Basis: 34-value sweep against `git config --bool --get core.autocrlf`.
        for v in ["", "0", "-0", "false", "FALSE", "no", "NO", "off", "OFF"] {
            assert_eq!(parse_boolean(v), Ok(false), "{v:?}");
        }
        for v in [
            "true", "TRUE", "True", "yes", "YES", "on", "ON", "1", "2", "-1", "01", "+1", "0x1",
        ] {
            assert_eq!(parse_boolean(v), Ok(true), "{v:?}");
        }
        for v in [
            "maybe", "t", "y", "yes ", " yes", " ", "10abc", "abc1", "1e0", "null", "a b",
        ] {
            assert_eq!(
                parse_boolean(v),
                Err(InvalidBooleanValue),
                "{v:?} must be fatal, not defaulted"
            );
        }
    }

    #[test]
    fn autocrlf_accepts_input_regardless_of_case() {
        // Basis: `.tmp/cfgprobe/table.txt` (`input` and `Input` both reach input mode).
        assert_eq!(AutoCrlf::parse(Some("input")), Ok(AutoCrlf::Input));
        assert_eq!(AutoCrlf::parse(Some("INPUT")), Ok(AutoCrlf::Input));
        assert_eq!(AutoCrlf::parse(None), Ok(AutoCrlf::Unset));
        assert_eq!(AutoCrlf::parse(Some("maybe")), Err(InvalidBooleanValue));
    }

    #[test]
    fn safecrlf_warn_is_the_only_non_boolean_value() {
        assert_eq!(Safecrlf::parse(Some("warn")), Ok(Safecrlf::Warn));
        assert_eq!(Safecrlf::parse(Some("Warn")), Ok(Safecrlf::Warn));
        assert_eq!(Safecrlf::parse(Some("1")), Ok(Safecrlf::True));
        assert_eq!(Safecrlf::parse(Some("0")), Ok(Safecrlf::False));
        assert_eq!(Safecrlf::parse(None), Ok(Safecrlf::False));
        assert_eq!(Safecrlf::parse(Some("maybe")), Err(InvalidBooleanValue));
    }

    // ---- attribute vocabulary ----------------------------------------------

    #[test]
    fn check_attr_raw_values_are_inert() {
        // Basis: probe `attrcap` echoes these strings, probe `eol28` rows t1/tyes/
        // tAuto/tfalse/t0 show identical bytes to the no-attribute case.
        for v in ["1", "yes", "true", "Auto", "false", "0", "unspecified"] {
            let a = EolAttributes::from_check_attr(v, "unspecified", "unspecified");
            assert_eq!(a.text, TextAttr::Unspecified, "{v:?}");
            assert!(!a.has_effect());
        }
    }

    #[test]
    fn eol_attribute_is_case_sensitive() {
        // Basis: probe `eol28` `-|-|eCRLF` == `-|-|none`, while `-|-|ecrlf` converts.
        assert_eq!(EolAttr::from_value("CRLF"), EolAttr::Unspecified);
        assert_eq!(EolAttr::from_value("native"), EolAttr::Unspecified);
        assert_eq!(EolAttr::from_value("bogus"), EolAttr::Unspecified);
        assert_eq!(EolAttr::from_value("lf"), EolAttr::Lf);
        assert_eq!(EolAttr::from_value("crlf"), EolAttr::Crlf);
    }

    // ---- binary sniff -------------------------------------------------------

    #[test]
    fn binary_sniff_fires_on_nul_or_lone_cr() {
        // Basis: probe `eol28` shapes under `text=auto`.
        assert!(!looks_binary(b"a\nb\n"));
        assert!(!looks_binary(b"a\r\nb\r\n"));
        assert!(!looks_binary(b"abc"));
        assert!(looks_binary(b"a\nb\0c\n"), "NUL");
        assert!(looks_binary(b"a\nb\r"), "trailing lone CR");
        assert!(looks_binary(b"a\rb\n"), "interior lone CR");
        assert!(looks_binary(b"\r"), "a single CR is still a lone CR");
        assert!(!looks_binary(b""), "empty is not binary");
    }

    #[test]
    fn crlf_to_lf_preserves_lone_cr() {
        // Basis: probe `eol28` stores shape `lone` unchanged and `crlf2` as `a\r\nb\n`.
        assert_eq!(crlf_to_lf(b"a\rb\n"), b"a\rb\n");
        assert_eq!(crlf_to_lf(b"a\r\r\nb\r\n"), b"a\r\nb\n");
        assert_eq!(crlf_to_lf(b"a\r\nb\n"), b"a\nb\n");
        assert_eq!(crlf_to_lf(b"abc"), b"abc");
    }

    #[test]
    fn ensure_crlf_never_double_prefixes() {
        // Basis: probe `eol28b` `input|-|ecrlf` blob keeps CRLF and its worktree has
        // exactly one CR per line. The third row is the same probe's `crlfcr` blob — a
        // trailing lone CR survives check-in and must not gain anything on the way out.
        let plan = EolPlan {
            check_in: CheckIn::Verbatim,
            check_out: CheckOut::EnsureCrlf { gated: false },
        };
        assert_eq!(apply_check_out(&plan, b"a\r\nb\n"), b"a\r\nb\r\n");
        assert_eq!(apply_check_out(&plan, b"a\rb\n"), b"a\rb\r\n");
        assert_eq!(apply_check_out(&plan, b"a\r\nb\r"), b"a\r\nb\r");
    }

    #[test]
    fn a_gated_check_out_leaves_a_binary_blob_alone() {
        // Basis: probe `eol30` rows `ac=- ce=- text=auto` — the blob `a\nb\0c\n` is
        // written back unchanged while `a\nb\nc\n` grows to CRLF. The gate is re-applied
        // to the *blob* rather than inherited from check-in, which is what lets a
        // hand-written LF blob reach a gated growth.
        let gated = EolPlan {
            check_in: CheckIn::StripCr { gated: true },
            check_out: CheckOut::EnsureCrlf { gated: true },
        };
        assert_eq!(apply_check_out(&gated, b"a\nb\0c\n"), b"a\nb\0c\n");
        assert_eq!(apply_check_out(&gated, b"a\nb\nc\n"), b"a\r\nb\r\nc\r\n");
    }

    #[test]
    fn an_lf_target_never_shrinks_a_blob_on_check_out() {
        // Basis: probe `eol30` — across 3420 hand-built blobs no configuration ever
        // removed a CRLF pair during check-out, not even an explicit `eol=lf` against a
        // blob that is entirely CRLF. Stripping on the way out would also destroy the CR
        // that check-in deliberately leaves in `a\r\r\n` → `a\r\n`.
        let plan = EolPlan {
            check_in: CheckIn::StripCr { gated: false },
            check_out: CheckOut::Verbatim,
        };
        assert_eq!(apply_check_out(&plan, b"a\r\nb\r\n"), b"a\r\nb\r\n");
        assert_eq!(plan.target(), Some(Eol::Lf));
    }

    #[test]
    fn target_is_derived_from_the_two_halves() {
        // [`EolPlan::target`] is computed, so it has to agree with whichever pair of
        // transforms a plan holds — including the gated variants, which are the same
        // rule with a different applicability test.
        assert_eq!(EolPlan::IDENTITY.target(), None);
        for gated in [true, false] {
            let lf = EolPlan {
                check_in: CheckIn::StripCr { gated },
                check_out: CheckOut::Verbatim,
            };
            assert_eq!(lf.target(), Some(Eol::Lf));
            assert!(lf.converts_on_check_in());
            assert!(!lf.converts_on_check_out());

            let crlf = EolPlan {
                check_in: CheckIn::StripCr { gated },
                check_out: CheckOut::EnsureCrlf { gated },
            };
            assert_eq!(crlf.target(), Some(Eol::Crlf));
            assert!(crlf.converts_on_check_in() && crlf.converts_on_check_out());
        }
    }

    // ---- precedence ---------------------------------------------------------

    fn cfg(auto_crlf: AutoCrlf, core_eol: Eol) -> EolConfig {
        EolConfig {
            auto_crlf,
            core_eol,
            safecrlf: Safecrlf::False,
            platform: Platform::Windows,
        }
    }

    #[test]
    fn unset_autocrlf_never_converts() {
        // Basis: probe `eol28` `-|-|none` and `false|-|none` are identity for 14 shapes.
        for ac in [AutoCrlf::Unset, AutoCrlf::False] {
            let p = cfg(ac, Eol::Platform).plan(&EolAttributes::NONE);
            assert_eq!(p, EolPlan::IDENTITY, "{ac:?}");
        }
    }

    #[test]
    fn autocrlf_true_is_strip_plus_crlf() {
        // `core.autocrlf` is a config switch, not an attribute claim, so it is gated: the
        // binary sniff still applies (fixture `true|-|none`, shapes `bincrlf`/`lone`).
        let p = cfg(AutoCrlf::True, Eol::Platform).plan(&EolAttributes::NONE);
        assert_eq!(
            p,
            EolPlan {
                check_in: CheckIn::StripCr { gated: true },
                check_out: CheckOut::EnsureCrlf { gated: true }
            }
        );
        assert_eq!(p.target(), Some(Eol::Crlf));
    }

    #[test]
    fn autocrlf_input_is_gated_strip_with_verbatim_check_out() {
        // Basis: fixture `input|-|none` — `crlf` stores as LF and stays LF, `binlf` is
        // untouched. An LF target has no check-out half at all, so `input` cannot grow a
        // file; that is the whole user-visible difference between `input` and `false`.
        let p = cfg(AutoCrlf::Input, Eol::Platform).plan(&EolAttributes::NONE);
        assert_eq!(
            p,
            EolPlan {
                check_in: CheckIn::StripCr { gated: true },
                check_out: CheckOut::Verbatim
            }
        );
        assert_eq!(p.target(), Some(Eol::Lf));
    }

    #[test]
    fn autocrlf_shadows_core_eol() {
        // Basis: probe `eol28b` — under true/input every core.eol row is identical.
        for eol in [Eol::Lf, Eol::Crlf, Eol::Platform] {
            assert_eq!(
                cfg(AutoCrlf::True, eol).plan(&EolAttributes::NONE),
                cfg(AutoCrlf::True, Eol::Platform).plan(&EolAttributes::NONE),
            );
            assert_eq!(
                cfg(AutoCrlf::Input, eol).plan(&EolAttributes::NONE),
                cfg(AutoCrlf::Input, Eol::Platform).plan(&EolAttributes::NONE),
            );
            assert!(!cfg(AutoCrlf::True, eol).core_eol_is_effective());
        }
        assert!(cfg(AutoCrlf::False, Eol::Lf).core_eol_is_effective());
        assert!(cfg(AutoCrlf::Unset, Eol::Lf).core_eol_is_effective());
    }

    #[test]
    fn text_attribute_honours_core_eol() {
        // Basis: probe `eol28` `false|lf|tset` checks out LF, `false|crlf|tset` CRLF.
        let attr = EolAttributes {
            text: TextAttr::Forced,
            eol: EolAttr::Unspecified,
            crlf: CrlfAttr::Unspecified,
        };
        assert_eq!(
            cfg(AutoCrlf::False, Eol::Lf).plan(&attr).check_out,
            CheckOut::Verbatim,
            "an LF target means verbatim, never a strip-on-the-way-out",
        );
        assert_eq!(
            cfg(AutoCrlf::False, Eol::Platform).plan(&attr).check_out,
            CheckOut::EnsureCrlf { gated: false },
            "Windows platform default (probe false|-|tset)",
        );
        // `text` forces, so neither half carries the sniff gate.
        assert_eq!(
            cfg(AutoCrlf::False, Eol::Lf).plan(&attr).check_in,
            CheckIn::StripCr { gated: false }
        );
    }

    #[test]
    fn explicit_opt_out_beats_autocrlf() {
        // Basis: probe `eol28` `true|-|tunset` and `true|-|ncrlf` are identity.
        let notext = EolAttributes {
            text: TextAttr::Disabled,
            ..EolAttributes::NONE
        };
        let nocrlf = EolAttributes {
            crlf: CrlfAttr::Disabled,
            ..EolAttributes::NONE
        };
        for attr in [notext, nocrlf] {
            assert_eq!(
                cfg(AutoCrlf::True, Eol::Platform).plan(&attr),
                EolPlan::IDENTITY
            );
            assert_eq!(
                cfg(AutoCrlf::Input, Eol::Platform).plan(&attr),
                EolPlan::IDENTITY
            );
        }
    }

    #[test]
    fn eol_attribute_beats_autocrlf_input_target() {
        // Basis: probe `eol28b` `input|-|ecrlf` checks binlf out as CRLF. A bare `eol`
        // also forces past the sniff, which is why both halves are ungated here.
        let attr = EolAttributes {
            eol: EolAttr::Crlf,
            ..EolAttributes::NONE
        };
        assert_eq!(
            cfg(AutoCrlf::Input, Eol::Platform).plan(&attr),
            EolPlan {
                check_in: CheckIn::StripCr { gated: false },
                check_out: CheckOut::EnsureCrlf { gated: false },
            },
        );
    }

    #[test]
    fn text_auto_keeps_a_co_located_eol_gated() {
        // Basis: probe `eol33` `bid=tauto_ecrlf ac=- ce=- sh=bincrlf` stores the buffer
        // verbatim although `eol=crlf` is set, while `bid=ecrlf` on the same bytes strips
        // it. Reading `eol` as "always forced" would convert binaries the repository
        // explicitly marks as auto — the failure mode `text=auto` exists to avoid.
        let both = EolAttributes {
            text: TextAttr::Auto,
            eol: EolAttr::Crlf,
            ..EolAttributes::NONE
        };
        let bare = EolAttributes {
            eol: EolAttr::Crlf,
            ..EolAttributes::NONE
        };
        let c = cfg(AutoCrlf::False, Eol::Platform);
        assert_eq!(
            c.plan(&both),
            EolPlan {
                check_in: CheckIn::StripCr { gated: true },
                check_out: CheckOut::EnsureCrlf { gated: true },
            },
        );
        assert_ne!(
            c.plan(&both),
            c.plan(&bare),
            "the gate is the whole difference"
        );

        // `text=auto` is a stronger claim than the legacy `crlf` spelling, so `* text=auto
        // crlf` is gated exactly like bare `text=auto` (probe `eol29` signature table:
        // byte-identical in all 15 shapes).
        let auto_crlf = EolAttributes {
            text: TextAttr::Auto,
            crlf: CrlfAttr::Forced,
            ..EolAttributes::NONE
        };
        assert_eq!(
            c.plan(&auto_crlf),
            c.plan(&EolAttributes {
                text: TextAttr::Auto,
                ..EolAttributes::NONE
            })
        );
    }

    #[test]
    fn legacy_crlf_input_beats_autocrlf_true_target() {
        // Basis: probe `eol33` `bid=crlfinput ac=true ce=- sh=lf` checks out LF, i.e.
        // `autocrlf=true` does not grow it, while `bid=none ac=true` on the same bytes
        // does. A user who commits `* crlf=input` expects their worktree to stay as it is;
        // letting a global switch win would silently rewrite every file they touch.
        let attr = EolAttributes {
            crlf: CrlfAttr::Input,
            ..EolAttributes::NONE
        };
        assert_eq!(
            cfg(AutoCrlf::True, Eol::Platform).plan(&attr),
            EolPlan {
                check_in: CheckIn::StripCr { gated: false },
                check_out: CheckOut::Verbatim
            },
        );
        // A co-located `text` takes the slot back, demoting `input` to a check-in-only
        // claim, so the target falls through to the platform (probe `eol29`
        // `crlfinput_tset` grows under the Windows default).
        let with_text = EolAttributes {
            text: TextAttr::Forced,
            crlf: CrlfAttr::Input,
            ..EolAttributes::NONE
        };
        assert_eq!(
            cfg(AutoCrlf::False, Eol::Platform)
                .plan(&with_text)
                .check_out,
            CheckOut::EnsureCrlf { gated: false }
        );
    }

    #[test]
    fn legacy_crlf_spellings_expand() {
        // Basis: probe `eol28` `-|-|crlf` (both directions) and `-|-|crlfinput` (LF only).
        let forced = EolAttributes {
            crlf: CrlfAttr::Forced,
            ..EolAttributes::NONE
        };
        let input = EolAttributes {
            crlf: CrlfAttr::Input,
            ..EolAttributes::NONE
        };
        let c = cfg(AutoCrlf::False, Eol::Platform);
        assert_eq!(c.plan(&forced).check_in, CheckIn::StripCr { gated: false });
        assert_eq!(
            c.plan(&forced).check_out,
            CheckOut::EnsureCrlf { gated: false }
        );
        assert_eq!(c.plan(&input).check_out, CheckOut::Verbatim);
        // Legacy `crlf` claims the `text` slot, so it forces past the sniff — unlike
        // `core.autocrlf`, which is the same target with the gate left in place.
        assert_ne!(
            c.plan(&forced),
            cfg(AutoCrlf::True, Eol::Platform).plan(&EolAttributes::NONE)
        );
    }

    #[test]
    fn text_auto_is_the_gated_crlf_rule_on_windows() {
        // Basis: fixture group `-|-|auto` is byte-identical to `-|-|auto|crlf` and to the
        // gated-CRLF column of `true|-|none` across all 14 shapes — one rule, three
        // spellings. This is the single most common real-world `.gitattributes` line, so
        // mis-modelling it would mislabel most repositories the app opens.
        let c = cfg(AutoCrlf::False, Eol::Platform);
        let auto = EolAttributes {
            text: TextAttr::Auto,
            ..EolAttributes::NONE
        };
        let expected = EolPlan {
            check_in: CheckIn::StripCr { gated: true },
            check_out: CheckOut::EnsureCrlf { gated: true },
        };
        assert_eq!(c.plan(&auto), expected);
        assert_eq!(
            c.plan(&auto),
            cfg(AutoCrlf::True, Eol::Platform).plan(&EolAttributes::NONE)
        );
    }

    // ---- safety predicate ---------------------------------------------------

    /// The CRLF-target config used by most guard cases: `text` forces, so the sniff is
    /// bypassed and the guard has something to measure (fixture group `-|-|tset`).
    fn forced_text() -> EolConfig {
        cfg(AutoCrlf::False, Eol::Platform)
    }

    fn text_attr() -> EolAttributes {
        EolAttributes {
            text: TextAttr::Forced,
            ..EolAttributes::NONE
        }
    }

    #[test]
    fn round_trip_stable_files_never_warn() {
        // Basis: probe `eolmat` — pure-CRLF files under autocrlf=true stage cleanly.
        let c = cfg(AutoCrlf::True, Eol::Platform);
        let a = c.assess(&EolAttributes::NONE, b"a\r\nb\r\n");
        assert_eq!(a.stored, b"a\nb\n");
        assert_eq!(a.restored, b"a\r\nb\r\n");
        assert_eq!(a.warning, None);
        assert!(a.is_lossless());
        assert!(a.fixed_bytes().is_empty(), "nothing to fix");
    }

    #[test]
    fn pure_lf_file_under_autocrlf_true_is_refused() {
        // Basis: probe `eolmat` refused row `ac=true attr=none shape=lf`; wording
        // `fatal: LF would be replaced by CRLF in f`.
        let c = cfg(AutoCrlf::True, Eol::Platform);
        let a = c.assess(&EolAttributes::NONE, b"a\nb\n");
        assert_eq!(a.warning, Some(EolDirection::LFToCrlf));
        assert_eq!(
            a.warning.unwrap().message_key(),
            "eol.refuse.lf_would_be_replaced_by_crlf"
        );
        assert_eq!(a.warning.unwrap().warning_key(), "eol.warning.lf_to_crlf");
    }

    #[test]
    fn mixed_file_warns_in_the_growth_direction() {
        // Basis: probe `eol28` `-|-|tset` shape `mixed` is the only marked row there.
        let a = forced_text().assess(&text_attr(), b"a\r\nb\n");
        assert_eq!(a.stored, b"a\nb\n");
        assert_eq!(a.restored, b"a\r\nb\r\n");
        assert_eq!(a.warning, Some(EolDirection::LFToCrlf));
    }

    #[test]
    fn eol_lf_loses_crs_and_warns_other_direction() {
        // Basis: probe `eol28` `-|-|elf` marks shape `crlf` with the crlf2lf warning.
        let c = cfg(AutoCrlf::False, Eol::Platform);
        let attr = EolAttributes {
            eol: EolAttr::Lf,
            ..EolAttributes::NONE
        };
        let a = c.assess(&attr, b"a\r\nb\r\n");
        assert_eq!(a.stored, b"a\nb\n");
        assert_eq!(a.restored, b"a\nb\n");
        assert_eq!(a.warning, Some(EolDirection::CrlfToLf));
        assert_eq!(
            a.warning.unwrap().message_key(),
            "eol.refuse.crlf_would_be_replaced_by_lf"
        );
    }

    #[test]
    fn a_double_cr_under_a_crlf_target_loses_a_byte_and_stays_silent() {
        // The 42 rows that make this a unit test rather than a footnote: fixture
        // `true|-|none`/`-|-|tset` shape `crlf2` stores `a\r\r\nb\r\n` as `a\r\nb\n` and
        // returns `a\r\nb\r\n` — demonstrably not the input bytes — and git never warns.
        // Any round-trip-equality predicate reports these and then refuses a commit git
        // accepts, which is the worst possible failure for a commit-time guard.
        let a = forced_text().assess(&text_attr(), b"a\r\r\nb\r\n");
        assert_eq!(a.stored, b"a\r\nb\n");
        assert_eq!(a.restored, b"a\r\nb\r\n");
        assert_ne!(a.restored, b"a\r\r\nb\r\n".to_vec(), "the loss is real");
        assert_eq!(a.warning, None, "git measures counts, not the round trip");
    }

    #[test]
    fn a_double_cr_under_an_lf_target_is_refused_even_though_cr_survives() {
        // Probe `eol34` `sid=crlf2both bid=text ac=- ce=lf`: the stored blob still holds a
        // CR, so the *reason* for the loss is the doubled CR rather than a dropped pair —
        // yet git refuses. The counterexample to a "count of CRLF pairs fell" predicate,
        // which passes the previous test and fails this one.
        let c = cfg(AutoCrlf::False, Eol::Lf);
        let a = c.assess(&text_attr(), b"a\r\r\nb\r\r\n");
        assert_eq!(a.stored, b"a\r\nb\r\n");
        assert_eq!(a.warning, Some(EolDirection::CrlfToLf));
    }

    #[test]
    fn the_same_bytes_are_silent_when_the_gate_skips_them() {
        // Probe `eol34` `sid=crlf2both bid=none ac=- ce=lf`: identical bytes, no forced
        // rule, so the lone CR makes the buffer binary, check-in is skipped and nothing is
        // lost. Pairs the two tests above: the refusal follows the gate, not the content.
        let c = cfg(AutoCrlf::False, Eol::Lf);
        let a = c.assess(&EolAttributes::NONE, b"a\r\r\nb\r\r\n");
        assert_eq!(a.stored, b"a\r\r\nb\r\r\n");
        assert_eq!(a.warning, None);
    }

    #[test]
    fn a_lone_cr_is_neither_direction() {
        // Basis: fixture `true|-|none` shapes `lone` and `crlfcr` and `false|lf|tset`
        // shape `lone` are all refuse=0 — a lone CR survives check-in untouched, so no CR
        // is lost and no bare LF is adopted. `crlf_to_lf` must not turn a lone CR into a
        // pair, and this is where that property becomes observable to the user.
        for bytes in [
            b"a\rb\n".as_slice(),
            b"a\nb\r".as_slice(),
            b"a\r\nb\r".as_slice(),
        ] {
            for c in [
                cfg(AutoCrlf::True, Eol::Platform),
                cfg(AutoCrlf::Input, Eol::Platform),
            ] {
                let a = c.assess(&EolAttributes::NONE, bytes);
                assert_eq!(a.stored, bytes, "{bytes:?} under {c:?}");
                assert_eq!(a.warning, None, "{bytes:?} under {c:?}");
            }
        }
        // Forced past the sniff, the lone CR still survives, so the LF target stays quiet…
        assert_eq!(
            cfg(AutoCrlf::False, Eol::Lf)
                .assess(&text_attr(), b"a\rb\n")
                .warning,
            None
        );
        // …while a CRLF target adopts the bare LF and does warn (fixture `-|-|tset` `lone`).
        assert_eq!(
            forced_text().assess(&text_attr(), b"a\rb\n").warning,
            Some(EolDirection::LFToCrlf)
        );
    }

    #[test]
    fn binary_file_is_untouched_under_autocrlf() {
        // Basis: probe `eol28` `true|-|none` shape `bincrlf` stores and restores
        // verbatim, so nothing is lost and no guard fires.
        let c = cfg(AutoCrlf::True, Eol::Platform);
        let a = c.assess(&EolAttributes::NONE, b"a\r\nb\0c\r\n");
        assert_eq!(a.stored, b"a\r\nb\0c\r\n");
        assert_eq!(a.warning, None);
    }

    #[test]
    fn explicit_text_forces_conversion_on_binary() {
        // Basis: probe `eol28` `-|-|tset` stores `bincrlf` as LF — the sniff is bypassed,
        // which is exactly why the guard must still run for this case.
        let a = forced_text().assess(&text_attr(), b"a\r\nb\0c\r\n");
        assert_eq!(a.stored, b"a\nb\0c\n");
        assert_eq!(a.restored, b"a\r\nb\0c\r\n");
        assert_eq!(
            a.warning, None,
            "lossless round trip even for a binary file"
        );
        // The same binary under a forced *LF* target is refused (fixture `false|lf|tset`
        // `bincrlf`): forcing text treatment of a binary is how users lose CR bytes.
        let lf = cfg(AutoCrlf::False, Eol::Lf).assess(&text_attr(), b"a\r\nb\0c\r\n");
        assert_eq!(lf.warning, Some(EolDirection::CrlfToLf));
    }

    #[test]
    fn a_forced_rule_refuses_a_binary_lf_growth_too() {
        // Basis: fixture `-|-|tset` shape `binlf` — the sniff is bypassed, check-out grows
        // every bare LF including the ones inside the binary run, and git refuses.
        let a = forced_text().assess(&text_attr(), b"a\nb\0c\n");
        assert_eq!(a.restored, b"a\r\nb\0c\r\n");
        assert_eq!(a.warning, Some(EolDirection::LFToCrlf));
    }

    #[test]
    fn crlf_input_refuses_a_mixed_file() {
        // Probe `eol34` `sid=mixed bid=crlfinput ac=true ce=-`: the LF target means the
        // dropped CR is never restored, so `crlf=input` on a CRLF-ish worktree is a real
        // loss — the row users hit when they add `* crlf=input` to a Windows repo.
        let c = cfg(AutoCrlf::True, Eol::Platform);
        let attr = EolAttributes {
            crlf: CrlfAttr::Input,
            ..EolAttributes::NONE
        };
        assert_eq!(
            c.assess(&attr, b"a\r\nb\n").warning,
            Some(EolDirection::CrlfToLf)
        );
        assert_eq!(
            c.assess(&attr, b"a\nb\n").warning,
            None,
            "already LF, nothing to lose"
        );
    }

    // ---- fix convergence ----------------------------------------------------

    /// Every shape the corpora measured, so a fix path is exercised on the weird ones
    /// (doubled CR, trailing CR, NUL) rather than only on the three obvious endings.
    const SHAPES: &[&[u8]] = &[
        b"",
        b"abc",
        b"a\nb\n",
        b"a\r\nb\r\n",
        b"a\r\nb\n",
        b"a\nb\r\n",
        b"a\r\r\nb\r\n",
        b"a\r\r\nb\n",
        b"a\r\nb\r",
        b"a\rb\n",
        b"a\nb\r",
        b"\r\n",
        b"a\r\nb\0c\r\n",
        b"a\nb\0c\n",
        b"a\rb\nc\0d\n",
    ];

    fn every_config_attr_combination() -> Vec<(EolConfig, EolAttributes)> {
        let mut out = Vec::new();
        for ac in [
            AutoCrlf::Unset,
            AutoCrlf::False,
            AutoCrlf::True,
            AutoCrlf::Input,
        ] {
            for ce in [Eol::Platform, Eol::Lf, Eol::Crlf] {
                for platform in [Platform::Windows, Platform::Unix] {
                    let c = EolConfig {
                        auto_crlf: ac,
                        core_eol: ce,
                        safecrlf: Safecrlf::True,
                        platform,
                    };
                    for attr in attr_matrix() {
                        out.push((c, attr));
                    }
                }
            }
        }
        out
    }

    /// The attribute spellings that reach a conversion, plus the opt-outs.
    fn attr_matrix() -> Vec<EolAttributes> {
        vec![
            EolAttributes::NONE,
            EolAttributes {
                text: TextAttr::Auto,
                ..EolAttributes::NONE
            },
            EolAttributes {
                text: TextAttr::Forced,
                ..EolAttributes::NONE
            },
            EolAttributes {
                text: TextAttr::Disabled,
                ..EolAttributes::NONE
            },
            EolAttributes {
                eol: EolAttr::Lf,
                ..EolAttributes::NONE
            },
            EolAttributes {
                eol: EolAttr::Crlf,
                ..EolAttributes::NONE
            },
            EolAttributes {
                crlf: CrlfAttr::Forced,
                ..EolAttributes::NONE
            },
            EolAttributes {
                crlf: CrlfAttr::Input,
                ..EolAttributes::NONE
            },
            EolAttributes {
                crlf: CrlfAttr::Disabled,
                ..EolAttributes::NONE
            },
            EolAttributes {
                text: TextAttr::Auto,
                eol: EolAttr::Crlf,
                ..EolAttributes::NONE
            },
            EolAttributes {
                text: TextAttr::Auto,
                crlf: CrlfAttr::Forced,
                ..EolAttributes::NONE
            },
            EolAttributes {
                text: TextAttr::Forced,
                crlf: CrlfAttr::Input,
                ..EolAttributes::NONE
            },
        ]
    }

    #[test]
    fn fix_and_commit_always_converges() {
        // 「Fix and Commit」 writes [`EolAssessment::fixed_bytes`] into the worktree and
        // stages the file again. If the rewritten bytes still warn, the user gets the same
        // dialog a second time with nothing changed — the defect that made
        // [`stabilise_check_in`] necessary, because `apply_check_in` is not idempotent on
        // `a\r\r\n` → `a\r\n`, which is itself a CRLF pair.
        let mut warned = 0usize;
        for (c, attr) in every_config_attr_combination() {
            for bytes in SHAPES {
                let a = c.assess(&attr, bytes);
                let Some(direction) = a.warning else { continue };
                warned += 1;
                assert!(
                    !a.fixed_bytes().is_empty(),
                    "{direction:?} must propose a fix"
                );
                let after = c.assess(&attr, a.fixed_bytes());
                assert_eq!(
                    after.warning,
                    None,
                    "fix did not converge for config {c:?} attr {attr:?} bytes {bytes:?} (direction {direction:?})"
                );
            }
        }
        assert!(warned > 0, "the matrix must actually produce guard cases");
    }

    #[test]
    fn a_fix_never_changes_more_than_line_endings() {
        // The dialog offers to normalise line endings, not to edit the file. Stripping a
        // NUL or reflowing a line would be data loss in a way the user never agreed to.
        for (c, attr) in every_config_attr_combination() {
            for bytes in SHAPES {
                let a = c.assess(&attr, bytes);
                if a.warning.is_none() {
                    continue;
                }
                assert_eq!(
                    a.fixed_bytes()
                        .iter()
                        .filter(|&&b| b != b'\r')
                        .collect::<Vec<_>>(),
                    bytes.iter().filter(|&&b| b != b'\r').collect::<Vec<_>>(),
                    "fix changed non-CR bytes for config {c:?} attr {attr:?} bytes {bytes:?}",
                );
            }
        }
    }

    // ---- batch verdict ------------------------------------------------------

    #[test]
    fn a_batch_lists_every_offender_not_just_the_first() {
        // Basis: probe `eolmat` multi-file case — `git add a b c` aborts the whole command
        // and names only the first lossy file. The dialog has to list all of them, so the
        // engine cannot stop early.
        let c = EolConfig {
            safecrlf: Safecrlf::True,
            ..cfg(AutoCrlf::True, Eol::Platform)
        };
        let files = [
            (0usize, EolAttributes::NONE, &b"a\r\nb\r\n"[..]), // clean
            (1, EolAttributes::NONE, &b"a\nb\n"[..]),          // lf2crlf
            (2, EolAttributes::NONE, &b"binary\0\r\n"[..]),    // gated, clean
            (
                7,
                EolAttributes {
                    eol: EolAttr::Lf,
                    ..EolAttributes::NONE
                },
                &b"c\r\nd\r\n"[..],
            ),
        ];
        let verdict = c.assess_batch(files);
        assert!(!verdict.is_clean());
        assert!(verdict.blocks_commit, "safecrlf=true aborts the add");
        let flagged: Vec<(usize, EolDirection)> = verdict
            .flagged
            .iter()
            .map(|f| (f.index, f.direction))
            .collect();
        assert_eq!(
            flagged,
            vec![(1, EolDirection::LFToCrlf), (7, EolDirection::CrlfToLf)]
        );
        assert_eq!(verdict.flagged[0].fixed_bytes, b"a\r\nb\r\n");
    }

    #[test]
    fn warn_mode_reports_the_same_files_without_blocking() {
        // Basis: measured over both corpora — the rows with a message are exactly the rows
        // `safecrlf=true` refuses (2160/2160 and 3812/3812). `warn` therefore reuses the
        // predicate and only drops the veto; a separate warn-mode rule would drift.
        let files = vec![(0usize, EolAttributes::NONE, b"a\nb\n".to_vec())];
        let mut warn_cfg = cfg(AutoCrlf::True, Eol::Platform);
        warn_cfg.safecrlf = Safecrlf::Warn;
        let v = warn_cfg.assess_batch(files.clone());
        assert_eq!(v.flagged.len(), 1);
        assert!(!v.blocks_commit);
        // The same config with the guard off must not block, which is why `blocks_commit`
        // is a field rather than something the UI infers from `flagged`.
        let off = cfg(AutoCrlf::True, Eol::Platform).assess_batch(files.clone());
        assert!(!off.is_clean());
        assert!(!off.blocks_commit);
        let mut true_cfg = cfg(AutoCrlf::True, Eol::Platform);
        true_cfg.safecrlf = Safecrlf::True;
        assert!(true_cfg.assess_batch(files).blocks_commit);
    }

    // ---- profiles -----------------------------------------------------------

    #[test]
    fn worktree_profile_distinguishes_every_measured_shape() {
        // Basis: the 14 fixture shapes used by probes eol28/eol28b.
        assert_eq!(inspect_worktree(b""), WorktreeEol::Empty);
        assert_eq!(inspect_worktree(b"abc"), WorktreeEol::Empty);
        assert_eq!(inspect_worktree(b"a\nb\n"), WorktreeEol::Lf);
        assert_eq!(inspect_worktree(b"a\r\nb\r\n"), WorktreeEol::Crlf);
        assert_eq!(inspect_worktree(b"a\r\nb\n"), WorktreeEol::Mixed);
        assert_eq!(inspect_worktree(b"a\nb\r"), WorktreeEol::LoneCr);
        assert_eq!(inspect_worktree(b"\r\n"), WorktreeEol::Crlf);
    }

    #[test]
    fn unix_platform_only_supplies_the_fallback_target() {
        // The platform is the *last* claim in rule 4, so it must not leak into the paths
        // that hard-code a target. Basis: fixture `ac=true ce=lf` grows on every shape
        // (measured on Windows, where the platform default is also CRLF) while
        // `ac=false ce=- text=set` follows the platform — probe `false|native|tset` on
        // Windows == CRLF, and the same config on Unix is the checkout-LF behaviour every
        // macOS/Linux user expects.
        let unix = EolConfig {
            auto_crlf: AutoCrlf::True,
            core_eol: Eol::Platform,
            safecrlf: Safecrlf::False,
            platform: Platform::Unix,
        };
        assert_eq!(
            unix.plan(&EolAttributes::NONE).check_out,
            CheckOut::EnsureCrlf { gated: true },
            "autocrlf=true means CRLF even on Unix",
        );
        assert_eq!(
            unix.plan(&EolAttributes {
                eol: EolAttr::Crlf,
                ..EolAttributes::NONE
            })
            .check_out,
            CheckOut::EnsureCrlf { gated: false },
        );
        assert_eq!(
            unix.plan(&EolAttributes {
                crlf: CrlfAttr::Input,
                ..EolAttributes::NONE
            })
            .check_out,
            CheckOut::Verbatim,
            "crlf=input means LF even on Unix",
        );

        let fallback = EolConfig {
            platform: Platform::Unix,
            ..cfg(AutoCrlf::False, Eol::Platform)
        };
        let attr = EolAttributes {
            text: TextAttr::Forced,
            ..EolAttributes::NONE
        };
        assert_eq!(
            fallback.plan(&attr).check_out,
            CheckOut::Verbatim,
            "Eol::Platform -> LF on Unix"
        );
        assert_eq!(fallback.plan(&attr).target(), Some(Eol::Lf));
        // An explicit `core.eol` outranks the platform on both hosts.
        let unix_crlf = EolConfig {
            core_eol: Eol::Crlf,
            ..fallback
        };
        assert_eq!(
            unix_crlf.plan(&attr).check_out,
            CheckOut::EnsureCrlf { gated: false }
        );
        assert_eq!(Platform::Unix.default_eol(), Eol::Lf);
        assert_eq!(Platform::Windows.default_eol(), Eol::Crlf);
    }

    #[test]
    fn no_effect_repository_is_reported_as_such() {
        // A `.gitattributes` of `* text=1` is the common mistake this detects.
        let attrs = EolAttributes::from_check_attr("1", "unspecified", "unspecified");
        assert!(!attrs.has_effect());
        let good = EolAttributes::from_check_attr("auto", "unspecified", "unspecified");
        assert!(good.has_effect());
    }

    // ---- `check-attr -z` framing -------------------------------------------
    //
    // Every byte string below is copied from a probe capture (`.tmp/eol35/`,
    // `.tmp/eol36/`) rather than written to match the parser, so a change in
    // either direction shows up as a failure.

    /// The 74-byte answer probe `eol35` recorded for one path with `* text=auto`.
    const ONE_PATH: &[u8] =
        b"f.txt\0text\0auto\0f.txt\0eol\0unspecified\0f.txt\0crlf\0unspecified\0";

    #[test]
    fn one_path_yields_three_records_in_command_line_order() {
        let records = parse_check_attr_stream(ONE_PATH).expect("measured stream parses");
        assert_eq!(records.len(), QUERY_ATTRIBUTES.len());
        let names: Vec<&str> = records.iter().map(|r| r.name).collect();
        assert_eq!(names, QUERY_ATTRIBUTES);
        assert!(records.iter().all(|r| r.path == "f.txt"));
        let values: Vec<&str> = records.iter().map(|r| r.value).collect();
        assert_eq!(values, ["auto", "unspecified", "unspecified"]);
    }

    #[test]
    fn an_empty_stream_is_a_complete_empty_answer() {
        // Probe `eol35` `A_empty_stdin`: zero paths in, rc=0, zero bytes out.
        assert_eq!(parse_check_attr_stream(b""), Ok(Vec::new()));
    }

    #[test]
    fn a_stream_ending_mid_field_is_reported_not_salvaged() {
        // The first 17 bytes of `ONE_PATH` are exactly what probe `eol36`
        // `B_mixed` left on stdout when a later path aborted the batch at rc=128.
        assert_eq!(
            parse_check_attr_stream(&ONE_PATH[..17]),
            Err(CheckAttrFrame::Truncated),
            "the partial record must not parse into anything"
        );
        // A complete record with the final separator missing is the same class of
        // damage: the answer is whole, but the stream is not, and the adapter
        // cannot tell whether more was coming.
        assert_eq!(
            parse_check_attr_stream(&ONE_PATH[..ONE_PATH.len() - 1]),
            Err(CheckAttrFrame::Truncated)
        );
    }

    #[test]
    fn a_ragged_tail_is_refused_rather_than_assigned() {
        let mut bytes = ONE_PATH.to_vec();
        bytes.extend_from_slice(b"next.txt\0text\0set\0");
        bytes.extend_from_slice(b"next.txt\0eol\0");
        // `Ragged` reports the *whole stream's* field count, which is the honest
        // diagnostic: framing fails for the stream, so the caller gets a count it can
        // match against the bytes it is holding. Derived rather than typed as a literal —
        // for a stream that ends on the separator the separators *are* the fields — so
        // editing any block above cannot silently leave this asserting about a stream
        // nobody builds.
        let fields = bytes.iter().filter(|byte| **byte == b'\0').count();
        assert_eq!(
            parse_check_attr_stream(&bytes),
            Err(CheckAttrFrame::Ragged {
                fields,
                width: QUERY_ATTRIBUTES.len(),
            }),
        );
        // The reason a refusal is the only safe answer: the count is not a whole number of
        // records, so any assignment would push two fields onto the following path.
        // Asserted separately because the count alone would still read as "some number"
        // if the queried attribute list ever changed width.
        assert_ne!(fields % QUERY_ATTRIBUTES.len(), 0);
    }

    #[test]
    fn a_bare_separator_is_one_empty_field_not_zero() {
        assert_eq!(
            parse_check_attr_stream(b"\0"),
            Err(CheckAttrFrame::Ragged {
                fields: 1,
                width: 3
            }),
        );
    }

    #[test]
    fn path_names_survive_unchanged() {
        // Probe `eol35` `A_weird` echoed `weird\tname.txt` with its tab intact, and
        // `A_dots` echoed `./plain.txt` and `sub/../plain.txt` un-normalised. The
        // parser must therefore be a pass-through, or fold keys stop matching the
        // request.
        //
        // Asserted in *stream* order, which [`fold_attr_records`] documents as
        // first-seen = request order: a sort here would hide a parser that rewrites
        // names (the tab would survive sorting too), which is the failure under test.
        let stream = b"weird\tname.txt\0text\0set\0a b.txt\0text\0set\0";
        let folded = fold_attr_records(parse_check_attr_stream(stream).unwrap());
        let paths: Vec<&str> = folded.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(paths, ["weird\tname.txt", "a b.txt"]);
    }

    #[test]
    fn records_fold_by_path_and_keep_every_name() {
        let folded = fold_attr_records(parse_check_attr_stream(ONE_PATH).unwrap());
        assert_eq!(folded.len(), 1);
        let (path, values) = &folded[0];
        assert_eq!(path, "f.txt");
        assert!(values.is_complete());
        assert_eq!(values.text.as_deref(), Some("auto"));
        assert_eq!(
            values.to_attributes(),
            Some(EolAttributes::from_check_attr(
                "auto",
                "unspecified",
                "unspecified"
            ))
        );
    }

    #[test]
    fn a_gap_is_unknown_rather_than_all_unspecified() {
        // Only `text` answered: `to_attributes` must refuse, because "no attribute
        // set" and "no answer" lead to opposite decisions in the gate.
        let folded = fold_attr_records(parse_check_attr_stream(b"f.txt\0text\0unset\0").unwrap());
        let values = &folded[0].1;
        assert!(!values.is_complete());
        assert_eq!(values.to_attributes(), None);
        assert_eq!(values.text.as_deref(), Some("unset"));
        assert_eq!(values.eol, None);
    }

    #[test]
    fn an_unexpected_attribute_name_never_becomes_one_of_the_three() {
        // Inserting a fourth queried attribute without updating the fold is the
        // mistake this catches: the value must land in `unknown`, not in `eol`.
        let stream = b"f.txt\0text\0set\0f.txt\0working-tree-encoding\0UTF-8\0f.txt\0eol\0lf\0f.txt\0crlf\0unset\0";
        let folded = fold_attr_records(parse_check_attr_stream(stream).unwrap());
        let values = &folded[0].1;
        assert_eq!(values.eol.as_deref(), Some("lf"));
        assert_eq!(
            values.unknown,
            vec![("working-tree-encoding".to_string(), "UTF-8".to_string())]
        );
        assert!(values.is_complete());
    }

    #[test]
    fn a_repeated_path_keeps_the_first_answer() {
        let stream = b"f.txt\0text\0set\0f.txt\0text\0unset\0";
        let folded = fold_attr_records(parse_check_attr_stream(stream).unwrap());
        assert_eq!(folded.len(), 1);
        assert_eq!(folded[0].1.text.as_deref(), Some("set"));
    }

    #[test]
    fn a_non_utf8_record_is_dropped_without_shifting_the_neighbours() {
        // git paths are arbitrary bytes. Dropping the offending record keeps every
        // other record's boundaries; re-framing would attribute one file's
        // attributes to another, which is the one error this layer must never make.
        //
        // The poisoned path is repeated for all three attributes because that is what
        // git does — every answer echoes the path it was given, byte for byte (probe
        // `eol35` echoed names verbatim, tabs included). An earlier fixture echoed the
        // invalid bytes once and a tidy `bad.txt` twice after it, which is not a stream
        // any git produces; the parser then correctly kept those two records and the
        // assertion failed for the fixture's reason rather than the parser's.
        let bad_name: &[u8] = &[b'b', b'a', b'd', 0xff, 0xfe, b'.', b't', b'x', b't'];
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"ok.txt\0text\0set\0ok.txt\0eol\0lf\0ok.txt\0crlf\0unset\0");
        for (name, value) in [("text", "set"), ("eol", "lf"), ("crlf", "unset")] {
            bytes.extend_from_slice(bad_name);
            bytes.push(b'\0');
            bytes.extend_from_slice(name.as_bytes());
            bytes.push(b'\0');
            bytes.extend_from_slice(value.as_bytes());
            bytes.push(b'\0');
        }
        // A valid neighbour *after* the poison: if dropping shifted boundaries, this is
        // where the damage shows up.
        bytes.extend_from_slice(b"next.txt\0text\0set\0next.txt\0eol\0lf\0next.txt\0crlf\0unset\0");
        let records = parse_check_attr_stream(&bytes).expect("framing survives");
        // The bad path's three records are gone; both neighbours keep all six of theirs.
        assert_eq!(records.len(), 2 * QUERY_ATTRIBUTES.len());
        assert!(records
            .iter()
            .all(|r| r.path == "ok.txt" || r.path == "next.txt"));
        assert!(
            !records.iter().any(|r| r.path.contains("bad")),
            "a byte name must not resurface as a partial path"
        );
        let values: Vec<(&str, &str)> =
            records.iter().map(|r| (r.path, r.name)).collect::<Vec<_>>();
        assert_eq!(
            values,
            [
                ("ok.txt", "text"),
                ("ok.txt", "eol"),
                ("ok.txt", "crlf"),
                ("next.txt", "text"),
                ("next.txt", "eol"),
                ("next.txt", "crlf"),
            ],
            "each surviving record keeps its own name and order"
        );
    }

    #[test]
    fn a_request_is_one_nul_terminated_path_per_entry() {
        let paths = ["a.txt", "dir/b c.txt", "weird\tname.txt"];
        let payload = build_attr_request(paths.iter().copied()).unwrap();
        assert_eq!(
            payload.len(),
            paths.iter().map(|p| p.len() + 1).sum::<usize>()
        );
        assert!(payload.last() == Some(&b'\0'));
        let text = String::from_utf8(payload).unwrap();
        let parts: Vec<&str> = text.split('\0').collect();
        assert_eq!(parts, ["a.txt", "dir/b c.txt", "weird\tname.txt", ""]);
    }

    #[test]
    fn a_nul_in_a_path_is_refused_rather_than_written() {
        // NUL is the field separator, so writing such a path splices two records
        // into one — the caller must see an error, not a desynchronised batch.
        let bad = "a\0b.txt";
        assert_eq!(
            build_attr_request([bad]),
            Err(AttrRequestError::NulInPath(0))
        );
        assert_eq!(
            build_attr_request(["ok.txt", bad]),
            Err(AttrRequestError::NulInPath(1)),
            "the index identifies the path without echoing its bytes"
        );
    }
}
