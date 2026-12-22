//! Remote URL credential masking (DESIGN.md 4.10 安全: "日志一律脱敏（token/密码）",
//! "任何层级都不写入日志").
//!
//! A git remote may legitimately carry credentials in its URL — git itself
//! tolerates `https://user:token@host/repo.git` and people write it. Every
//! surface that shows or logs a remote URL (the Remotes list in 2.11.1, error
//! toasts, log lines, future credential prompts) must therefore pass the URL
//! through [`mask_remote_url`] instead of echoing it verbatim, or a stored PAT
//! ends up on screen and in the diagnostic bundle next to it.
//!
//! Hand-parsed on purpose: pulling in a URL crate would add a dependency *and*
//! normalize (re-case schemes, rewrite paths, reject or mangle Windows drive
//! letters), while this module's contract is the opposite — the common case
//! must come back byte-identical, because the UI renders the masked form as
//! *the* URL and a re-parsed string is a different remote as far as copy-paste
//! is concerned. Git remotes are a small fixed grammar (RFC 3986 scheme form
//! plus git's scp-style form), so a few `find`/`rfind` scans are both enough
//! and provably total: no `Option`/`panic` paths, only `&str` slices taken at
//! ASCII delimiters located by `find`/`rfind`, hence always on UTF-8 char
//! boundaries even for non-ASCII or control-character input.

/// The `scheme:` separator that must be followed by `//` before any userinfo
/// may appear (RFC 3986 §3 — every git transport URL that can embed
/// credentials uses the authority form `scheme://[userinfo@]host...`).
const SCHEME_AUTHORITY_SEP: &str = "://";

/// Minimum scheme length accepted before `://`. RFC 3986 §3 technically
/// allows one-letter schemes, but no git transport or remote helper scheme is
/// one letter (`git`, `ssh`, `http`, `https`, `ftp`, `ftps`, `rsync`), while
/// on this product's primary platform (Windows-first, DESIGN.md 4.10) a
/// single letter before `:` is a drive letter. Reading `d://...` as a scheme
/// would mis-parse the Windows path `d://srv/share`; the two-letter floor
/// keeps drive paths byte-identical, which the spec cares about more than a
/// hypothetical one-letter scheme.
const MIN_SCHEME_LEN: usize = 2;

/// SSH login names that are transport noise rather than user identity, kept
/// verbatim by [`mask_remote_url`] in the scp-style and `ssh://` forms.
/// Basis: these are the accounts the major forges and git server software
/// *force* on the SSH transport — `git` (GitHub, GitLab, Bitbucket, Gitea,
/// Forgejo and friends all log in as `git`), `ssh` (conventional account for
/// self-hosted SSH remotes), `gitolite3` (gitolite's daemon account per its
/// installation docs) and `gitadm` (gitolite's admin account convention).
/// Keeping them leaks nothing: they are not user-chosen secrets, and the
/// masked form would make the URL *less* useful (a bare `github.com:o/r.git`
/// would silently SSH in as the local OS user). A password after the login
/// (`git:pw@`) is always masked regardless of the login name.
pub const SSH_LOGIN_NAMES: [&str; 4] = ["git", "ssh", "gitolite3", "gitadm"];

/// `true` when `name` is one of the forced SSH logins above. Comparison is
/// ASCII case-insensitive: scheme and account conventions for these logins
/// are lowercase, and matching case-insensitively keeps `GIT@github.com`
/// byte-identical instead of redacting the very same (non-secret) name.
pub fn is_well_known_ssh_login(name: &str) -> bool {
    SSH_LOGIN_NAMES
        .iter()
        .any(|login| login.eq_ignore_ascii_case(name))
}

/// Offset of the authority in `scheme://authority...`, plus the scheme name.
/// `None` for anything that is not in scheme form (scp-style syntax, local
/// paths, Windows drive paths, junk).
pub fn scheme_authority_start(url: &str) -> Option<(&str, usize)> {
    let sep = url.find(SCHEME_AUTHORITY_SEP)?;
    if sep < MIN_SCHEME_LEN {
        return None;
    }
    // `sep` is the byte index of an ASCII ':', so the slice is a char boundary.
    let scheme = &url[..sep];
    if !is_valid_scheme(scheme) {
        return None;
    }
    Some((scheme, sep + SCHEME_AUTHORITY_SEP.len()))
}

/// RFC 3986 §3: `scheme = ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )`, with the
/// platform-driven [`MIN_SCHEME_LEN`] floor. Shared by the whole-URL and the
/// free-text scanners so both agree on what counts as a scheme.
pub fn is_valid_scheme(scheme: &str) -> bool {
    let mut chars = scheme.chars();
    let starts_alpha = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
    starts_alpha && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// End of the authority: the first path/query/fragment delimiter after it
/// (RFC 3986 §3.2). Byte-searching ASCII is safe in UTF-8; the returned index
/// is always a char boundary.
pub fn authority_end(url: &str, from: usize) -> usize {
    match url[from..].find(['/', '?', '#']) {
        Some(offset) => from + offset,
        None => url.len(),
    }
}

/// The byte range of userinfo (including the trailing `@`) that must be
/// dropped from a `scheme://` URL, or `None` when there is nothing to hide.
/// `start` is the first byte after `scheme://`; `end` is the end of the
/// authority. Shared by [`credential_cut`] and [`scrub_credentials`] so the
/// Remotes list and the error text can never disagree about what a secret is.
fn userinfo_cut(url: &str, scheme: &str, start: usize, end: usize) -> Option<(usize, usize)> {
    let authority = &url[start..end];
    let at = authority.rfind('@')?;
    let userinfo = &authority[..at];
    if userinfo.is_empty() {
        return None;
    }
    // Scheme comparison is case-insensitive (RFC 3986 §3.1).
    let ssh_form = scheme.eq_ignore_ascii_case("ssh");
    if ssh_form && !userinfo.contains(':') && is_well_known_ssh_login(userinfo) {
        return None;
    }
    // A password is always secret even next to a well-known login.
    Some((start, start + at + '@'.len_utf8()))
}

/// The byte range of userinfo (including the trailing `@`) that must be
/// dropped from `url`, or `None` when there is nothing to hide — then the URL
/// is returned verbatim by every public function.
///
/// Judgement calls, all verified by tests in this file:
///
/// * Userinfo is everything before the **last** `@` of the authority. RFC 3986
///   §3.2.1 requires a password `@` to be percent-encoded, but git and curl do
///   not enforce that and the WHATWG URL spec splits userinfo at the last `@`;
///   splitting at the last `@` is also the safest choice for a mask because
///   every alternative reading of the userinfo is a subset of what gets
///   removed, so no secret can survive the cut.
/// * A bare username with no password is dropped as well. The username of a
///   credential the user did not just type is identity data the Remotes list
///   must not invent, and one rule ("userinfo with content goes away") beats
///   two. Exception: the well-known SSH logins in the scp-style and `ssh://`
///   forms (see [`SSH_LOGIN_NAMES`]).
/// * A password delimiter `:` marks credentials as configured even when the
///   password is empty (`user:@host`), so such URLs are flagged and masked.
/// * Empty userinfo (`https://@host`) hides nothing, and normalizing junk is
///   out of scope: the mask is the identity wherever there is no secret, which
///   also keeps masking idempotent across accidental double application.
/// * scp-style `[user@]host:path` (no scheme): mirrors git's own split — the
///   first `:` separates host from path and the login is read from the text
///   before it — so this form has no password channel at all. A well-known
///   login stays, an unknown one is dropped, and a `:` that appears before any
///   `@` (`git:pw@host:path`) means git sees a host named `git` and a path,
///   exactly like this function does.
fn credential_cut(url: &str) -> Option<(usize, usize)> {
    if let Some((scheme, start)) = scheme_authority_start(url) {
        return userinfo_cut(url, scheme, start, authority_end(url, start));
    }
    // scp-style syntax: only valid when no path separator precedes the first
    // ':', so `/srv/git/x@y.git` and `D:\repos\user@corp\x.git` stay paths.
    let colon = url.find(':')?;
    if url[..colon].contains(['/', '\\']) {
        return None;
    }
    let at = url[..colon].rfind('@')?;
    let login = &url[..at];
    if login.is_empty() || is_well_known_ssh_login(login) {
        return None;
    }
    Some((0, at + '@'.len_utf8()))
}

/// Credential-free form of a remote URL, safe to render on screen or write to
/// a log (DESIGN.md 4.10: no credential ever reaches a log line at any layer).
///
/// Returns `url` byte-identically unless it embeds credentials to drop: the
/// masked form is displayed as *the* URL in the Remotes manager (2.11.1), so
/// anything the common case must not be re-parsed, case-folded or otherwise
/// normalized — only the userinfo is excised, every other byte survives.
/// Total: any input yields a `String`, adversarial input included.
pub fn mask_remote_url(url: &str) -> String {
    match credential_cut(url) {
        // `start`/`end` sit on the ASCII '@' found above and on `://`/path
        // delimiters, hence on UTF-8 char boundaries; concatenation of the two
        // halves is always valid UTF-8.
        Some((start, end)) => format!("{}{}", &url[..start], &url[end..]),
        None => url.to_string(),
    }
}

/// `true` when `url` carries userinfo that [`mask_remote_url`] deliberately
/// drops — a configured credential (password, token, or an explicit login the
/// masked form hides). Well-known SSH logins and empty userinfo do not count.
/// UI uses this to warn that a remote embeds credentials instead of showing
/// them (DESIGN.md 4.10: credentials belong in the keyring, not in the URL).
///
/// Invariant with [`mask_remote_url`]: `has_embedded_credentials(u) ==
/// (mask_remote_url(u) != u)` (tested).
pub fn has_embedded_credentials(url: &str) -> bool {
    credential_cut(url).is_some()
}

/// Characters that terminate a URL embedded in free text.
///
/// Basis: RFC 3986 §3.2 — the authority component (`[userinfo@]host[:port]`)
/// legally contains only unreserved characters, percent-encoded octets and the
/// sub-delimiters, so every character listed here *cannot* appear inside it:
/// `/` `?` `#` `[` `]` `@` are the gen-delims that bound the authority, and
/// `<` `>` `\` `^` `|` `` ` `` `{` `}` plus the quote characters are the
/// characters RFC 3986 §2.2/§2.4 excludes from any legal URL (and are exactly
/// what git and prose use to wrap one: `fatal: unable to access
/// 'https://…': …`). ASCII whitespace is the plain word boundary, and `,` `;`
/// `(` `)` are deliberately **absent** because they are legal sub-delimiters —
/// excluding them would truncate a legitimate authority, while the `/` bound
/// already stops a span from running into the next sentence.
const TEXT_URL_TERMINATORS: [char; 16] = [
    ' ', '\t', '\n', '\r', '/', '?', '#', '[', ']', '<', '>', '\\', '^', '|', '`', '\'',
];

/// The scheme in front of the `://` ending at `sep`, or `None` when the bytes
/// before it are not a scheme.
///
/// The scheme start is found by scanning *backwards* from `sep` because free
/// text quotes URLs (`fatal: unable to access 'https://…'`): the whole prefix
/// is prose, so only the run of RFC 3986 §3 scheme characters immediately
/// before the separator can be the scheme. The character before that run is
/// then irrelevant, which is what makes `'https` and `ahttps` both resolve to
/// `https` — and is safe, because a credential is redacted whichever spelling
/// of the transport precedes it.
fn scheme_before_separator(text: &str, sep: usize) -> Option<&str> {
    let bytes = text.as_bytes();
    let mut start = sep;
    while start > 0 {
        let byte = bytes[start - 1];
        if byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.') {
            start -= 1;
            continue;
        }
        break;
    }
    // ASCII byte positions are char boundaries, and `sep` is an ASCII ':'.
    let scheme = &text[start..sep];
    if scheme.len() < MIN_SCHEME_LEN || !scheme.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    Some(scheme)
}

/// Credential-free form of free text that may quote a remote URL: git's own
/// stderr (`fatal: unable to access 'https://user:token@host/': …`), this
/// module's `git <argv>` command prefixes, and any log line assembled from
/// either.
///
/// This is the free-text counterpart of [`mask_remote_url`], and it exists
/// because DESIGN.md 4.10 forbids a credential from reaching a log line at
/// *any* layer while the sync lane's error context is by construction
/// `"command: stderr"` — the credential sits inside a sentence, so a
/// whole-string mask cannot reach it.
///
/// Scope decisions, all deliberate:
///
/// * Only the `scheme://` form is scrubbed. The scp-style form has no password
///   channel (see [`credential_cut`]), so nothing secret can hide in it, while
///   `alice@example.com` in prose is an address far more often than a
///   credential — scrubbing it would corrupt diagnostics for zero gain.
/// * The userinfo search stays inside the authority (bounded by the first
///   terminator after `scheme://`), which is the same rule [`mask_remote_url`]
///   applies via [`authority_end`]. Confining the `@` scan that way is what
///   makes this safe to run over arbitrary text: an address later in the
///   sentence is never mistaken for part of the URL.
/// * Text without a credential-shaped URL comes back byte-identical, so this
///   is cheap to apply unconditionally on every error path (idempotent too).
pub fn scrub_credentials(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    while let Some(offset) = text[cursor..].find(SCHEME_AUTHORITY_SEP) {
        let sep = cursor + offset;
        let after = sep + SCHEME_AUTHORITY_SEP.len();
        // Everything up to and including `://` survives: only userinfo is cut.
        out.push_str(&text[cursor..after]);
        let mut cut = None;
        if let Some(scheme) = scheme_before_separator(text, sep) {
            let authority_end = match text[after..].find(TEXT_URL_TERMINATORS) {
                Some(delta) => after + delta,
                None => text.len(),
            };
            if let Some(at) = text[after..authority_end].rfind('@') {
                let userinfo = &text[after..after + at];
                let keeps_login = scheme.eq_ignore_ascii_case("ssh")
                    && !userinfo.contains(':')
                    && is_well_known_ssh_login(userinfo);
                if !userinfo.is_empty() && !keeps_login {
                    cut = Some(after + at + '@'.len_utf8());
                }
            }
        }
        cursor = cut.unwrap_or(after);
    }
    out.push_str(&text[cursor..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every shape the public API must survive, reused by the property tests
    /// at the bottom of this module.
    const CORPUS: &[&str] = &[
        "https://user:token@example.com/a/b.git",
        "https://user@example.com/a.git",
        "https://user:@example.com/a.git",
        "https://user:p%40ss@host/x.git",
        "https://user@host:8443/x.git",
        "https://user:pass@[::1]:8443/a.git",
        "https://example.com/a.git",
        "https://host/x@y",
        "https://@host/x.git",
        "https://:@host/x.git",
        "https://a@b@c@host/x",
        "https://oauth2:glpat-3fAq9w@lab.example.com/g/p.git",
        "ssh://user:pass@host/path",
        "ssh://git@github.com/owner/repo.git",
        "ssh://git:token@github.com/owner/repo.git",
        "ssh://alice@host/path.git",
        "SSH://GIT@github.com/x",
        "git@github.com:owner/repo.git",
        "GIT@github.com:owner/repo.git",
        "gitolite3@gl.example.org:repo.git",
        "alice@github.com:owner/repo.git",
        "rsync://user:pw@host/module",
        "github.com:owner/repo.git",
        "@host/x.git",
        "file:///d:/repos/x.git",
        "/srv/git/x.git",
        "D:\\repos\\x.git",
        "D:/repos/x.git",
        "d://server/share.git",
        "C:/repos/mirror.git",
        "",
        "https://用户:密码令牌@例え.jp/リポジトリ.git",
        "https://us\u{7}er:p\u{8}ass@host/x.git",
        "not a url @ all",
    ];

    #[test]
    fn masks_https_userinfo_with_password() {
        assert_eq!(
            mask_remote_url("https://user:token@example.com/a/b.git"),
            "https://example.com/a/b.git"
        );
        assert!(has_embedded_credentials(
            "https://user:token@example.com/a/b.git"
        ));
    }

    #[test]
    fn masks_bare_username() {
        // Product decision: the username of a stored credential is not
        // information the Remotes list should invent.
        assert_eq!(
            mask_remote_url("https://user@example.com/a.git"),
            "https://example.com/a.git"
        );
    }

    #[test]
    fn masks_empty_password_and_still_flags_it() {
        // A trailing ':' is a configured-but-blank password, not "no
        // credentials".
        assert_eq!(
            mask_remote_url("https://user:@example.com/a.git"),
            "https://example.com/a.git"
        );
        assert!(has_embedded_credentials("https://user:@example.com/a.git"));
        assert_eq!(
            mask_remote_url("https://:@host/x.git"),
            "https://host/x.git"
        );
        assert!(has_embedded_credentials("https://:@host/x.git"));
    }

    #[test]
    fn masks_percent_encoded_password_without_decoding() {
        assert_eq!(
            mask_remote_url("https://user:p%40ss@host/x.git"),
            "https://host/x.git"
        );
    }

    #[test]
    fn preserves_port_when_masking() {
        assert_eq!(
            mask_remote_url("https://user@host:8443/x.git"),
            "https://host:8443/x.git"
        );
    }

    #[test]
    fn masks_ipv6_authority_and_keeps_brackets() {
        assert_eq!(
            mask_remote_url("https://user:pass@[::1]:8443/a.git"),
            "https://[::1]:8443/a.git"
        );
    }

    #[test]
    fn masks_ssh_scheme_passworded_userinfo() {
        assert_eq!(
            mask_remote_url("ssh://user:pass@host/path"),
            "ssh://host/path"
        );
    }

    #[test]
    fn masks_password_even_for_a_well_known_login() {
        for url in [
            "ssh://git:token@github.com/owner/repo.git",
            "https://git:token@host/x.git",
        ] {
            let masked = mask_remote_url(url);
            assert!(!masked.contains("token"), "{masked}");
            assert!(has_embedded_credentials(url));
        }
        assert_eq!(
            mask_remote_url("ssh://git:token@github.com/owner/repo.git"),
            "ssh://github.com/owner/repo.git"
        );
    }

    #[test]
    fn masks_unknown_ssh_logins() {
        assert_eq!(
            mask_remote_url("ssh://alice@host/path.git"),
            "ssh://host/path.git"
        );
        assert_eq!(
            mask_remote_url("alice@github.com:owner/repo.git"),
            "github.com:owner/repo.git"
        );
        assert!(has_embedded_credentials("ssh://alice@host/path.git"));
    }

    #[test]
    fn keeps_scp_style_git_login() {
        // `git@` is the login the forges force for SSH; stripping it hides
        // nothing and breaks copy-paste (git would SSH in as the local user).
        for url in [
            "git@github.com:owner/repo.git",
            "GIT@github.com:owner/repo.git",
            "gitolite3@gl.example.org:repo.git",
        ] {
            assert_eq!(mask_remote_url(url), url);
            assert!(!has_embedded_credentials(url));
        }
    }

    #[test]
    fn keeps_scheme_relative_well_known_ssh_login() {
        let url = "ssh://git@github.com/owner/repo.git";
        assert_eq!(mask_remote_url(url), url);
        assert!(!has_embedded_credentials(url));
        // Scheme parsing is case-insensitive (RFC 3986 §3.1).
        let upper = "SSH://GIT@github.com/x";
        assert_eq!(mask_remote_url(upper), upper);
    }

    #[test]
    fn keeps_plain_urls_byte_identical() {
        // The UI shows the masked form as the URL, so the common case is a
        // no-op, not a re-parse.
        for url in ["https://example.com/a.git", "github.com:owner/repo.git"] {
            assert_eq!(mask_remote_url(url), url);
            assert!(!has_embedded_credentials(url));
        }
    }

    #[test]
    fn keeps_local_paths_byte_identical() {
        for url in [
            "file:///d:/repos/x.git",
            "/srv/git/x.git",
            "C:/repos/mirror.git",
        ] {
            assert_eq!(mask_remote_url(url), url);
            assert!(!has_embedded_credentials(url));
        }
    }

    #[test]
    fn keeps_windows_drive_paths_byte_identical() {
        // A drive letter is not a scheme and a path '@' is not userinfo.
        for url in [
            "D:\\repos\\x.git",
            "D:/repos/x.git",
            "d://server/share.git",
            "D:\\repos\\user@corp\\x.git",
        ] {
            assert_eq!(mask_remote_url(url), url);
            assert!(!has_embedded_credentials(url));
        }
    }

    #[test]
    fn keeps_at_sign_that_is_not_userinfo() {
        // The most important false positive: an '@' in the path or query is
        // not userinfo.
        for url in [
            "https://host/x@y",
            "https://host/x?a=b@c",
            "https://host/x@y#frag@z",
        ] {
            assert_eq!(mask_remote_url(url), url);
            assert!(!has_embedded_credentials(url));
        }
    }

    #[test]
    fn keeps_empty_userinfo_byte_identical() {
        // `https://@host` hides nothing (nothing to redact) and `@host/x.git`
        // without a scheme is a local path to git — rewriting a path for zero
        // security gain is out of scope, so both stay verbatim.
        for url in ["https://@host/x.git", "@host/x.git"] {
            assert_eq!(mask_remote_url(url), url);
            assert!(!has_embedded_credentials(url));
        }
    }

    #[test]
    fn never_panics_on_hostile_input() {
        // Very long, non-ASCII, control characters, junk — every one of them
        // yields a String instead of a panic.
        let long = format!("https://u:{}@host/x", "x".repeat(100_000));
        assert_eq!(mask_remote_url(&long), "https://host/x");
        for sample in CORPUS {
            let masked = mask_remote_url(sample);
            assert_eq!(
                has_embedded_credentials(sample),
                masked != *sample,
                "{sample}"
            );
        }
    }

    #[test]
    fn masking_is_idempotent() {
        // The function may be applied twice by accident across layers; the
        // second pass must be the identity.
        for sample in CORPUS {
            let once = mask_remote_url(sample);
            assert_eq!(mask_remote_url(&once), once, "{sample}");
        }
    }

    #[test]
    fn masked_output_never_contains_the_password() {
        // The property this whole module exists for, tested directly.
        let secrets: &[(&str, &str)] = &[
            (
                "https://user:ghp_9xK3mQ7rTz@example.com/a/b.git",
                "ghp_9xK3mQ7rTz",
            ),
            ("https://user:p%40ssw0rd@host/x.git", "p%40ssw0rd"),
            (
                "https://oauth2:glpat-3fAq9w@lab.example.com/g/p.git",
                "glpat-3fAq9w",
            ),
            (
                "ssh://git:sshT0ken42@github.com/owner/repo.git",
                "sshT0ken42",
            ),
            ("ssh://deploy:hunter2@vcs.internal/app.git", "hunter2"),
            ("https://user:s3cretPass@host:8443/x.git", "s3cretPass"),
            ("https://用户:密码令牌@例え.jp/リポジトリ.git", "密码令牌"),
            ("rsync://user:pwrsync@host/module", "pwrsync"),
        ];
        for (url, secret) in secrets {
            assert!(has_embedded_credentials(url), "{url}");
            let masked = mask_remote_url(url);
            assert!(!masked.contains(secret), "{url} leaked into {masked}");
        }
    }

    #[test]
    fn has_embedded_credentials_agrees_with_masking() {
        for sample in CORPUS {
            assert_eq!(
                has_embedded_credentials(sample),
                mask_remote_url(sample) != *sample,
                "{sample}"
            );
        }
    }

    #[test]
    fn scrubs_credentials_inside_git_stderr() {
        // The exact shapes the sync lane's error context produces (2.10.4:
        // context is "git <argv>: <stderr>", and git quotes the URL it failed
        // on). If any of these leak, a PAT ends up in a toast and a log line.
        let cases: &[(&str, &str)] = &[
            (
                "fatal: unable to access 'https://user:ghp_9xK3mQ7rTz@example.com/a/b.git/': The requested URL returned error: 403",
                "fatal: unable to access 'https://example.com/a/b.git/': The requested URL returned error: 403",
            ),
            (
                "remote: Support for password authentication was removed.\nfatal: Authentication failed for 'https://user:token@github.com/o/r/'",
                "remote: Support for password authentication was removed.\nfatal: Authentication failed for 'https://github.com/o/r/'",
            ),
            (
                "git push origin refs/heads/main:refs/heads/main: remote: Permission to o/r denied to user.",
                "git push origin refs/heads/main:refs/heads/main: remote: Permission to o/r denied to user.",
            ),
            (
                "git push https://oauth2:glpat-3fAq9w@lab.example.com/g/p.git HEAD:refs/heads/main: Authentication failed",
                "git push https://lab.example.com/g/p.git HEAD:refs/heads/main: Authentication failed",
            ),
            (
                "fatal: could not read Password for 'https://user@host': No such device or address",
                "fatal: could not read Password for 'https://host': No such device or address",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(scrub_credentials(input), *expected, "{input}");
        }
    }

    #[test]
    fn scrubs_every_url_in_one_message() {
        let text = "push https://a:pw1@h1/x.git -> https://b:pw2@h2/y.git failed";
        let scrubbed = scrub_credentials(text);
        assert_eq!(scrubbed, "push https://h1/x.git -> https://h2/y.git failed");
        assert!(!scrubbed.contains("pw1") && !scrubbed.contains("pw2"));
    }

    #[test]
    fn scrubs_keeps_prose_that_only_looks_like_a_credential() {
        // Diagnostics must survive: an author address, a scp-style remote and
        // a local path all appear in real git output and are not secrets.
        for text in [
            "Author: Alice <alice@example.com>",
            "git@github.com:owner/repo.git: not a secret channel",
            "ssh://git@github.com/owner/repo.git",
            "working tree D:\\repos\\user@corp\\x.git is clean",
            "nothing to commit, working tree clean",
            "error: pathspec 'a b@c' did not match any file(s) known to git",
            "counting objects: 42, done.",
        ] {
            assert_eq!(scrub_credentials(text), text, "{text}");
        }
    }

    #[test]
    fn scrubbing_never_leaks_and_is_idempotent() {
        let secrets: &[(&str, &str)] = &[
            (
                "fatal: unable to access 'https://user:密码令牌@例え.jp/r/': Could not resolve host",
                "密码令牌",
            ),
            ("hint: git fetch https://deploy:hunter2@vcs.internal/app.git", "hunter2"),
            ("fatal: Authentication failed for 'ssh://u:sshT0ken@h/x'", "sshT0ken"),
            ("https://用户:p%40ss@host/x", "p%40ss"),
        ];
        for (text, secret) in secrets {
            let once = scrub_credentials(text);
            assert!(!once.contains(secret), "{text} leaked into {once}");
            assert_eq!(scrub_credentials(&once), once);
        }
        for sample in CORPUS {
            let once = scrub_credentials(sample);
            assert_eq!(scrub_credentials(&once), once, "{sample}");
            // A lone `scheme://` URL must agree with the whole-URL mask, which
            // is the contract the sync lane relies on: same secret, same
            // redaction. Prose and the scp-style form are outside scrub's
            // documented scope, so they are excluded by construction.
            if sample.contains(SCHEME_AUTHORITY_SEP)
                && !sample.contains(' ')
                && !sample.contains('\'')
            {
                assert_eq!(once, mask_remote_url(sample), "{sample}");
            }
        }
    }

    #[test]
    fn scrubbing_never_panics_on_hostile_input() {
        let long = format!("push https://u:{}@host/x ok", "x".repeat(100_000));
        assert_eq!(scrub_credentials(&long), "push https://host/x ok");
        for junk in [
            "://",
            "://@",
            "a://@h",
            "http://",
            "http://@",
            "://u:p@h",
            "xy://u:p@",
            "https://u:p@h\u{1}\u{7}",
            "éhttps://ü:ü@h/x",
        ] {
            let _ = scrub_credentials(junk);
        }
    }
}
