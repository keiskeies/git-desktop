use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Stable identifier of an open repository session. Derived from the absolute
/// repository path, so reopening the same path reuses the same id.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RepoId(String);

impl RepoId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RepoId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Identifier for long-running jobs shown in the task center.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct JobId(u64);

impl JobId {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    pub const fn value(self) -> u64 {
        self.0
    }
}

impl fmt::Display for JobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "job-{}", self.0)
    }
}

/// Longest request-correlation id the shell will write to the log (DESIGN.md 4.12.4
/// 「统一信封 `{ requestId, command }」, 4.12.8 「每条命令一个 span」).
///
/// Sum of three numbers, each from somewhere, none chosen to look tidy:
///
/// * **8** — the longest window label this app can mint. Labels come from
///   `cmdline::{MAIN_WINDOW_LABEL, DETACH_WINDOW_PREFIX, next_label}`, so the
///   longest is `"main-d"` (6) plus the widest index in
///   `cmdline::MAX_EXTRA_WINDOWS` = `app::suspension::MAX_OPEN_REPOS` = 10, i.e. 2
///   digits. That ceiling is itself derived (one webview per window against the
///   §3 idle-RSS budget), which is what makes *this* number a bound rather than a
///   guess. A `cmdline.rs` test pins the two together: every label the shell can
///   build, joined to a maximum counter, must fit here.
/// * **1** — the separator between label and counter.
/// * **16** — the counter is minted in the webview as a JavaScript number, so the
///   last value that is still an integer is `Number.MAX_SAFE_INTEGER` =
///   9_007_199_254_740_991: 16 digits. Not a headroom fudge — beyond 16 digits the
///   counter has already stopped counting, so a 17th digit cannot come from a
///   correct minter and must not be treated as one.
///
/// The domain layer cannot `use` either `app::suspension` or the shell (4.12.2
/// 「依赖方向只允许向内」), so the two upstream values are cited rather than imported
/// and the cross-layer equality is asserted where both are visible.
pub const REQUEST_ID_MAX_BYTES: usize = 8 + 1 + 16;

/// Characters a minted request id is made of: the window-label alphabet (lowercase
/// letters and digits, from `cmdline::MAIN_WINDOW_LABEL` and the two prefixes that
/// extend it) plus `_`, which the label namespaces do not use but which costs nothing
/// to allow and keeps the alphabet a superset of the log-field vocabulary.
fn request_id_char(byte: u8) -> bool {
    matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_')
}

/// Whether `id` could have come out of this app's own minter.
///
/// **This is a trust predicate, not a safety net.** The log writer bounds and
/// sanitizes every field value regardless (`logging::sanitize`), so a hostile value
/// cannot overflow a line or inject a frame even if this returns true. What it
/// protects is the *usefulness* of the field: a request id exists so that a sentence
/// in a support email can be grepped out of a log. If the app recorded whatever a
/// renderer sent, the field would be filled with 511 bytes of junk on exactly the
/// machines where correlation matters, and the promise 「每条命令一个 span」 would be
/// true of the line and false of the field.
///
/// Two rules, both mirroring the minter in `ui/src/api/commands.ts` (`nextRequestId`):
/// the whole id is from [`request_id_char`] and at most [`REQUEST_ID_MAX_BYTES`], and
/// the text after the **last** separator is a non-empty run of digits. The second
/// rule is what rejects free text: a counter cannot contain a dash, so splitting at
/// the last dash is unambiguous and a value that does not split that way was not
/// counted by anyone.
pub fn is_well_formed_request_id(id: &str) -> bool {
    if id.is_empty() || id.len() > REQUEST_ID_MAX_BYTES {
        return false;
    }
    if !id.as_bytes().iter().all(|b| request_id_char(*b)) {
        return false;
    }
    match id.rsplit_once('-') {
        Some((label, counter)) => {
            !label.is_empty() && !counter.is_empty() && counter.bytes().all(|b| b.is_ascii_digit())
        }
        // No separator at all: the minter always joins a label to a counter.
        None => false,
    }
}

pub const OID_LEN: usize = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Oid([u8; OID_LEN]);

impl Oid {
    pub const ZERO: Oid = Oid([0; OID_LEN]);

    pub const fn from_bytes(bytes: [u8; OID_LEN]) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; OID_LEN] {
        &self.0
    }

    pub fn from_slice(bytes: &[u8]) -> Result<Self, OidError> {
        if bytes.len() != OID_LEN {
            return Err(OidError::Length(bytes.len()));
        }
        let mut out = [0u8; OID_LEN];
        out.copy_from_slice(bytes);
        Ok(Self(out))
    }

    pub fn from_hex(hex: &str) -> Result<Self, OidError> {
        let hex = hex.trim();
        if hex.len() != OID_LEN * 2 {
            return Err(OidError::Length(hex.len()));
        }
        let mut out = [0u8; OID_LEN];
        let bytes = hex.as_bytes();
        for (i, slot) in out.iter_mut().enumerate() {
            let hi = decode_nibble(bytes[i * 2])?;
            let lo = decode_nibble(bytes[i * 2 + 1])?;
            *slot = (hi << 4) | lo;
        }
        Ok(Self(out))
    }

    pub fn is_zero(&self) -> bool {
        self.0.iter().all(|b| *b == 0)
    }

    pub fn to_hex(&self) -> String {
        let mut out = String::with_capacity(OID_LEN * 2);
        for byte in self.0 {
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
        out
    }

    /// Short form used in diff headers and log details.
    pub fn short(&self, len: usize) -> String {
        let mut hex = self.to_hex();
        hex.truncate(len.min(hex.len()));
        hex
    }
}

const HEX: &[u8; 16] = b"0123456789abcdef";

fn decode_nibble(byte: u8) -> Result<u8, OidError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        other => Err(OidError::InvalidHex(other as char)),
    }
}

impl fmt::Display for Oid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl FromStr for Oid {
    type Err = OidError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_hex(s)
    }
}

impl Serialize for Oid {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Oid {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let hex = String::deserialize(deserializer)?;
        Self::from_hex(&hex).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum OidError {
    #[error("object id must be 20 bytes, got {0}")]
    Length(usize),
    #[error("invalid hex digit '{0}'")]
    InvalidHex(char),
}

/// Repository-relative path, always slash separated and never starting with a
/// slash, so it can be compared/serialized identically across platforms.
///
/// Two of the three ways to build one validate; the third is documented at its own
/// door. Deserialization is validating too, which is what makes "a `RepoPath` has no
/// NUL" a fact rather than a convention — see [`RepoPath::new`] for what a NUL costs.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct RepoPath(String);

impl RepoPath {
    pub fn new(value: impl Into<String>) -> Result<Self, RepoPathError> {
        let raw = value.into();
        let normalized = raw.replace('\\', "/");
        let trimmed = normalized.trim_matches('/');
        if trimmed.is_empty() {
            return Err(RepoPathError::Empty);
        }
        // Checked before [`RepoPathError::EscapesRoot`] on purpose: that variant carries the
        // offending string, and this one must not, because the string is the reason for the
        // refusal. `eol::build_attr_request` makes the same trade (index, never path) for the
        // same reason.
        if trimmed.as_bytes().contains(&0) {
            return Err(RepoPathError::ContainsNul);
        }
        if trimmed.split('/').any(|c| c == "..") {
            return Err(RepoPathError::EscapesRoot(trimmed.to_string()));
        }
        Ok(Self(trimmed.to_string()))
    }

    /// Kept for adapter use where the path comes from git and was validated by
    /// the engine; still normalizes separators.
    ///
    /// Infallible because its input structurally cannot hold what [`RepoPath::new`]
    /// refuses. Its 22 production callers fall into three groups, and each group has its
    /// own reason:
    ///
    /// * a field read *between* NUL delimiters (`-z`, `--pathspec-file-nul`) or a name
    ///   taken from a tree object, where the name is itself NUL-terminated — a field
    ///   containing a NUL cannot be extracted from such a stream, it would be two fields;
    /// * a file name as git reports it (`ls-files`, a diff entry's side, a stash path),
    ///   and no filesystem this app supports can hold NUL in a name — on POSIX it is the
    ///   string terminator, on Windows an illegal character. The status lane's lossy
    ///   decoder (`status_path_from_bytes`, D2) is here too: when the index holds a
    ///   non-UTF-8 path, it hands this door the already-replaced U+FFFD text instead of
    ///   the raw bytes, and the name still came from an index entry, which cannot hold NUL. The one caller in
    ///   `domain::checkout`'s occupancy rule sits here by derivation rather than origin:
    ///   it rebuilds a path's strict ancestors from the components of a `Change::path`,
    ///   and a chain joined with `/` from the components of a NUL-free name cannot
    ///   reintroduce a byte its source never held (the same derivation the stash
    ///   ancestor probes above already lean on);
    /// * a path that already went through [`Self::new`] on the way in. The two call sites
    ///   in the conflict-scan lane and the one in `domain::logwalk`'s path filter are
    ///   user input, and each validates it first precisely because the refusal belongs at
    ///   the boundary (`invalid_path` for the user, `Rejected` for the filter).
    ///
    /// A door here that returns `Result` would be a door with no key: every one of those
    /// call sites would be writing `_ => unreachable!()` to handle a branch none of them
    /// can reach.
    pub fn from_git_output(value: impl Into<String>) -> Self {
        let normalized = value.into().replace('\\', "/");
        Self(normalized.trim_matches('/').to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn file_name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or(&self.0)
    }

    pub fn parent(&self) -> Option<RepoPath> {
        self.0
            .rsplit_once('/')
            .map(|(parent, _)| RepoPath(parent.to_string()))
    }

    pub fn components(&self) -> std::str::Split<'_, char> {
        self.0.split('/')
    }

    pub fn starts_with_path(&self, prefix: &RepoPath) -> bool {
        self.0 == prefix.0
            || (self.0.len() > prefix.0.len()
                && self.0.starts_with(&prefix.0)
                && self.0.as_bytes()[prefix.0.len()] == b'/')
    }

    pub fn display(&self) -> &str {
        &self.0
    }
}

/// Reads a path back from the wire or from the snapshot cache through the same door the
/// UI goes through.
///
/// The cache is the reason this is not derived. `app::snapshot_cache` restores a whole
/// `Snapshot` — and `Change::path` is a `RepoPath` — with `from_slice(..).ok()`, so a
/// derived implementation would accept whatever bytes were on disk and the `ok()` would
/// turn a malformed entry into a live session whose rows carry a path that cannot be
/// framed for a pathspec. Failing here discards the entry, which is exactly what the
/// cache already does for a stale `schema_version`.
impl<'de> Deserialize<'de> for RepoPath {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::new(text).map_err(serde::de::Error::custom)
    }
}

impl fmt::Display for RepoPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RepoPathError {
    #[error("repository path is empty")]
    Empty,
    /// Carries no string: see the check order in [`RepoPath::new`].
    #[error("repository path contains a NUL byte")]
    ContainsNul,
    #[error("path escapes repository root: {0}")]
    EscapesRoot(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oid_hex_roundtrip() {
        let hex = "0123456789abcdef0123456789abcdef01234567";
        let oid = Oid::from_hex(hex).unwrap();
        assert_eq!(oid.to_hex(), hex);
        assert_eq!(oid.short(7), "0123456");
        assert!(!oid.is_zero());
        assert!(Oid::ZERO.is_zero());
    }

    #[test]
    fn oid_rejects_bad_hex() {
        assert!(Oid::from_hex("zz").is_err());
        assert_eq!(
            Oid::from_hex("0123456789abcdef0123456789abcdef0123456g").unwrap_err(),
            OidError::InvalidHex('g')
        );
    }

    #[test]
    fn repo_path_normalizes_and_guards() {
        assert_eq!(
            RepoPath::new("src\\main.rs").unwrap().as_str(),
            "src/main.rs"
        );
        assert_eq!(RepoPath::new("/a/b/").unwrap().as_str(), "a/b");
        assert!(RepoPath::new("../etc/passwd").is_err());
        assert!(RepoPath::new("").is_err());
        let path = RepoPath::new("a/b/c.txt").unwrap();
        assert_eq!(path.file_name(), "c.txt");
        assert_eq!(path.parent().unwrap().as_str(), "a/b");
        assert!(path.starts_with_path(&RepoPath::new("a").unwrap()));
        assert!(!RepoPath::new("ab/c")
            .unwrap()
            .starts_with_path(&RepoPath::new("a").unwrap()));
    }

    /// The count in [`RepoPath::from_git_output`]'s proof must stay a measurement.
    ///
    /// That doc comment argues the door may stay infallible by classifying every
    /// production caller, so a caller added without being classified makes the proof
    /// false while still compiling. This counts them the way the proof means it —
    /// real call sites, so doc-comment references and the `#[cfg(test)]` blocks that
    /// hand the door hand-written strings are excluded — and fails so the next author
    /// has to decide which of the three groups their call belongs to. The same
    /// ledger-over-source pattern `src-tauri/src/blocking.rs` uses for lane choice.
    ///
    /// Two rules carry the whole weight of the number, and each one is a trap this
    /// counter fell into before it measured anything:
    ///
    /// * **the test boundary is the first *unindented* `#[cfg(test)]`.** In this repo
    ///   `mod tests` always starts at column 0, while an indented one decorates a single
    ///   test-only *method* inside a live `impl` (three exist: `clone_plan_for` twice in
    ///   `adapters/cli.rs`, `record_graph_walk_for_test` in `app/session.rs`). A flag that
    ///   latches on either voids the rest of the file — which is how this test reported
    ///   10 of 20 callers while `cli.rs` alone holds seven.
    /// * **the pattern is the bare name, not `from_git_output(`.** A higher-order use —
    ///   `.map(RepoPath::from_git_output)` in `adapters/cli.rs` and `domain/logwalk.rs` —
    ///   passes the door as a value and never spells a paren, so the call is real and the
    ///   suffixed pattern skipped it. The name is matched with identifier boundaries so a
    ///   longer identifier (this test's own name) cannot join the tally.
    #[test]
    fn from_git_output_production_callers_are_the_counted_twenty_two() {
        const PRODUCTION_CALLERS: usize = 22;
        const NAME: &str = "from_git_output";
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut found: Vec<String> = Vec::new();
        for dir in [manifest.join("src"), manifest.join("../src-tauri/src")] {
            let mut stack = vec![dir];
            while let Some(current) = stack.pop() {
                let Ok(entries) = std::fs::read_dir(&current) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        stack.push(path);
                        continue;
                    }
                    if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                        continue;
                    }
                    let text = std::fs::read_to_string(&path).unwrap();
                    // `mod tests` starts the file's test region; nothing after it is a
                    // production caller, and nothing before it is excluded by an
                    // attribute that only decorates one method.
                    let tests_start = text
                        .lines()
                        .position(|line| line == "#[cfg(test)]")
                        .unwrap_or(usize::MAX);
                    for (index, raw) in text.lines().enumerate() {
                        if index >= tests_start || raw.trim_start().starts_with("//") {
                            continue;
                        }
                        if !mentions(raw, NAME) || raw.contains("fn from_git_output") {
                            continue;
                        }
                        found.push(format!(
                            "{}:{}",
                            path.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
                            index + 1
                        ));
                    }
                }
            }
        }
        found.sort();
        assert_eq!(
            found.len(),
            PRODUCTION_CALLERS,
            "RepoPath::from_git_output gained or lost a production caller; classify it in the \
             doc comment before changing this number. Found: {}",
            found.join(", ")
        );
    }

    /// True when `name` appears in `haystack` as a whole identifier.
    ///
    /// Standing in for a word-boundary regex, which `core/src/domain` may not import
    /// (4.2: the domain layer is std-only): the neighbours that disqualify a match are
    /// exactly the characters that would make it part of a longer identifier, `_`
    /// included.
    fn mentions(haystack: &str, name: &str) -> bool {
        let bytes = haystack.as_bytes();
        let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        haystack.match_indices(name).any(|(at, _)| {
            let before_ok = at == 0 || !ident(bytes[at - 1]);
            let after = at + name.len();
            let after_ok = after == bytes.len() || !ident(bytes[after]);
            before_ok && after_ok
        })
    }

    /// The shapes the webview minter produces, and the near-misses that must not be
    /// accepted as "close enough".
    ///
    /// Each rejection below is a different way a field can stop being useful: an
    /// empty label (`-1`) is a log line whose id cannot be traced back to a window;
    /// a non-digit counter (`main-a`) is free text wearing an id's clothes; a value
    /// with no separator (`main`) is a window label that someone forgot to count;
    /// and the over-length case is the one the *bound* exists for, so it is tested
    /// against `REQUEST_ID_MAX_BYTES` rather than a literal that would age.
    #[test]
    fn request_id_accepts_the_minter_shape_only() {
        assert!(is_well_formed_request_id("main-1"));
        assert!(is_well_formed_request_id("main-12-3"));
        assert!(is_well_formed_request_id("main-d10-9007199254740991"));
        assert!(!is_well_formed_request_id(""));
        assert!(!is_well_formed_request_id("main"));
        assert!(!is_well_formed_request_id("-1"));
        assert!(!is_well_formed_request_id("main-"));
        assert!(!is_well_formed_request_id("main-1-"));
        assert!(!is_well_formed_request_id("main-a"));
        assert!(!is_well_formed_request_id("main 1"));
        assert!(!is_well_formed_request_id("main-1 "));
        assert!(!is_well_formed_request_id("main-1\ninfo x=1"));
        assert!(!is_well_formed_request_id("主-1"));
        let max = format!("main-d10-{}", "9".repeat(16));
        assert_eq!(max.len(), REQUEST_ID_MAX_BYTES);
        assert!(is_well_formed_request_id(&max));
        assert!(!is_well_formed_request_id(&format!("{max}9")));
    }

    /// The bound must stay the arithmetic it claims to be, or it becomes a magic
    /// number that merely happens to be large enough.
    #[test]
    fn request_id_bound_is_the_documented_sum() {
        const LABEL_MAX: usize = 8;
        const SEPARATOR: usize = 1;
        const COUNTER_MAX: usize = 16;
        assert_eq!(REQUEST_ID_MAX_BYTES, LABEL_MAX + SEPARATOR + COUNTER_MAX);
        // 16 digits is `Number.MAX_SAFE_INTEGER`, the widest counter a JS number
        // still increments exactly.
        assert_eq!(9_007_199_254_740_991u64.to_string().len(), COUNTER_MAX);
        assert!(9_007_199_254_740_992u64.to_string().len() <= COUNTER_MAX);
    }
}
