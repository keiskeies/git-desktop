//! SSH host-key review lane (DESIGN.md 2.10.4 「Host key verification failed → 指纹
//! 对话框」, the 2.10.4 error table row 「SSH host key / 接受并写入 known_hosts / 取消」,
//! and 2.11 「复用系统 OpenSSH 与 ~/.ssh/config」).
//!
//! Everything in this module is pure: URL → endpoint parsing, known_hosts pattern
//! spelling, `ssh-keygen -l` listing parsing, key-preference order and line
//! validation. No process spawn lives here — the adapter that spawns
//! `ssh-keyscan`/`ssh-keygen` is [`crate::adapters::cli`] (the ssh tool
//! resolution mirrors the git-executable policy of that file).
//!
//! Every format constant below carries the measurement it came from. All
//! measurements ran on this machine (git 2.56.0.windows.2 bundling
//! OpenSSH_10.5p1) in isolated temporary HOME/USERPROFILE directories; the raw
//! transcripts live in `.tmp/hostkey/probe.log` and `.tmp/hostkey/raw/` and are
//! cited as `S<n>`. Behaviour that could not be measured here (no listenable
//! sshd on the box) is marked as such instead of asserted.

use serde::{Deserialize, Serialize};

/// Port ssh itself connects to when a remote names none.
///
/// Basis: `ssh -G <any-host>` reports `port 22` (measured S22/S26), and
/// accept-new recorded the bare host pattern for a port-22 connection
/// (measured S5: the appended line is `github.com ssh-ed25519 AAAA…`, no
/// brackets, no port).
pub const SSH_DEFAULT_PORT: u16 = 22;

/// Connect timeout handed to `ssh-keyscan -T`, in seconds.
///
/// Basis: the probe harness ran every keyscan with `-T 3`–`-T 10` (S1, S9);
/// the value is an ordinary network patience bound, not an OpenSSH constant.
/// Five seconds sits inside every probed range and matches the sync lane's
/// feel (a refused port answers instantly, S9b; only DNS loss uses it up).
pub const KEYSCAN_TIMEOUT_SECS: &str = "5";

/// Key types requested from `ssh-keyscan -t`, in the order the client itself
/// prefers them.
///
/// Basis: `ssh -G` prints the negotiated `hostkeyalgorithms` preference; the
/// first three non-certificate entries measured on this machine are
/// `ssh-ed25519`, `ecdsa-sha2-nistp256`, `rsa-sha2-256` (measured S10b).
/// Requesting exactly those three keeps one probe cheap and guarantees the
/// displayed set matches what a real connection will accept. (The older
/// `rsa-sha2-512` sits between the two RSA variants in the measured list and
/// is a *signature* variant of the same `ssh-rsa` wire key `keyscan` offers;
/// requesting `rsa` covers it — S1 asked `-t ed25519,rsa,ecdsa` and received
/// `ssh-rsa`.)
pub const PREFERRED_KEY_TYPES: &str = "ed25519,ecdsa,rsa";

/// Algorithm preference used to pick the *one* key the dialog shows as primary
/// and the accept path writes — the client order measured in the `ssh -G`
/// `hostkeyalgorithms` line (S10b): `ssh-ed25519` first, then the ECDSA
/// family, then RSA.
///
/// The write scope matches OpenSSH's own behaviour measured here: accept-new
/// recorded exactly one line — the ed25519 key that the negotiation actually
/// used (S5) — not every key `keyscan` happened to see. Accepting the primary
/// key replicates that; if the server later negotiates a different type the
/// user is prompted again, which is the safe direction.
pub const PRIMARY_ALGORITHM_ORDER: &[&str] = &[
    "ssh-ed25519",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
    "ssh-rsa",
];

/// The parse result of a remote URL for the host-key lane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SshRemoteParse {
    /// The remote cannot reach the ssh lane: http(s)://, git://, plain or
    /// Windows drive-letter paths. The dialog is never opened for these.
    NotSsh,
    /// An ssh remote whose host we could not resolve ourselves (see
    /// [`SshEndpoint::possibly_alias`] for the alias rule and its limits).
    Endpoint(SshEndpoint),
}

/// One ssh endpoint extracted from a remote URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshEndpoint {
    /// `user` from `ssh://user@host` or `user@host:path`; `None` when the URL
    /// omits it (ssh then falls back to the local username — we never guess it).
    pub user: Option<String>,
    /// Literal host token from the URL, lower-cased nothing: ssh matches hosts
    /// case-sensitively against known_hosts, so we pass the token through.
    pub host: String,
    pub port: u16,
    /// `true` when the host token has no dot and no colon (and is not
    /// `localhost`), i.e. it *could* be a `~/.ssh/config` `Host` alias.
    ///
    /// We deliberately do **not** resolve aliases in-process: the only tool
    /// that knows the user's config semantics is the user's ssh, and DESIGN.md
    /// 2.11 「复用系统 OpenSSH 与 ~/.ssh/config」 delegates exactly that. Measured
    /// why a home-grown answer is impossible to fake: with a config alias in
    /// play, `ssh -G hkalias` resolved `HostName`/`Port` only when the config
    /// was auto-discovered from a *properly honoured* HOME (measured g1: HOME
    /// honoured → `hostname alias-target.example.invalid`, `port 2200`;
    /// S27: HOME ignored → the alias name itself as hostname). A wrong guess
    /// here would probe and record the wrong host, so the dialog shows the
    /// alias verbatim and `probe_host_key` fails with the alias hint if DNS
    /// cannot resolve it either.
    pub possibly_alias: bool,
}

impl SshEndpoint {
    /// The pattern `ssh` matches (and `ssh-keygen -F`/`-R` take) for this
    /// endpoint.
    ///
    /// Measured on this machine:
    /// - bare host for the default port — accept-new wrote
    ///   `github.com ssh-ed25519 …` with no brackets/port (S5), and
    ///   `ssh-keygen -F '[::1]'` finds an IPv6 line written in brackets while
    ///   `-F '[::1]:22'` misses it (S38): brackets, no `:port` for port 22.
    /// - `[host]:port` for every non-default port — `ssh-keygen -F`/`-R` with
    ///   `[github.com]:2222` hit and removed exactly that line (S8a/S8c). The
    ///   brackets are part of the port form itself, not of the IPv6 rule, so
    ///   a plain hostname on a non-default port is bracketed too; there is
    ///   only one non-default-port shape to emit.
    pub fn known_hosts_pattern(&self) -> String {
        let bracketed = needs_brackets(&self.host);
        if self.port == SSH_DEFAULT_PORT {
            if bracketed {
                format!("[{}]", self.host)
            } else {
                self.host.clone()
            }
        } else {
            format!("[{}]:{}", self.host, self.port)
        }
    }

    /// The host token `ssh-keyscan` is given as its positional argument.
    ///
    /// IPv6 addresses are passed bracketed. Measured limit: this box had no
    /// listening sshd, so bracketed and unbracketed `::1` both exited 1
    /// (S39) — that only proves keyscan *accepts both spellings without a
    /// usage error*; successful bracketed fetch was not measurable here.
    /// For plain hostnames and port-tagged names the token is passed through
    /// unchanged (S1 ran `ssh-keyscan -p 22 … github.com`, rc 0).
    pub fn keyscan_argument(&self) -> String {
        if needs_brackets(&self.host) {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        }
    }

    /// One-line label for the dialog: `host` or `host:port` (never a URL —
    /// the URL may carry a token, 4.10).
    pub fn display_target(&self) -> String {
        if self.port == SSH_DEFAULT_PORT {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

/// `true` for IPv6 literals, which known_hosts wraps in brackets (measured
/// S38: a `[::1]` line is only found by the bracketed `-F` pattern).
fn needs_brackets(host: &str) -> bool {
    host.contains(':')
}

/// Parse a `git remote` URL into an ssh endpoint (or [`SshRemoteParse::NotSsh`]).
///
/// The shapes accepted mirror what the sync lane can actually spawn ssh for:
///
/// - scp-style `[user@]host:path` (the classic `git@github.com:org/repo.git`).
/// - `ssh://[user@]host[:port][/path]`, with bracketed IPv6 hosts
///   (`ssh://[::1]:2222/x`) per the same bracket convention known_hosts uses.
///
/// Rejections: `ssh://` is the only accepted scheme (an `scp://`-style or
/// `http(s)://`/`git://`/`file://` URL never spawns ssh); a Windows drive
/// letter in front of the colon (`C:\repo`, `d:/x`) is a path, not a host —
/// the same disambiguation git itself applies to scp-style arguments; a bare
/// token without a colon (`origin`, `/srv/repo`, `~/repo`) is not an scp
/// form; and a userinfo host must look like a host, not a path segment.
pub fn parse_ssh_remote(url: &str) -> SshRemoteParse {
    let url = url.trim();
    if url.is_empty() {
        return SshRemoteParse::NotSsh;
    }
    if let Some(rest) = url.strip_prefix("ssh://") {
        return match parse_ssh_url_authority(rest) {
            Some(endpoint) => SshRemoteParse::Endpoint(endpoint),
            None => SshRemoteParse::NotSsh,
        };
    }
    if url.contains("://") {
        // Any other scheme (https/git/file/…) goes over smart-http or local
        // transport; the host-key dialog has nothing to verify.
        return SshRemoteParse::NotSsh;
    }
    // scp-style: the host part ends at the first colon. Reject before that:
    // backslashes (Windows path spelling), a one-letter drive prefix, or a
    // path-looking start (`./x`, `../x`, `/x`, `~`).
    let (before_colon, path_part) = match url.split_once(':') {
        Some(pair) => pair,
        None => return SshRemoteParse::NotSsh,
    };
    if path_part.is_empty() || before_colon.is_empty() {
        return SshRemoteParse::NotSsh;
    }
    if before_colon.contains('/') || before_colon.contains('\\') || url.starts_with('~') {
        return SshRemoteParse::NotSsh;
    }
    let (user, host) = match before_colon.rsplit_once('@') {
        Some((user, host)) => (Some(user.to_string()), host),
        None => (None, before_colon),
    };
    if host.is_empty() {
        return SshRemoteParse::NotSsh;
    }
    // Windows drive-letter guard: `C:`, `d:` — a single ASCII letter is never
    // a hostname people type, and git resolves both spellings as paths.
    if host.len() == 1 && host.as_bytes()[0].is_ascii_alphabetic() {
        return SshRemoteParse::NotSsh;
    }
    // scp-style hosts cannot carry a port; brackets cannot appear either.
    if host.contains('[') || host.contains(']') {
        return SshRemoteParse::NotSsh;
    }
    SshRemoteParse::Endpoint(make_endpoint(user, host, SSH_DEFAULT_PORT))
}

/// Authority half of an `ssh://` URL (`[user@]host[:port][/path]`).
fn parse_ssh_url_authority(rest: &str) -> Option<SshEndpoint> {
    if rest.is_empty() {
        return None;
    }
    // Authority ends at the first `/` after the host (or `?`/`#`, the forms
    // git's own remote parsing also cuts at).
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let (user, hostport) = match authority.rsplit_once('@') {
        Some((user, hostport)) => (Some(user.to_string()), hostport),
        None => (None, authority),
    };
    if hostport.is_empty() {
        return None;
    }
    let (host, port) = if let Some(stripped) = hostport.strip_prefix('[') {
        // Bracketed IPv6: `[::1]` or `[::1]:2222`.
        let (inner, tail) = stripped.split_once(']')?;
        if inner.is_empty() || !inner.contains(':') {
            // We only bracket what *needs* brackets; a bracketed plain name
            // is git-URL syntax noise we refuse rather than guess about.
            return None;
        }
        let port = match tail {
            "" => SSH_DEFAULT_PORT,
            tail => tail.strip_prefix(':')?.parse::<u16>().ok()?,
        };
        (inner.to_string(), port)
    } else {
        match hostport.rsplit_once(':') {
            Some((host, port_text)) if !host.is_empty() => {
                let port = port_text.parse::<u16>().ok()?;
                if port == 0 {
                    return None;
                }
                (host.to_string(), port)
            }
            _ => (hostport.to_string(), SSH_DEFAULT_PORT),
        }
    };
    if host.is_empty() || host.contains('@') {
        return None;
    }
    Some(make_endpoint(user, &host, port))
}

fn make_endpoint(user: Option<String>, host: &str, port: u16) -> SshEndpoint {
    SshEndpoint {
        user,
        host: host.to_string(),
        port,
        // Alias heuristic, documented on [`SshEndpoint::possibly_alias`]:
        // dotted names (`github.com`, `db.lan`) and IPv6 literals resolve on
        // their own; a bare label could equally be a config alias.
        possibly_alias: !host.contains('.') && !host.contains(':') && host != "localhost",
    }
}

/// One host key: the wire type, its size and both fingerprint spellings the
/// dialog shows, plus the exact known_hosts line accepting it would append.
///
/// Field shapes measured with `ssh-keygen -l` against this machine's fixtures:
/// - listing: `256 SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU github.com (ED25519)`
///   and `-E md5`: `256 MD5:65:96:2d:fc:e8:d5:a9:11:64:0c:0f:ea:00:6e:5b:bd github.com (ED25519)` (S2/S36).
/// - The `SHA256:`/`MD5:` prefixes are part of the printed form, so they are
///   kept inside the stored string — the dialog shows exactly what ssh would
///   print, and the user comparing against published docs compares like for
///   like (the changed-key banner ssh itself prints uses the same
///   `SHA256:<base64>` line, S4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct OfferedKeyDto {
    /// Wire algorithm name as it appears in known_hosts (`ssh-ed25519`,
    /// `ssh-rsa`, `ecdsa-sha2-nistp256`, …).
    pub key_type: String,
    pub bits: u32,
    /// `ssh-keygen -l` display form, `SHA256:` prefix included.
    pub sha256: String,
    /// `ssh-keygen -E md5 -l` display form, `MD5:` prefix included.
    pub md5: String,
    /// `"<pattern> <key-type> <base64>"` — the byte shape accept-new appends
    /// (S5 showed the appended line is exactly this form plus `\n`).
    pub known_hosts_line: String,
}

/// Whether this review is a first meeting or a replaced identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum HostKeyStateDto {
    /// Nothing is recorded for the pattern — the S3a refusal shape.
    FirstContact,
    /// A *different* key is recorded — the S4 `REMOTE HOST IDENTIFICATION HAS
    /// CHANGED` shape. The dialog must render this as the stronger warning:
    /// it is the classic man-in-the-middle signal.
    Changed,
}

/// The whole probe result the fingerprint dialog is built from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HostKeyProbeDto {
    /// known_hosts pattern looked up (documented spelling rules on
    /// [`SshEndpoint::known_hosts_pattern`]).
    pub pattern: String,
    /// `host` / `host:port` label, never a URL (4.10).
    pub target: String,
    /// The remote name the failed operation named, when it named one; the
    /// dialog quotes it so the user sees *which* repository asked (DESIGN.md
    /// 2.10.4 — the dialog names host *and* exact remote).
    pub remote: Option<String>,
    /// Host token exactly as the remote URL spells it, alias or not.
    pub host: String,
    pub port: u16,
    /// `true` when [`SshEndpoint::possibly_alias`] flagged the host — the
    /// dialog then states that a `~/.ssh/config` alias cannot be resolved by
    /// us and the fingerprint shown belongs to whatever `host` resolved to.
    pub possibly_alias: bool,
    pub state: HostKeyStateDto,
    /// Keys the server presented, `ssh`-preference order first
    /// ([`PRIMARY_ALGORITHM_ORDER`]).
    pub offered: Vec<OfferedKeyDto>,
    /// Recorded keys for the pattern that the offered set does not contain —
    /// the S4 `Offending … key` half, shown so the comparison is on screen.
    pub recorded_conflicts: Vec<OfferedKeyDto>,
}

/// `Some((bits, hash_with_prefix, host_comment, display_algo))` for one
/// `ssh-keygen -l` listing line.
///
/// Accepted shape (measured S2/S36, every fixture line on this box):
/// `<bits> SHA256:<b64> <comment…> (ALGO)` and the same with `MD5:` and
/// colon-hex. Anything else — including the `(stdin) is not a public key
/// file.` error text keygen prints on stdout for malformed input (measured
/// rc 255) — yields `None`; a `None` where the adapter expected a key is a
/// probe failure, never a silent empty fingerprint.
pub fn parse_keygen_listing(line: &str) -> Option<(u32, String, String, String)> {
    let line = line.trim_end();
    let open = line.rfind('(')?;
    let close = line.len().checked_sub(1)?;
    if !line.ends_with(')') || open >= close {
        return None;
    }
    let algo = line[open + 1..close].to_string();
    if algo.is_empty() || algo.contains(char::is_whitespace) {
        return None;
    }
    let head = line[..open].trim_end();
    let mut fields = head.split_whitespace();
    let bits: u32 = fields.next()?.parse().ok()?;
    let hash = fields.next()?;
    let hash_prefix_ok =
        hash.strip_prefix("SHA256:").is_some() || hash.strip_prefix("MD5:").is_some();
    if !hash_prefix_ok {
        return None;
    }
    let comment = fields.collect::<Vec<_>>().join(" ");
    Some((bits, hash.to_string(), comment, algo))
}

/// The display name `ssh-keygen -l` prints for a wire algorithm.
///
/// Basis: the parenthesised tails measured for the three wire types
/// (`(ED25519)`, `(RSA)`, `(ECDSA)`, S2/S36). Unknown types fall back to the
/// wire name upper-cased — never to a wrong *known* label.
pub fn display_algorithm(key_type: &str) -> String {
    match key_type {
        "ssh-ed25519" => "ED25519".to_string(),
        "ssh-rsa" | "rsa-sha2-256" | "rsa-sha2-512" => "RSA".to_string(),
        "ecdsa-sha2-nistp256" | "ecdsa-sha2-nistp384" | "ecdsa-sha2-nistp521" => {
            "ECDSA".to_string()
        }
        other => other.to_ascii_uppercase(),
    }
}

/// Index of the key the dialog presents as primary and accept writes, in
/// [`PRIMARY_ALGORITHM_ORDER`] preference order; `None` only for an empty set.
pub fn select_primary(keys: &[OfferedKeyDto]) -> Option<usize> {
    for wanted in PRIMARY_ALGORITHM_ORDER {
        if let Some(index) = keys.iter().position(|key| key.key_type == *wanted) {
            return Some(index);
        }
    }
    keys.first().map(|_| 0)
}

/// `true` for a line `ssh-keyscan` prefixes as chatter rather than a key.
///
/// Measured S1: keyscan interleaves `# github.com:22 SSH-2.0-91c8027f`
/// comment lines with the key lines; every key line is comment-free, so
/// discarding `#`-prefixed lines is the whole filter.
pub fn is_keyscan_comment(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

/// Validate a candidate known_hosts key line before it is appended anywhere.
///
/// Shape required: `<pattern> <key-type> <base64>` — exactly three
/// whitespace-separated fields, a known-family key type (`ssh-`/`ecdsa-`/
/// `sk-` prefix), and a base64 body over the alphabet `A–Z a–z 0–9 + / =`
/// (the alphabets the measured b64 payloads of S1/S36 use). This is a guard
/// against caller mistakes and truncated captures; the authoritative parser
/// remains `ssh-keygen -l`, which the adapter runs on the same line before
/// accepting (measured: it rejects malformed key material with
/// `(stdin) is not a public key file.`, rc 255).
pub fn validate_known_hosts_line(line: &str) -> Result<(), &'static str> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.is_empty() || line.lines().count() != 1 || line.starts_with('#') {
        return Err("hostkey.line_shape");
    }
    let fields: Vec<&str> = line.split_whitespace().collect();
    if fields.len() != 3 {
        return Err("hostkey.line_fields");
    }
    if fields[0].is_empty() || fields[1].contains(':') {
        return Err("hostkey.line_pattern");
    }
    let type_ok = ["ssh-", "ecdsa-", "sk-"]
        .iter()
        .any(|p| fields[1].starts_with(p));
    if !type_ok {
        return Err("hostkey.line_type");
    }
    let body_ok = !fields[2].is_empty()
        && fields[2]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '=');
    if !body_ok {
        return Err("hostkey.line_body");
    }
    if line
        .chars()
        .any(|c| matches!(c, '\u{0}'..='\u{1F}' | '\u{7F}'))
    {
        return Err("hostkey.line_control");
    }
    Ok(())
}

/// Pattern part of a validated known_hosts line (its first field).
pub fn pattern_of_line(line: &str) -> Option<&str> {
    line.trim_end_matches(['\r', '\n'])
        .split_whitespace()
        .next()
        .filter(|field| !field.is_empty() && !field.starts_with('#'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_scp_style_remote() {
        // The exact fixture class the sync lane sees every day.
        let parse = parse_ssh_remote("git@github.com:org/repo.git");
        let SshRemoteParse::Endpoint(endpoint) = parse else {
            panic!("expected endpoint, got {parse:?}");
        };
        assert_eq!(endpoint.user.as_deref(), Some("git"));
        assert_eq!(endpoint.host, "github.com");
        assert_eq!(endpoint.port, 22);
        assert!(!endpoint.possibly_alias);
        assert_eq!(endpoint.known_hosts_pattern(), "github.com");
    }

    #[test]
    fn parses_ssh_url_forms_including_ipv6() {
        let SshRemoteParse::Endpoint(e) =
            parse_ssh_remote("ssh://git@code.example.org:2222/team/app.git")
        else {
            panic!("ssh:// with port must parse");
        };
        assert_eq!(
            (e.host.as_str(), e.port, e.user.as_deref()),
            ("code.example.org", 2222, Some("git"))
        );
        assert_eq!(e.known_hosts_pattern(), "[code.example.org]:2222");

        let SshRemoteParse::Endpoint(e) = parse_ssh_remote("ssh://[::1]/srv/repo.git") else {
            panic!("bracketed IPv6 must parse");
        };
        assert_eq!((e.host.as_str(), e.port), ("::1", 22));
        assert_eq!(e.known_hosts_pattern(), "[::1]");

        let SshRemoteParse::Endpoint(e) = parse_ssh_remote("ssh://[fe80::1]:2222/x") else {
            panic!("bracketed IPv6 with port must parse");
        };
        assert_eq!(e.known_hosts_pattern(), "[fe80::1]:2222");
    }

    #[test]
    fn rejects_non_ssh_and_windows_paths() {
        for url in [
            "https://github.com/org/repo.git",
            "http://github.com/org/repo",
            "git://github.com/org/repo",
            "file:///srv/repo",
            "/srv/repo",
            "C:\\work\\repo",
            "D:/work/repo",
            "C:/work/repo",
            "~/repos/thing",
            "./thing",
            "origin",
        ] {
            assert_eq!(parse_ssh_remote(url), SshRemoteParse::NotSsh, "{url}");
        }
        assert_eq!(parse_ssh_remote(""), SshRemoteParse::NotSsh);
    }

    #[test]
    fn flags_possible_aliases_but_never_resolves() {
        let SshRemoteParse::Endpoint(endpoint) = parse_ssh_remote("hkalias:org/repo.git") else {
            panic!("bare-label scp form is still an ssh endpoint");
        };
        assert!(endpoint.possibly_alias);
        assert_eq!(endpoint.host, "hkalias");
    }

    #[test]
    fn parses_measured_keygen_listings() {
        // Verbatim from the probe transcripts (fixture keys, S2/S36).
        let line = "256 SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU github.com (ED25519)";
        let (bits, hash, comment, algo) = parse_keygen_listing(line).unwrap();
        assert_eq!(bits, 256);
        assert_eq!(hash, "SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU");
        assert_eq!(comment, "github.com");
        assert_eq!(algo, "ED25519");

        let md5 = "256 MD5:65:96:2d:fc:e8:d5:a9:11:64:0c:0f:ea:00:6e:5b:bd github.com (ED25519)";
        let (bits, hash, _, _) = parse_keygen_listing(md5).unwrap();
        assert_eq!(bits, 256);
        assert!(hash.starts_with("MD5:65:96:2d:"));

        let rsa = "3072 SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s github.com (RSA)";
        let (bits, _, _, algo) = parse_keygen_listing(rsa).unwrap();
        assert_eq!((bits, algo.as_str()), (3072, "RSA"));

        // The measured rejection text of `keygen -l` on malformed input.
        assert!(parse_keygen_listing("(stdin) is not a public key file.").is_none());
        assert!(parse_keygen_listing("not a listing").is_none());
    }

    #[test]
    fn primary_follows_measured_preference_order() {
        // S1 arrival order is ecdsa, rsa, ed25519; ssh's own preference makes
        // ed25519 primary despite the arrival order.
        let keys = ["ecdsa-sha2-nistp256", "ssh-rsa", "ssh-ed25519"]
            .iter()
            .map(|key_type| OfferedKeyDto {
                key_type: (*key_type).to_string(),
                bits: 256,
                sha256: "SHA256:x".into(),
                md5: "MD5:x".into(),
                known_hosts_line: format!("host {key_type} AAAA"),
            })
            .collect::<Vec<_>>();
        assert_eq!(select_primary(&keys), Some(2));
        let only_rsa = vec![keys[1].clone()];
        assert_eq!(select_primary(&only_rsa), Some(0));
        assert_eq!(select_primary(&[]), None);
    }

    #[test]
    fn validates_known_hosts_line_shape() {
        let good = "github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";
        assert_eq!(validate_known_hosts_line(good), Ok(()));
        assert_eq!(pattern_of_line(good), Some("github.com"));
        let bracketed = "[github.com]:2222 ssh-rsa AAAAB3NzaC1yc2E=";
        assert_eq!(validate_known_hosts_line(bracketed), Ok(()));
        assert_eq!(pattern_of_line(bracketed), Some("[github.com]:2222"));
        // Two fields / four fields / bogus type / non-base64 body / comment.
        assert!(validate_known_hosts_line("github.com ssh-ed25519").is_err());
        assert!(validate_known_hosts_line("a b c d").is_err());
        assert!(validate_known_hosts_line("github.com bogus AAAA").is_err());
        assert!(validate_known_hosts_line("github.com ssh-ed25519 AAA*BAD").is_err());
        assert!(validate_known_hosts_line("# github.com:22 SSH-2.0-x").is_err());
        assert!(validate_known_hosts_line("").is_err());
    }

    #[test]
    fn strips_keyscan_chatter() {
        // Verbatim comment line from S1 stdout.
        assert!(is_keyscan_comment("# github.com:22 SSH-2.0-91c8027f"));
        assert!(!is_keyscan_comment("github.com ssh-ed25519 AAAA"));
    }
}
