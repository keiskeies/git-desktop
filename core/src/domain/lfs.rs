//! Git LFS pointer recognition (DESIGN.md 2.10.4 「LFS 不可用 … 以指针展示」,
//! 970 fixture case 「LFS 指针」).
//!
//! Pure functions over `&[u8]`: no I/O, no git invocations, no `ApiError`
//! (DESIGN.md 4.12.2 layering; decision D40 ⑥ keeps `core/src/domain/**` at
//! zero `ApiError` occurrences). The diff UI consults this module next to the
//! binary/text classification in [`super::diff`]: a blob that *is* an LFS
//! pointer must render as a pointer card, a blob that *looks like* a damaged
//! pointer must warn, and everything else must stay silent — the three-way
//! [`PointerScan`] exists precisely because those three UX outcomes differ.
//!
//! Sources this module is written against, all read on 2026-12-08:
//! * Git LFS pointer spec, `docs/spec.md`
//!   (<https://github.com/git-lfs/git-lfs/blob/main/docs/spec.md>): "Pointer
//!   files are text files which MUST contain only UTF-8 characters"; "Each
//!   line MUST be of the format `{key} {value}\n` (trailing unix newline)";
//!   "Only a single space character between `{key}` and `{value}`"; "Keys MUST
//!   only use the characters `[a-z] [0-9] . -`"; "The first key is *always*
//!   `version`"; "Lines of key/value pairs MUST be sorted alphabetically in
//!   ascending order (with the exception of `version`, which is always
//!   first)"; "Pointer files must be less than 1024 bytes in size, including
//!   any pointer extension lines"; "Pointer files are unique: that is, there
//!   is exactly one valid encoding for a pointer file"; the required keys
//!   `version` (literal string comparison, case sensitive, no URL
//!   normalisation), `oid` ("`{hash-method}:{hash}`. Currently, only `sha256`
//!   is supported. The hash is lower case hexadecimal") and `size` ("in
//!   bytes").
//! * Reference implementation `lfs/pointer.go`
//!   (<https://github.com/git-lfs/git-lfs/blob/main/lfs/pointer.go>): the
//!   legacy version aliases (`http://git-media.io/v/2`,
//!   `https://hawser.github.com/spec/v1`), `oidRE = ^[0-9a-f]{64}$`,
//!   `matcherRE = "git-media|hawser|git-lfs"`, `pointerKeys =
//!   ["version","oid","size"]`, `parseOid` (type mismatch and case-sensitive
//!   hex are hard errors), `size < 0` rejected, `decodeKVData` requiring the
//!   `version` key first, `Canonical = Encoded() == raw`.
//! * `lfs/scanner.go` (<https://github.com/git-lfs/git-lfs/blob/main/lfs/scanner.go>):
//!   `BlobSizeCutoff = 1024`, "Any file with a size below this cutoff will be
//!   scanned"; `DecodePointerFromBlob` returns a *not-a-pointer* error for
//!   `size >= BlobSizeCutoff` before reading ("Check size before reading").
//! * `errors/types.go` (<https://github.com/git-lfs/git-lfs/blob/main/errors/types.go>):
//!   git-lfs itself distinguishes `NotAPointerError` (pass the blob through,
//!   silent) from `badPointerKeyError` (a pointer claim that failed to
//!   parse), and `StandardizeBadPointerError` demotes *only* a wrong first key
//!   back to not-a-pointer — the precedent for our three-way verdict.
//! * git's clean/smudge-vs-autocrlf ordering, *measured locally* with
//!   `git version 2.56.0.windows.2`: with `filter.f.clean/smudge = cat`,
//!   `core.autocrlf = true`, `*.bin filter=f` (no `text` attribute) and
//!   `*.txt filter=f -text`, the stored blob is LF-terminated while the
//!   *worktree* copy of `ptr-notext.bin` comes back with `\r\n` endings and
//!   `git status` still reports the file clean; the `-text` path keeps LF. So
//!   a legitimate worktree pointer on Windows is routinely CRLF-terminated:
//!   the spec's `{key} {value}\n` rule constrains the blob Git stores, not the
//!   EOL-converted rendering git writes into the worktree, and accepting CRLF
//!   is the difference between this feature working on Windows at all or not.

/// git-lfs's own candidate-size cutoff. `lfs/scanner.go` (main, 2026-12-08):
/// "BlobSizeCutoff is used to determine which files to scan for Git LFS
/// pointers. Any file with a size below this cutoff will be scanned." = 1024,
/// and the decoder rejects `size >= BlobSizeCutoff` as *not a pointer*. The
/// spec agrees: "Pointer files must be less than 1024 bytes in size, including
/// any pointer extension lines." The cap is therefore exclusive: 1023 bytes
/// can be a pointer, 1024 cannot.
///
/// Getting this bound wrong is user-visible in both directions. Too small and
/// real pointers (a canonical one is 130 bytes, but a pointer carrying
/// `ext-*` extension lines approaches the cap) are labelled "Binary file
/// changed" — the exact bug this module exists to remove. Too large and any
/// ordinary text file that happens to open with the version line (a vendored
/// LFS test fixture, a wiki page *about* pointers) gets mislabelled as a
/// pointer, hiding its real diff behind a pointer card. We keep git-lfs's
/// number so our verdict matches what `git lfs status` would say about the
/// same blob.
pub const POINTER_SCAN_CUTOFF: usize = 1024;

/// The public-launch pointer spec URL. The spec is emphatic that matching is
/// literal: "Parsers MUST use simple string comparison on the version, without
/// any URL parsing or normalization. It is case sensitive, and %-encoding is
/// discouraged."
pub const POINTER_VERSION_V1: &str = "https://git-lfs.github.com/spec/v1";

/// Version URLs older clients wrote, which the reference decoder still accepts
/// (`v1Aliases` in `lfs/pointer.go`; the spec: "Blobs created with the
/// pre-release version of the tool generated files with a different version
/// URL. Git LFS can read these files"). Tolerated, flagged through
/// [`Anomaly::LegacyPointerVersion`] because such a repo is a candidate for
/// `git lfs migrate`.
const LEGACY_POINTER_VERSIONS: [&str; 2] = [
    "http://git-media.io/v/2",
    "https://hawser.github.com/spec/v1",
];

/// Substrings `matcherRE` in `lfs/pointer.go` (`"git-media|hawser|git-lfs"`)
/// uses to decide whether a blob is even pointer-shaped. We reuse the signal
/// one step more conservatively: a `version` value we do not recognise that
/// still names one of these projects is a *suspicious* pointer (future or
/// mangled spec URL — the user must learn it may never smudge), while an
/// unrecognised value without any marker is an ordinary text file that merely
/// has a line starting with `version ` and must stay silent. That is the
/// entire false-positive firewall of this module.
const POINTER_NAME_MARKERS: [&str; 3] = ["git-media", "hawser", "git-lfs"];

/// SHA-256 is 256 bits, hex-encoded two nibbles per byte ⇒ 64 characters
/// (spec: "only `sha256` is supported. The hash is lower case hexadecimal";
/// `oidRE = ^[0-9a-f]{64}$` in `lfs/pointer.go`).
pub const POINTER_OID_HEX_LEN: usize = 64;

/// Hash-method prefix the spec admits today ("Currently, only `sha256` is
/// supported."). Kept named because `sha512:` is the first
/// forward-compatibility case: it must classify as malformed, not as a
/// pointer we pretend to understand.
const OID_SHA256_METHOD: &str = "sha256";

/// The three-way verdict for one blob. Collapsing [`PointerScan::Malformed`]
/// into either sibling would hide a real problem. Reported as a *pointer*, a
/// truncated or partially smudged file (checkout interrupted mid-smudge,
/// failed `git lfs pull`, hand-written fixture) silently claims "this is a
/// pointer, the content lives on the server" while the bytes on disk are
/// actually broken. Reported as *not a pointer*, the same file renders as raw
/// pointer text or "Binary file changed" and the user blames the GUI for
/// losing their file. The reference client draws the same line internally:
/// `NotAPointerError` is silently passed through the smudge filter, while a
/// bad-pointer error aborts it (the "Encountered N file(s) that should have
/// been pointers, but weren't" class of failures).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PointerScan {
    /// Unambiguously a pointer: recognised `version` line plus a valid `oid`
    /// and `size`. [`Pointer::diagnostics`] records tolerated deviations
    /// (CRLF worktree copy, BOM, legacy `mtime`) that change nothing about the
    /// object identity.
    Pointer(Pointer),
    /// Pointer-shaped but a mandatory field is missing or invalid: warn.
    Malformed(MalformedPointer),
    /// Not a pointer. Silent by design — the vast majority of blobs take this
    /// branch on every diff render, and a notice here would be noise.
    NotAPointer,
}

impl PointerScan {
    pub fn is_pointer(&self) -> bool {
        matches!(self, Self::Pointer(_))
    }

    pub fn pointer(&self) -> Option<&Pointer> {
        match self {
            Self::Pointer(p) => Some(p),
            _ => None,
        }
    }
}

/// A decoded pointer. Field set mirrors `lfs.Pointer` (`Version`, `Oid`,
/// `Size`, `OidType`, `Extensions`, `Canonical`). Deliberately *not* fields:
/// smudge state, availability of the object in `.git/lfs/objects`, `git lfs
/// install` status, or the executable bit (the spec's "executable bit
/// matching that of the replaced file" lives in the tree entry, not the
/// blob) — none of those is a property of these bytes; adapters own them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pointer {
    /// The version URL exactly as written (the spec forbids normalising it).
    /// Use [`Pointer::is_current_version`] to ask "current spec?".
    pub version: String,
    /// 64-char lower-case hex SHA-256, without the `sha256:` prefix.
    pub oid: String,
    /// Declared object size in bytes ("size is in bytes", spec).
    pub size: u64,
    /// Legacy optional `mtime` (unix seconds). The *current* spec no longer
    /// mentions `mtime` at all (the fetched `docs/spec.md` and `lfs/pointer.go`
    /// contain zero occurrences; `pointerKeys = ["version","oid","size"]` and
    /// `Encoded()` never writes it), but pre-release clients wrote it and their
    /// blobs are still in the wild. We keep it because discarding it silently
    /// loses information a user diagnosing a corrupted checkout may want, and
    /// expose it separately from identity because it is *not* identity: two
    /// pointers to the same object legitimately carry different `mtime`s.
    pub mtime: Option<i64>,
    /// Parsed `ext-<priority>-<name>` extension lines, ascending by priority.
    /// Extension point for later LFS work (locking, custom transfers):
    /// pointer.go parses them (`extRE = ^ext-\d{1}-\w+`,
    /// `parsePointerExtension`) and the spec warns a re-generating tool "MUST
    /// preserve keys that they don't know or care about" — we preserve every
    /// extension line verbatim (raw key and value) so a future writer can
    /// round-trip the pointer, and we flag them because an extension the UI
    /// does not understand means the oid/size pair may not fully describe
    /// what gets downloaded.
    pub extensions: Vec<PointerExtension>,
    /// Non-extension keys we do not know (spec: preserve, don't invent
    /// semantics). Insertion order preserved.
    pub unknown_keys: Vec<String>,
    /// Tolerated deviations from the canonical encoding, in file order. Empty
    /// ⇔ [`Pointer::canonical`].
    pub diagnostics: Vec<Anomaly>,
    /// True when the bytes are exactly the canonical encoding
    /// ([`Pointer::encoded`] with no deviations). Mirrors git-lfs's
    /// `Pointer.Canonical` (`p.Canonical = p.Encoded() == string(buf)`);
    /// the UI can offer "normalise this pointer" only here. Pointers carrying
    /// `mtime` or extension lines are never canonical, matching git-lfs,
    /// whose `Encoded()` emits neither.
    pub canonical: bool,
}

impl Pointer {
    pub fn is_current_version(&self) -> bool {
        self.version == POINTER_VERSION_V1
    }

    /// The oid in its full spec form, `{hash-method}:{hex}` (spec: "`oid` is
    /// `{hash-method}:{hash}`"). Consumers that must echo the oid with its
    /// algorithm — the LFS batch API request body is the standing example —
    /// must use this instead of hard-coding `"sha256:"` at each call site:
    /// [`scan`] only ever produces a sha256 pointer today, so the prefix is
    /// the same constant it validated against; if a later spec admits
    /// `sha512:`, storing and emitting the method changes in exactly this
    /// module instead of in every consumer.
    pub fn oid_with_method(&self) -> String {
        format!("{OID_SHA256_METHOD}:{}", self.oid)
    }

    /// The canonical v1 encoding, byte-for-byte what `git lfs pointer
    /// --file=…` writes ("version …\noid sha256:…\nsize …\n", trailing
    /// newline included). Extension and unknown keys are intentionally
    /// dropped — git-lfs's `Encoded()` does the same, which is exactly why
    /// such pointers report `canonical == false` there and here.
    pub fn encoded(&self) -> String {
        format!(
            "version {POINTER_VERSION_V1}\noid {OID_SHA256_METHOD}:{}\nsize {}\n",
            self.oid, self.size
        )
    }

    /// Sharded local-object path per the spec: files are "stored locally at
    /// `.git/lfs/objects/{OID-PATH}` (where {OID-PATH} is a sharded filepath
    /// of the form `OID[0:2]/OID[2:4]/OID`)". Relative and slash-separated;
    /// the adapter that later offers "reveal cached object" prefixes the
    /// repo's gitdir and answers availability. Pure string work today,
    /// extension point for object-cache checks tomorrow.
    pub fn local_object_path(&self) -> String {
        // Slicing is safe: `oid` is exactly POINTER_OID_HEX_LEN by construction.
        format!(
            ".git/lfs/objects/{}/{}/{}",
            &self.oid[..2],
            &self.oid[2..4],
            self.oid
        )
    }
}

/// One `ext-<priority>-<name> <oid-value>` line, parsed per `pointer.go`
/// (`parsePointerExtension`: key split into `ext` / digit priority / name,
/// value re-parsed through the same strict oid rules).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointerExtension {
    /// Key exactly as written.
    pub key: String,
    /// Value exactly as written (preserve-don't-invent).
    pub value: String,
    /// Priority digit (`extRE` allows a single decimal digit; an unparseable
    /// priority keeps 0 — we preserve rather than reject).
    pub priority: u8,
    pub name: String,
    /// Parsed oid when the value is a well-formed `sha256:<hex>`; `None`
    /// leaves the raw value in [`Self::value`].
    pub oid: Option<String>,
}

/// Machine-readable facts about *why* a pointer-shaped blob is not a usable
/// pointer, with the offending text attached. The domain must not compose
/// user-facing sentences (i18n gate, D40), but the UI needs more than "bad"
/// to explain a corrupted file — and `salvaged_*` lets it still say
/// "points at sha256:4d7a…?" when only one field is broken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MalformedPointer {
    pub reason: MalformedReason,
    /// Deviations noticed before the fatal field (line endings, …) — useful
    /// context when the file was truncated by a killed checkout.
    pub diagnostics: Vec<Anomaly>,
    pub salvaged_oid: Option<String>,
    pub salvaged_size: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MalformedReason {
    /// A `version` line naming an LFS project (it contains a marker from
    /// [`POINTER_NAME_MARKERS`]) whose URL we do not accept — a future spec
    /// version or a corrupted URL. git-lfs errors rather than passing such a
    /// blob through (`verifyVersion`), and so do we: it can never smudge.
    /// Not a false-positive risk: unrelated text never contains the markers,
    /// and without them the verdict is `NotAPointer`.
    UnknownVersion {
        found: String,
    },
    /// No `oid` line after a recognised version.
    MissingOid,
    InvalidOid(OidProblem),
    /// No `size` line after a recognised version.
    MissingSize,
    InvalidSize(SizeProblem),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OidProblem {
    /// `oid` without a value.
    Empty,
    /// Missing the `{hash-method}:` prefix (spec; pointer.go requires two
    /// colon-separated parts).
    MissingHashPrefix { found: String },
    /// e.g. `sha512:` — spec admits only sha256 today (pointer.go's
    /// "Invalid OID type").
    UnsupportedHashMethod { found: String },
    /// Wrong length, non-hex characters, or upper case. We deliberately do
    /// *not* lower-case-and-accept: the oid is a byte-exact key — the on-disk
    /// cache path is `.git/lfs/objects/{oid[0:2]}/{oid[2:4]}/{oid}` and the
    /// batch API sends the string verbatim — so silently normalising would
    /// show the user an identity no server or cache will ever resolve,
    /// turning a visible "corrupted pointer" warning into an invisible
    /// `[not_found]` at download time. git-lfs is equally strict
    /// (`oidRE = ^[0-9a-f]{64}$`).
    NotLowercaseHex64 { found: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SizeProblem {
    /// `size` without a value.
    Empty,
    /// Not a plain run of ASCII digits. Stricter than Go's
    /// `strconv.ParseInt`, which would also take `+42` or `0x…`-free spaces —
    /// a pointer with `size +42` was edited by a human or a broken tool, and
    /// showing it as valid would launder that edit into a confident pointer
    /// card. (git-lfs itself also rejects a value the parser trips over.)
    NotDecimal { found: String },
    /// The spec says "size is in bytes"; bytes cannot be negative, and
    /// `decodeKV` rejects `size < 0` explicitly.
    Negative { found: String },
    /// More decimal digits than `u64` holds — saturating would display a
    /// plausible-but-wrong file size, so we refuse. Policy note: git-lfs
    /// parses into `int64` and rejects every value ≥ 2⁶³; we accept the
    /// narrower interval [2⁶³, 2⁶⁴) because our `size` is a *declared* byte
    /// count only ever compared and displayed, no real object approaches
    /// that bound, and reading it as `u64` keeps "size is in bytes" (spec)
    /// from needing a sign bit.
    Overflow { found: String },
}

/// Tolerated deviations: facts that would make strict git-lfs refuse the blob
/// but which must not cost the user the pointer view, because every one of
/// them has a benign explanation rooted in how git or an editor touched the
/// file rather than in LFS itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Anomaly {
    /// Leading UTF-8 BOM. Not producible by git-lfs (which writes ASCII), but
    /// Windows editors add one on "Save As", which would otherwise demote
    /// every hand-touched pointer to "not a pointer" (or worse, "binary").
    /// Stripped for parsing, recorded here, kills `canonical`.
    ByteOrderMark,
    /// CRLF line endings — the normal worktree spelling under
    /// `core.autocrlf=true` on a path without the `-text` attribute (module
    /// header, measured with git 2.56.0). Informational, not an error, for
    /// exactly that reason; it also must not make a CRLF-vs-LF pair of the
    /// same pointer look like a change ([`compare_sides`]).
    CrLfLineEndings,
    /// No trailing `\n` (the spec mandates one; a truncated checkout lacks it).
    MissingTrailingNewline,
    /// A key indented with spaces/tabs.
    LeadingWhitespace { line: usize },
    /// Blank line between key/value lines. git-lfs skips empty lines
    /// (`if len(text) == 0 { continue }` in `decodeKVData`), so we do too.
    BlankLine { line: usize },
    /// `key` with no value part at all, or separated by more than the single
    /// mandated space (spec: "Only a single space character between `{key}`
    /// and `{value}`"). Tolerated for the mandatory keys' *values* because an
    /// extra space corrupts nothing strictness protects; a value-less `oid`
    /// still lands in [`OidProblem::Empty`] via the field parser.
    KeySpacingDeviation { line: usize },
    /// Key characters outside the spec's `[a-z] [0-9] . -`. Tolerated because
    /// classification never keys off an unknown key's spelling; the mandatory
    /// keys are matched literally, so a typo there fails as missing-field.
    KeyOutsideKeySpec { line: usize, key: String },
    /// Spec: "Lines of key/value pairs MUST be sorted alphabetically … (with
    /// the exception of `version`, which is always first)". git-lfs *errors*
    /// on this; we keep the pointer verdict, because a hand-written or
    /// fixture pointer with swapped `oid`/`size` lines is unambiguous to a
    /// human, and demoting it would replace a helpful pointer card with a
    /// scary warning.
    KeysOutOfOrder { line: usize, found: String },
    /// Same key twice. Spec: "Pointer files are unique: that is, there is
    /// exactly one valid encoding for a pointer file" ⇒ non-canonical. We
    /// take the *last* occurrence, matching git-lfs's `map[key] = value`
    /// overwrite, so our oid/size agree with whatever git-lfs would compute
    /// for the same file.
    DuplicateKey { key: String },
    /// Version URL from the git-media/hawser era (see
    /// [`LEGACY_POINTER_VERSIONS`]).
    LegacyPointerVersion,
    /// Pointer carries the removed-again `mtime` key (see [`Pointer::mtime`]).
    MtimeField,
    /// `mtime` whose value is not a signed integer. Still a pointer: `mtime`
    /// is absent from the current spec, from git-lfs's `Pointer` struct and
    /// from `Encoded()`, so nothing about object identity depends on it, and
    /// demoting the blob would resurrect the "Binary file changed" bug for a
    /// field the transport ignores.
    MalformedMtime { value: String },
    /// Extension line present; oid/size are shown, extension semantics are
    /// not resolved (extension point — see [`Pointer::extensions`]).
    ExtensionKeyIgnored { key: String },
}

/// Classify one blob's content as an LFS pointer.
///
/// Tolerance policy, field by field — strict wherever a field *identifies the
/// object*, tolerant wherever the deviation cannot change what the object is:
/// * size ≥ [`POINTER_SCAN_CUTOFF`] ⇒ [`PointerScan::NotAPointer`] before any
///   parsing (git-lfs checks size before reading);
/// * non-UTF-8 ⇒ not a pointer ("Pointer files … MUST contain only UTF-8
///   characters"; that blob is what `ContentStatus::classify` calls binary);
/// * the first non-blank line must be key `version`; any other first key is
///   not a pointer, mirroring git-lfs's `StandardizeBadPointerError`, which
///   demotes "expected key version, got X" to `NotAPointerError` so `git add`
///   of ordinary text can never fail as "bad pointer";
/// * the version URL is compared literally (spec), accepting the two legacy
///   aliases; an unknown URL that still names an LFS project is *malformed*;
///   anything else is *not a pointer*;
/// * `oid` and `size` are strict ([`OidProblem`]/[`SizeProblem`]);
/// * `mtime`, unknown keys, blank lines, CRLF/BOM/indent/missing final
///   newline, key order and duplicates are tolerated with [`Anomaly`] records.
pub fn scan(bytes: &[u8]) -> PointerScan {
    // Size gate first, exactly like `DecodePointerFromBlob` ("Check size
    // before reading"): it bounds the work AND implements the spec's "must be
    // less than 1024 bytes". The comparison is `>=` because the cap is
    // exclusive on both sides of the reference.
    if bytes.len() >= POINTER_SCAN_CUTOFF {
        return PointerScan::NotAPointer;
    }
    let (body, bom) = match bytes.strip_prefix(&[0xEF, 0xBB, 0xBF][..]) {
        Some(rest) => (rest, true),
        None => (bytes, false),
    };
    let Ok(text) = std::str::from_utf8(body) else {
        return PointerScan::NotAPointer;
    };

    let mut diagnostics: Vec<Anomaly> = Vec::new();
    if bom {
        diagnostics.push(Anomaly::ByteOrderMark);
    }
    if !text.is_empty() && !text.ends_with('\n') {
        diagnostics.push(Anomaly::MissingTrailingNewline);
    }

    let mut version: Option<String> = None;
    let mut oid: Option<Result<String, OidProblem>> = None;
    let mut size: Option<Result<u64, SizeProblem>> = None;
    let mut mtime: Option<Option<i64>> = None;
    let mut extensions: Vec<PointerExtension> = Vec::new();
    let mut unknown_keys: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut saw_crlf = false;

    let lines: Vec<&str> = text.split('\n').collect();
    let last = lines.len() - 1;
    for (index, raw) in lines.iter().enumerate() {
        let line_no = index + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.len() != raw.len() {
            saw_crlf = true;
        }
        if line.trim().is_empty() {
            // The final empty piece after a trailing newline is the spec's
            // "trailing unix newline", not a blank line.
            if !line.is_empty() || index < last {
                diagnostics.push(Anomaly::BlankLine { line: line_no });
            }
            continue;
        }
        let indented = line.len() != line.trim_start().len();
        if indented {
            diagnostics.push(Anomaly::LeadingWhitespace { line: line_no });
        }
        let line = line.trim_start();
        let Some((key, value)) = line.split_once(' ') else {
            // `key` with no space at all. Before the version is settled this
            // is git-lfs's "error reading line" / wrong-first-key path ⇒ not
            // a pointer (ordinary text files hit this constantly).
            if version.is_none() {
                return PointerScan::NotAPointer;
            }
            let key = line;
            diagnostics.push(Anomaly::KeySpacingDeviation { line: line_no });
            if !key_valid(key) {
                diagnostics.push(Anomaly::KeyOutsideKeySpec {
                    line: line_no,
                    key: key.to_string(),
                });
            }
            match key {
                "oid" => oid = Some(Err(OidProblem::Empty)),
                "size" => size = Some(Err(SizeProblem::Empty)),
                "mtime" => {
                    mtime = Some(None);
                    diagnostics.push(Anomaly::MtimeField);
                    diagnostics.push(Anomaly::MalformedMtime {
                        value: String::new(),
                    });
                }
                _ => {}
            }
            continue;
        };
        if !key_valid(key) {
            diagnostics.push(Anomaly::KeyOutsideKeySpec {
                line: line_no,
                key: key.to_string(),
            });
        }
        let trimmed = value.trim_start_matches(' ').trim_end();
        if trimmed.len() != value.len() {
            diagnostics.push(Anomaly::KeySpacingDeviation { line: line_no });
        }
        let value = trimmed;

        if seen.iter().any(|k| k == key) {
            diagnostics.push(Anomaly::DuplicateKey {
                key: key.to_string(),
            });
        } else {
            seen.push(key.to_string());
        }

        if version.is_none() {
            // "The first key is always version" (spec). A different first key
            // is standardised to not-a-pointer by git-lfs; a text file whose
            // first line merely *starts with* `version ` is the false
            // positive this branch kills.
            if key != "version" {
                return PointerScan::NotAPointer;
            }
            if is_recognised_version(value) {
                if value != POINTER_VERSION_V1 {
                    diagnostics.push(Anomaly::LegacyPointerVersion);
                }
                version = Some(value.to_string());
            } else if POINTER_NAME_MARKERS.iter().any(|m| value.contains(m)) {
                return malformed(
                    MalformedReason::UnknownVersion {
                        found: value.to_string(),
                    },
                    diagnostics,
                    None,
                    None,
                );
            } else {
                return PointerScan::NotAPointer;
            }
            continue;
        }

        match key {
            "oid" => {
                if oid.is_none() {
                    expect_order(&mut diagnostics, line_no, key, &seen);
                }
                oid = Some(parse_oid(value));
            }
            "size" => {
                if size.is_none() {
                    expect_order(&mut diagnostics, line_no, key, &seen);
                }
                size = Some(parse_size(value));
            }
            "mtime" => {
                diagnostics.push(Anomaly::MtimeField);
                match value.parse::<i64>() {
                    Ok(secs) => mtime = Some(Some(secs)),
                    Err(_) => {
                        mtime = Some(None);
                        diagnostics.push(Anomaly::MalformedMtime {
                            value: value.to_string(),
                        });
                    }
                }
            }
            _ if is_extension_key(key) => {
                diagnostics.push(Anomaly::ExtensionKeyIgnored {
                    key: key.to_string(),
                });
                extensions.push(parse_extension(key, value));
            }
            _ => {
                if !unknown_keys.iter().any(|k| k == key) {
                    unknown_keys.push(key.to_string());
                }
            }
        }
    }

    if saw_crlf {
        // First in the list: the line-ending story reads first in any "why is
        // this pointer different from the committed one" explanation.
        diagnostics.insert(0, Anomaly::CrLfLineEndings);
    }

    let Some(version) = version else {
        // BOM-only / blank / whitespace-only blob. The spec's "an empty file
        // is the pointer for an empty file" is a pass-through *rule*, not a
        // claim: git-lfs never writes a pointer blob for empty files, and
        // labelling every empty blob as LFS-managed would be this module's
        // own new false positive.
        return PointerScan::NotAPointer;
    };

    let salvaged_oid = oid.as_ref().and_then(|r| r.as_ref().ok().cloned());
    let salvaged_size = size.as_ref().and_then(|r| r.as_ref().ok().copied());

    let oid = match oid {
        None => return malformed(MalformedReason::MissingOid, diagnostics, None, None),
        Some(Err(problem)) => {
            return malformed(
                MalformedReason::InvalidOid(problem),
                diagnostics,
                salvaged_oid,
                salvaged_size,
            )
        }
        Some(Ok(oid)) => oid,
    };
    let size = match size {
        None => {
            return malformed(
                MalformedReason::MissingSize,
                diagnostics,
                salvaged_oid,
                None,
            )
        }
        Some(Err(problem)) => {
            return malformed(
                MalformedReason::InvalidSize(problem),
                diagnostics,
                salvaged_oid,
                salvaged_size,
            )
        }
        Some(Ok(size)) => size,
    };

    extensions.sort_by_key(|ext| ext.priority);
    let diagnostics_len = diagnostics.len();
    let pointer = Pointer {
        version,
        oid,
        size,
        mtime: mtime.unwrap_or(None),
        extensions,
        unknown_keys,
        canonical: false, // resolved immediately below
        diagnostics,
    };
    let canonical =
        diagnostics_len == 0 && pointer.unknown_keys.is_empty() && pointer.encoded() == text;
    PointerScan::Pointer(Pointer {
        canonical,
        ..pointer
    })
}

fn malformed(
    reason: MalformedReason,
    diagnostics: Vec<Anomaly>,
    salvaged_oid: Option<String>,
    salvaged_size: Option<u64>,
) -> PointerScan {
    PointerScan::Malformed(MalformedPointer {
        reason,
        diagnostics,
        salvaged_oid,
        salvaged_size,
    })
}

fn is_recognised_version(value: &str) -> bool {
    value == POINTER_VERSION_V1 || LEGACY_POINTER_VERSIONS.contains(&value)
}

/// Spec key charset: "Keys MUST only use the characters `[a-z] [0-9] . -`."
fn key_valid(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
}

/// `extRE = ^ext-\d{1}-\w+` in `lfs/pointer.go`, relaxed to "starts with
/// `ext-` plus a digit" for *detection*: a blob with a malformed extension key
/// still points at a real object via oid/size, and [`Anomaly::KeyOutsideKeySpec`]
/// plus [`Anomaly::ExtensionKeyIgnored`] record the oddity.
fn is_extension_key(key: &str) -> bool {
    key.strip_prefix("ext-")
        .map(|rest| {
            let mut chars = rest.chars();
            matches!(chars.next(), Some(d) if d.is_ascii_digit())
        })
        .unwrap_or(false)
}

fn parse_extension(key: &str, value: &str) -> PointerExtension {
    // `parsePointerExtension` splits the key into ext / priority / name with
    // at most three parts; anything odd keeps priority 0 and the whole key as
    // the name — we preserve rather than reject (spec: preserve unknown
    // keys; rejecting would demote a usable pointer over a decoration).
    let mut parts = key.splitn(3, '-');
    let _ = parts.next(); // "ext"
    let (priority, name) = match (parts.next(), parts.next()) {
        (Some(p), Some(n)) => (p.parse::<u8>().unwrap_or(0), n.to_string()),
        _ => (0, key.to_string()),
    };
    PointerExtension {
        key: key.to_string(),
        value: value.to_string(),
        priority,
        name,
        oid: parse_oid(value).ok(),
    }
}

/// Canonical ordering after `version` is `ext-*`, `mtime`, `oid`, `size`
/// (spec: sorted ascending with `version` first; alphabetically e < m < o <
/// s). Called for `oid`/`size` on first sight with `seen` already containing
/// the current key: `oid` is out of order once `size` has been seen, `size`
/// is out of order before `oid` has been seen. `mtime` needs no check — it
/// sorts before both, so any position among the mandatory keys is legal.
fn expect_order(diagnostics: &mut Vec<Anomaly>, line_no: usize, key: &str, seen: &[String]) {
    let violation = match key {
        "oid" => seen.iter().any(|k| k == "size"),
        "size" => !seen.iter().any(|k| k == "oid"),
        _ => false,
    };
    if violation {
        diagnostics.push(Anomaly::KeysOutOfOrder {
            line: line_no,
            found: key.to_string(),
        });
    }
}

fn parse_oid(value: &str) -> Result<String, OidProblem> {
    if value.is_empty() {
        return Err(OidProblem::Empty);
    }
    // pointer.go `parseOid`: `strings.SplitN(value, ":", 2)` must yield two
    // parts ("Invalid OID value"), part 0 must equal "sha256" ("Invalid OID
    // type"), part 1 must match `^[0-9a-f]{64}$` ("Invalid OID").
    let Some((method, hex)) = value.split_once(':') else {
        return Err(OidProblem::MissingHashPrefix {
            found: value.to_string(),
        });
    };
    if method != OID_SHA256_METHOD {
        return Err(OidProblem::UnsupportedHashMethod {
            found: method.to_string(),
        });
    }
    if hex.len() != POINTER_OID_HEX_LEN
        || !hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(OidProblem::NotLowercaseHex64 {
            found: value.to_string(),
        });
    }
    Ok(hex.to_string())
}

fn parse_size(value: &str) -> Result<u64, SizeProblem> {
    if value.is_empty() {
        return Err(SizeProblem::Empty);
    }
    if value.starts_with(['-', '+']) {
        // pointer.go's ParseInt would accept `+42`; we do not (see
        // SizeProblem::NotDecimal). Sign present ⇒ someone edited the
        // pointer; report it by sign so the warning reads correctly.
        return Err(SizeProblem::Negative {
            found: value.to_string(),
        });
    }
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SizeProblem::NotDecimal {
            found: value.to_string(),
        });
    }
    value.parse::<u64>().map_err(|_| SizeProblem::Overflow {
        found: value.to_string(),
    })
}

// ---------------------------------------------------------------------------
// Diff-side comparison
// ---------------------------------------------------------------------------

/// One side of a file diff, expressed as bytes plus existence. The adapter
/// layer feeds whatever [`super::diff::ContentStatus`] already produced; an
/// absent side (added or deleted file) must be [`Side::Absent`], *not* empty
/// bytes — empty bytes scan as "empty file", the wrong story (see [`scan`]).
#[derive(Clone, Copy, Debug)]
pub enum Side<'a> {
    Absent,
    Bytes(&'a [u8]),
}

impl Side<'_> {
    /// `None` = the path does not exist on this side (index/HEAD/worktree
    /// missing), matching how [`super::patch::file_patch`] is told about
    /// added/deleted files.
    pub fn from_option(bytes: Option<&[u8]>) -> Side<'_> {
        match bytes {
            None => Side::Absent,
            Some(bytes) => Side::Bytes(bytes),
        }
    }
}

/// What one side turned out to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffSide<'a> {
    Absent,
    Pointer(Pointer),
    /// Looks-like-a-pointer-but-malformed; the [`MalformedPointer`] travels
    /// with it because the warning text needs `reason`.
    Malformed(MalformedPointer),
    /// Real content (text or binary), scanned and found not pointer-shaped.
    /// The bytes are handed back so the caller avoids a second lookup when it
    /// decides to render them.
    Content(&'a [u8]),
}

impl DiffSide<'_> {
    pub fn kind(&self) -> DiffSideKind {
        match self {
            DiffSide::Absent => DiffSideKind::Absent,
            DiffSide::Pointer(_) => DiffSideKind::Pointer,
            DiffSide::Malformed(_) => DiffSideKind::MalformedPointer,
            DiffSide::Content(_) => DiffSideKind::Content,
        }
    }

    pub fn pointer(&self) -> Option<&Pointer> {
        match self {
            DiffSide::Pointer(p) => Some(p),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffSideKind {
    Absent,
    Pointer,
    MalformedPointer,
    Content,
}

/// The object identity a pointer card shows: oid + declared size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectId {
    pub oid: String,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    /// Absent on the old side.
    Added,
    /// Absent on the new side.
    Removed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Old,
    New,
}

/// The verdict the diff UI needs. Supported cases (every combination of
/// [`DiffSideKind`] × [`DiffSideKind`], precedence as implemented in
/// [`classify`]):
///
/// * either side malformed → [`DiffOutcome::Malformed`] (checked first: a
///   half-smudged file in an add/delete pair is still a half-smudged file);
/// * pointer/pointer → [`DiffOutcome::SameObject`] /
///   [`DiffOutcome::SameOidDifferentSize`] / [`DiffOutcome::DifferentObject`]
///   — "Binary file changed" for a pair whose oid matches is the lie this
///   comparison exists to prevent;
/// * pointer vs plain content either way → [`DiffOutcome::PointerVsContent`]
///   (exactly the LFS-not-installed / filter-skipped diff: the worktree holds
///   a pointer while the index holds content, or vice versa);
/// * one side absent → [`DiffOutcome::OneSided`];
/// * content/content (including both-absent) → [`DiffOutcome::NotLfs`].
///
/// Deliberately *not* computed here, with reasons:
/// * whether a pointer-vs-content pair's real bytes differ — impossible from
///   content alone: one side was never smudged (or never cleaned), and
///   guessing would be the "Binary file changed" lie in a nicer costume. The
///   UI shows the pointer card plus "cannot compare: one side is a pointer"
///   and the install-LFS / `git lfs pull` remedy DESIGN 453 promises;
/// * rename detection, cross-path moves, and `git lfs locks` state — neither
///   is a content property; adapters add them;
/// * extension-key or unknown-key equality: an extension line does not change
///   which object downloads, so it must not flip SameObject.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffOutcome {
    /// Same oid *and* size on both sides. Note this holds across a CRLF
    /// worktree pointer vs an LF index pointer — identical object, different
    /// EOL spelling; rendering that as "changed" is the classic Windows
    /// phantom-modification complaint.
    SameObject { oid: String, size: u64 },
    /// Same oid, different declared size. Two sizes for one SHA-256 would
    /// contradict "oid tracks the unique object id for the file" (spec), so
    /// this reads as repository corruption rather than history — kept a
    /// distinct variant so the UI never dresses it up as a normal re-upload.
    SameOidDifferentSize {
        oid: String,
        old_size: u64,
        new_size: u64,
    },
    /// Different oid: the LFS object behind the file really changed.
    DifferentObject { old: ObjectId, new: ObjectId },
    /// File added or removed; `present` says what the surviving side is
    /// (pointer cards and malformed warnings both flow from it).
    OneSided {
        presence: Presence,
        present: DiffSideKind,
    },
    /// Exactly one side is a valid pointer, the other is real content — the
    /// 「LFS 不可用」 state in DESIGN 453: show the pointer, suppress the
    /// line diff.
    PointerVsContent {
        pointer_side: Which,
        pointer: ObjectId,
    },
    /// Either side looked like a pointer but failed validation; the full
    /// [`MalformedPointer`] (reason included) is kept inside [`SideDiff`].
    Malformed {
        old: DiffSideKind,
        new: DiffSideKind,
    },
    /// Nothing pointer-related on either side: continue with the ordinary
    /// text/binary diff.
    NotLfs,
}

/// The comparison plus the resolved sides, so the caller renders from one
/// pass over the bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SideDiff<'a> {
    pub old: DiffSide<'a>,
    pub new: DiffSide<'a>,
    pub outcome: DiffOutcome,
}

/// Resolve both sides and answer "did the LFS content actually change?".
pub fn compare_sides<'a>(old: Side<'a>, new: Side<'a>) -> SideDiff<'a> {
    let old = resolve_side(old);
    let new = resolve_side(new);
    let outcome = classify(&old, &new);
    SideDiff { old, new, outcome }
}

fn resolve_side(side: Side<'_>) -> DiffSide<'_> {
    match side {
        Side::Absent => DiffSide::Absent,
        Side::Bytes(bytes) => match scan(bytes) {
            PointerScan::Pointer(pointer) => DiffSide::Pointer(pointer),
            PointerScan::Malformed(problem) => DiffSide::Malformed(problem),
            PointerScan::NotAPointer => DiffSide::Content(bytes),
        },
    }
}

fn classify(old: &DiffSide<'_>, new: &DiffSide<'_>) -> DiffOutcome {
    let old_kind = old.kind();
    let new_kind = new.kind();

    if old_kind == DiffSideKind::MalformedPointer || new_kind == DiffSideKind::MalformedPointer {
        return DiffOutcome::Malformed {
            old: old_kind,
            new: new_kind,
        };
    }
    match (old.pointer(), new.pointer()) {
        (Some(o), Some(n)) => {
            if o.oid == n.oid {
                if o.size == n.size {
                    return DiffOutcome::SameObject {
                        oid: o.oid.clone(),
                        size: o.size,
                    };
                }
                return DiffOutcome::SameOidDifferentSize {
                    oid: o.oid.clone(),
                    old_size: o.size,
                    new_size: n.size,
                };
            }
            return DiffOutcome::DifferentObject {
                old: ObjectId {
                    oid: o.oid.clone(),
                    size: o.size,
                },
                new: ObjectId {
                    oid: n.oid.clone(),
                    size: n.size,
                },
            };
        }
        (Some(p), None) if new_kind == DiffSideKind::Content => {
            return DiffOutcome::PointerVsContent {
                pointer_side: Which::Old,
                pointer: ObjectId {
                    oid: p.oid.clone(),
                    size: p.size,
                },
            };
        }
        (None, Some(p)) if old_kind == DiffSideKind::Content => {
            return DiffOutcome::PointerVsContent {
                pointer_side: Which::New,
                pointer: ObjectId {
                    oid: p.oid.clone(),
                    size: p.size,
                },
            };
        }
        _ => {}
    }
    match (old_kind, new_kind) {
        (DiffSideKind::Absent, DiffSideKind::Pointer | DiffSideKind::Content) => {
            DiffOutcome::OneSided {
                presence: Presence::Added,
                present: new_kind,
            }
        }
        (DiffSideKind::Pointer | DiffSideKind::Content, DiffSideKind::Absent) => {
            DiffOutcome::OneSided {
                presence: Presence::Removed,
                present: old_kind,
            }
        }
        _ => DiffOutcome::NotLfs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OID: &str = "4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393";

    fn canonical() -> String {
        format!("version {POINTER_VERSION_V1}\noid sha256:{OID}\nsize 12345\n")
    }

    fn pointer_of(bytes: &[u8]) -> Pointer {
        match scan(bytes) {
            PointerScan::Pointer(p) => p,
            other => panic!("expected pointer, got {other:?}"),
        }
    }

    fn pointer_of_text(text: &str) -> Pointer {
        pointer_of(text.as_bytes())
    }

    fn malformed_of(text: &str) -> MalformedPointer {
        match scan(text.as_bytes()) {
            PointerScan::Malformed(m) => m,
            other => panic!("expected malformed, got {other:?}"),
        }
    }

    #[test]
    fn canonical_pointer_round_trips() {
        let bytes = canonical().into_bytes();
        let pointer = pointer_of(&bytes);
        assert_eq!(pointer.oid, OID);
        assert_eq!(pointer.size, 12345);
        assert_eq!(pointer.mtime, None);
        assert!(pointer.canonical);
        assert!(pointer.diagnostics.is_empty());
        assert_eq!(pointer.encoded(), canonical());
        // The oid keeps its method for consumers (batch API, status rows) so
        // no call site has to assume sha256 (spec: oid is `{hash-method}:{hash}`).
        assert_eq!(pointer.oid_with_method(), format!("sha256:{OID}"));
        // Spec: "OID[0:2]/OID[2:4]/OID" under .git/lfs/objects.
        assert_eq!(
            pointer.local_object_path(),
            format!(".git/lfs/objects/4d/7a/{OID}")
        );
    }

    #[test]
    fn pointer_with_mtime_is_a_pointer() {
        let text = format!(
            "version {POINTER_VERSION_V1}\nmtime 1453252767\noid sha256:{OID}\nsize 12345\n"
        );
        let pointer = pointer_of_text(&text);
        assert_eq!(pointer.mtime, Some(1_453_252_767));
        assert!(pointer.diagnostics.contains(&Anomaly::MtimeField));
        // git-lfs Encoded() has no mtime ⇒ not canonical, exactly like
        // `Pointer.Canonical` in the reference client.
        assert!(!pointer.canonical);
    }

    #[test]
    fn malformed_mtime_does_not_demote_the_pointer() {
        let text =
            format!("version {POINTER_VERSION_V1}\noid sha256:{OID}\nsize 12345\nmtime soon\n");
        let pointer = pointer_of_text(&text);
        assert_eq!(pointer.mtime, None);
        assert!(pointer
            .diagnostics
            .iter()
            .any(|d| matches!(d, Anomaly::MalformedMtime { value } if value == "soon")));
    }

    #[test]
    fn crlf_worktree_pointer_is_accepted() {
        // Measured (module header): core.autocrlf=true checkouts write exactly
        // this into the worktree; rejecting it would break the feature on
        // every Windows clone of an LFS repo.
        let text = canonical().replace('\n', "\r\n");
        let pointer = pointer_of_text(&text);
        assert_eq!(pointer.oid, OID);
        assert!(!pointer.canonical); // the blob in git is LF; this is the rendering
        assert_eq!(pointer.diagnostics[0], Anomaly::CrLfLineEndings);

        // The whole point: CRLF-vs-LF spelling must not read as a change.
        let lf = canonical();
        let diff = compare_sides(Side::Bytes(lf.as_bytes()), Side::Bytes(text.as_bytes()));
        assert_eq!(
            diff.outcome,
            DiffOutcome::SameObject {
                oid: OID.to_string(),
                size: 12345
            }
        );
    }

    #[test]
    fn utf8_bom_is_tolerated() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend(canonical().into_bytes());
        let pointer = pointer_of(&bytes);
        assert_eq!(pointer.oid, OID);
        assert!(pointer.diagnostics.contains(&Anomaly::ByteOrderMark));
        assert!(!pointer.canonical);
    }

    /// Pad a canonical pointer with one filler `comment` line (an unknown key:
    /// spec says preserve unknown keys, and it must not change the verdict)
    /// to an exact byte length.
    fn padded_to(len: usize) -> Vec<u8> {
        let prefix = "comment ";
        let base = canonical();
        let fill = len - base.len() - prefix.len() - 1; // 1 = trailing \n
        let mut text = base;
        text.push_str(prefix);
        text.push_str(&"a".repeat(fill));
        text.push('\n');
        assert_eq!(text.len(), len);
        text.into_bytes()
    }

    #[test]
    fn pointer_one_byte_under_the_cutoff_still_scans() {
        let bytes = padded_to(POINTER_SCAN_CUTOFF - 1);
        let pointer = pointer_of(&bytes);
        assert_eq!(pointer.oid, OID);
        assert_eq!(pointer.unknown_keys, vec!["comment".to_string()]);
    }

    #[test]
    fn pointer_at_exactly_the_cutoff_is_not_a_pointer() {
        // Both sources are exclusive: spec "must be less than 1024 bytes";
        // git-lfs `if b.Size >= BlobSizeCutoff { … not-a-pointer }`.
        let bytes = padded_to(POINTER_SCAN_CUTOFF);
        assert_eq!(scan(&bytes), PointerScan::NotAPointer);
    }

    #[test]
    fn oversized_blob_is_silently_not_a_pointer() {
        let mut bytes = canonical().into_bytes();
        bytes.resize(POINTER_SCAN_CUTOFF * 8, b' ');
        assert_eq!(scan(&bytes), PointerScan::NotAPointer);
    }

    #[test]
    fn text_file_merely_starting_with_version_keyword_stays_silent() {
        // The false positive this design exists to avoid: a changelog or a
        // wiki page quoting the format.
        let text = "version 2\nauthor: somebody\nsize huge\n";
        assert_eq!(scan(text.as_bytes()), PointerScan::NotAPointer);
        // `version` not the first key at all:
        assert_eq!(
            scan(b"changelog\nversion https://git-lfs.github.com/spec/v1\n".as_slice()),
            PointerScan::NotAPointer
        );
        // version line, unknown URL, no LFS marker → still silent (it is
        // somebody else's metadata):
        assert_eq!(
            scan(b"version 1.2.3-alpha\noid sha256:deadbeef\nsize 4\n".as_slice()),
            PointerScan::NotAPointer
        );
    }

    #[test]
    fn unknown_version_naming_lfs_is_malformed_not_silent() {
        // A URL that names the project but that we cannot resolve will never
        // smudge; the user must hear about it (pointer.go verifyVersion errors
        // rather than passing the blob through).
        let m = malformed_of("version https://git-lfs.github.com/spec/v2\noid sha256:x\nsize 1\n");
        assert_eq!(
            m.reason,
            MalformedReason::UnknownVersion {
                found: "https://git-lfs.github.com/spec/v2".to_string()
            }
        );
    }

    #[test]
    fn missing_size_is_malformed() {
        let text = format!("version {POINTER_VERSION_V1}\noid sha256:{OID}\n");
        let m = malformed_of(&text);
        assert_eq!(m.reason, MalformedReason::MissingSize);
        assert_eq!(m.salvaged_oid.as_deref(), Some(OID));
    }

    #[test]
    fn missing_oid_is_malformed() {
        let text = format!("version {POINTER_VERSION_V1}\nsize 12345\n");
        let m = malformed_of(&text);
        assert_eq!(m.reason, MalformedReason::MissingOid);
    }

    #[test]
    fn non_hex_oid_is_malformed() {
        let text = format!(
            "version {POINTER_VERSION_V1}\noid sha256:{}\nsize 1\n",
            "z".repeat(POINTER_OID_HEX_LEN)
        );
        let m = malformed_of(&text);
        assert!(matches!(
            m.reason,
            MalformedReason::InvalidOid(OidProblem::NotLowercaseHex64 { .. })
        ));
    }

    #[test]
    fn uppercase_oid_is_not_silently_lowercased() {
        let text = format!(
            "version {POINTER_VERSION_V1}\noid sha256:{}\nsize 1\n",
            OID.to_uppercase()
        );
        let m = malformed_of(&text);
        assert!(matches!(
            m.reason,
            MalformedReason::InvalidOid(OidProblem::NotLowercaseHex64 { .. })
        ));
    }

    #[test]
    fn foreign_hash_method_and_missing_prefix_are_distinct() {
        let sha512 = format!("version {POINTER_VERSION_V1}\noid sha512:{OID}\nsize 1\n");
        assert!(matches!(
            malformed_of(&sha512).reason,
            MalformedReason::InvalidOid(OidProblem::UnsupportedHashMethod { .. })
        ));
        let bare = format!("version {POINTER_VERSION_V1}\noid {OID}\nsize 1\n");
        assert!(matches!(
            malformed_of(&bare).reason,
            MalformedReason::InvalidOid(OidProblem::MissingHashPrefix { .. })
        ));
    }

    #[test]
    fn negative_and_overflowing_sizes_are_malformed() {
        let negative = format!("version {POINTER_VERSION_V1}\noid sha256:{OID}\nsize -42\n");
        assert!(matches!(
            malformed_of(&negative).reason,
            MalformedReason::InvalidSize(SizeProblem::Negative { .. })
        ));
        let huge = format!(
            "version {POINTER_VERSION_V1}\noid sha256:{OID}\nsize {}\n",
            "9".repeat(40)
        );
        assert!(matches!(
            malformed_of(&huge).reason,
            MalformedReason::InvalidSize(SizeProblem::Overflow { .. })
        ));
        let undecimal = format!("version {POINTER_VERSION_V1}\noid sha256:{OID}\nsize twelve\n");
        assert!(matches!(
            malformed_of(&undecimal).reason,
            MalformedReason::InvalidSize(SizeProblem::NotDecimal { .. })
        ));
    }

    #[test]
    fn zero_size_pointer_is_accepted_as_declared() {
        // "size" only has to be non-negative per the decoder; size 0 with a
        // non-empty body is the transport's problem, not ours — and a pointer
        // written by a broken third-party tool should still read as what it
        // is rather than as raw text.
        let text = format!("version {POINTER_VERSION_V1}\noid sha256:{OID}\nsize 0\n");
        assert_eq!(pointer_of_text(&text).size, 0);
    }

    #[test]
    fn legacy_hawser_version_reads_as_pointer() {
        let text = format!("version https://hawser.github.com/spec/v1\noid sha256:{OID}\nsize 7\n");
        let p = pointer_of_text(&text);
        assert!(!p.is_current_version());
        assert!(p.diagnostics.contains(&Anomaly::LegacyPointerVersion));
        assert!(!p.canonical);
    }

    #[test]
    fn extension_key_is_preserved_and_flagged() {
        let ext_oid = "b".repeat(64);
        let text = format!(
            "version {POINTER_VERSION_V1}\next-0-multipart_sha256 sha256:{ext_oid}\noid sha256:{OID}\nsize 7\n"
        );
        let p = pointer_of_text(&text);
        assert_eq!(p.extensions.len(), 1);
        assert_eq!(p.extensions[0].priority, 0);
        assert_eq!(p.extensions[0].name, "multipart_sha256");
        assert_eq!(p.extensions[0].oid.as_deref(), Some(ext_oid.as_str()));
        assert!(p
            .diagnostics
            .iter()
            .any(|d| matches!(d, Anomaly::ExtensionKeyIgnored { .. })));
    }

    #[test]
    fn duplicate_key_takes_last_and_records_the_anomaly() {
        let text = format!("version {POINTER_VERSION_V1}\noid sha256:{OID}\nsize 1\nsize 2\n");
        let p = pointer_of_text(&text);
        assert_eq!(p.size, 2); // git-lfs map semantics: last write wins
        assert!(p
            .diagnostics
            .iter()
            .any(|d| matches!(d, Anomaly::DuplicateKey { key } if key == "size")));
    }

    #[test]
    fn out_of_order_keys_stay_pointers() {
        let text = format!("version {POINTER_VERSION_V1}\nsize 12345\noid sha256:{OID}\n");
        let p = pointer_of_text(&text);
        assert_eq!(p.size, 12345);
        assert!(p
            .diagnostics
            .iter()
            .any(|d| matches!(d, Anomaly::KeysOutOfOrder { line: 2, .. })));
    }

    #[test]
    fn indented_blank_and_unterminated_variants_stay_pointers() {
        let text = format!("  version {POINTER_VERSION_V1}\n\noid sha256:{OID}\nsize 12345");
        let p = pointer_of_text(&text);
        assert_eq!(p.oid, OID);
        assert!(p
            .diagnostics
            .iter()
            .any(|d| matches!(d, Anomaly::LeadingWhitespace { line: 1 })));
        assert!(p
            .diagnostics
            .iter()
            .any(|d| matches!(d, Anomaly::BlankLine { .. })));
        assert!(p
            .diagnostics
            .iter()
            .any(|d| matches!(d, Anomaly::MissingTrailingNewline)));
    }

    #[test]
    fn empty_blob_is_not_a_pointer() {
        assert_eq!(scan(b""), PointerScan::NotAPointer);
    }

    #[test]
    fn same_oid_different_size_is_its_own_verdict() {
        let old = format!("version {POINTER_VERSION_V1}\noid sha256:{OID}\nsize 100\n");
        let new = format!("version {POINTER_VERSION_V1}\noid sha256:{OID}\nsize 200\n");
        let diff = compare_sides(Side::Bytes(old.as_bytes()), Side::Bytes(new.as_bytes()));
        assert_eq!(
            diff.outcome,
            DiffOutcome::SameOidDifferentSize {
                oid: OID.to_string(),
                old_size: 100,
                new_size: 200,
            }
        );
    }

    #[test]
    fn changed_oid_is_a_real_change() {
        let old = format!("version {POINTER_VERSION_V1}\noid sha256:{OID}\nsize 100\n");
        let other = "b".repeat(64);
        let new = format!("version {POINTER_VERSION_V1}\noid sha256:{other}\nsize 100\n");
        let diff = compare_sides(Side::Bytes(old.as_bytes()), Side::Bytes(new.as_bytes()));
        match diff.outcome {
            DiffOutcome::DifferentObject { old, new } => {
                assert_eq!((old.oid.as_str(), old.size), (OID, 100));
                assert_eq!((new.oid.as_str(), new.size), (other.as_str(), 100));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn pointer_versus_content_is_the_lfs_not_installed_shape() {
        let pointer = canonical();
        let content = b"real pixels that were never cleaned".as_slice();
        let expected = ObjectId {
            oid: OID.to_string(),
            size: 12345,
        };
        let diff = compare_sides(Side::Bytes(pointer.as_bytes()), Side::Bytes(content));
        assert_eq!(
            diff.outcome,
            DiffOutcome::PointerVsContent {
                pointer_side: Which::Old,
                pointer: expected.clone(),
            }
        );
        let flipped = compare_sides(Side::Bytes(content), Side::Bytes(pointer.as_bytes()));
        assert_eq!(
            flipped.outcome,
            DiffOutcome::PointerVsContent {
                pointer_side: Which::New,
                pointer: expected,
            }
        );
    }

    #[test]
    fn added_and_deleted_pointers_are_one_sided() {
        let pointer = canonical();
        let added = compare_sides(Side::Absent, Side::Bytes(pointer.as_bytes()));
        assert_eq!(
            added.outcome,
            DiffOutcome::OneSided {
                presence: Presence::Added,
                present: DiffSideKind::Pointer,
            }
        );
        let removed = compare_sides(Side::Bytes(pointer.as_bytes()), Side::Absent);
        assert_eq!(
            removed.outcome,
            DiffOutcome::OneSided {
                presence: Presence::Removed,
                present: DiffSideKind::Pointer,
            }
        );
        // A both-absent pair is degenerate (the caller should never build it)
        // but must not panic and must not claim LFS:
        assert_eq!(
            compare_sides(Side::Absent, Side::Absent).outcome,
            DiffOutcome::NotLfs
        );
    }

    #[test]
    fn malformed_side_wins_the_pair() {
        let broken = format!("version {POINTER_VERSION_V1}\noid sha256:{OID}\n");
        let good = canonical();
        let diff = compare_sides(Side::Bytes(broken.as_bytes()), Side::Bytes(good.as_bytes()));
        assert_eq!(
            diff.outcome,
            DiffOutcome::Malformed {
                old: DiffSideKind::MalformedPointer,
                new: DiffSideKind::Pointer,
            }
        );
        // The reason travels with the side so the UI can name the breakage.
        assert_eq!(
            diff.old.kind(),
            DiffSideKind::MalformedPointer,
            "malformed detail lost: {:?}",
            diff.old
        );
    }

    #[test]
    fn ordinary_files_report_not_lfs() {
        let diff = compare_sides(
            Side::Bytes(b"fn main() {}\n"),
            Side::Bytes(b"fn main() {}\n//x\n"),
        );
        assert_eq!(diff.outcome, DiffOutcome::NotLfs);
        // The bytes come back untouched for the renderer.
        assert_eq!(
            diff.new,
            DiffSide::Content(b"fn main() {}\n//x\n".as_slice())
        );
    }

    #[test]
    fn side_from_option_distinguishes_absent_from_empty() {
        assert!(matches!(Side::from_option(None), Side::Absent));
        assert!(matches!(
            resolve_side(Side::from_option(Some(b""))),
            DiffSide::Content(_)
        ));
    }
}
