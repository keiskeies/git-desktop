//! Host-key lane tests (DESIGN.md 2.10.4 「指纹对话框」).
//!
//! No network and no ssh spawn: these tests pin the pure contracts the dialog
//! and the adapter share, using fixtures copied VERBATIM from the measurements
//! in `.tmp/hostkey/probe.log` / `.tmp/hostkey/raw/` on this machine
//! (git 2.56.0.windows.2, OpenSSH_10.5p1). The github fingerprints below are
//! the publicly published ones measured from keyscan output in S1/S2; the
//! `hk…` fixture key is the ed25519 key the probe generated locally (S36) and
//! its fingerprints are the ones `ssh-keygen -l` printed for it.

use git_core::domain::hostkey::{
    is_keyscan_comment, parse_keygen_listing, parse_ssh_remote, pattern_of_line, select_primary,
    validate_known_hosts_line, HostKeyStateDto, OfferedKeyDto, SshEndpoint, SshRemoteParse,
    SSH_DEFAULT_PORT,
};

/// Verbatim S1 line: `ssh-keyscan -p 22 -t ed25519,rsa,ecdsa github.com`.
const GITHUB_ED25519_LINE: &str =
    "github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";
/// Verbatim S2 listing of that line: `ssh-keygen -l -f kh_scanned`.
const GITHUB_ED25519_LISTING: &str =
    "256 SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU github.com (ED25519)";
/// Verbatim S2 MD5 listing: `ssh-keygen -E md5 -l -f kh_scanned`.
const GITHUB_ED25519_MD5: &str =
    "256 MD5:65:96:2d:fc:e8:d5:a9:11:64:0c:0f:ea:00:6e:5b:bd github.com (ED25519)";
/// Verbatim S1 chatter line interleaved with the key lines.
const KEYSCAN_CHATTER: &str = "# github.com:22 SSH-2.0-91c8027f";

fn endpoint(host: &str, port: u16) -> SshEndpoint {
    SshEndpoint {
        user: Some("git".to_string()),
        host: host.to_string(),
        port,
        possibly_alias: false,
    }
}

#[test]
fn scp_style_url_measures_to_default_port_endpoint() {
    // The transport the S3/S4/S5 refusals and the accept-new append were
    // measured over: `git ls-remote git@github.com:git/git.git`.
    let parsed = parse_ssh_remote("git@github.com:git/git.git");
    let SshRemoteParse::Endpoint(got) = parsed else {
        panic!("scp-style ssh remote must yield an endpoint, got {parsed:?}");
    };
    assert_eq!(got, endpoint("github.com", SSH_DEFAULT_PORT));
    assert_eq!(got.known_hosts_pattern(), "github.com");
    assert_eq!(got.keyscan_argument(), "github.com");
    assert_eq!(got.display_target(), "github.com");
}

#[test]
fn ssh_url_ports_and_brackets_follow_measured_known_hosts_spelling() {
    // S5: port 22 recorded the BARE pattern. S8a/S8c: non-22 ports live as
    // `[host]:port` and `ssh-keygen -F/-R` take exactly that spelling.
    let SshRemoteParse::Endpoint(got) =
        parse_ssh_remote("ssh://deploy@build.example.net:2222/srv/git/app.git")
    else {
        panic!("ssh:// with port must parse");
    };
    assert_eq!(got.user.as_deref(), Some("deploy"));
    assert_eq!(got.port, 2222);
    assert_eq!(got.known_hosts_pattern(), "[build.example.net]:2222");
    assert_eq!(got.display_target(), "build.example.net:2222");

    // S38: `[::1]` is found by the bracketed pattern, `[::1]:22` is not.
    let SshRemoteParse::Endpoint(v6) = parse_ssh_remote("ssh://git@[::1]/repo.git") else {
        panic!("bracketed IPv6 must parse");
    };
    assert_eq!(v6.known_hosts_pattern(), "[::1]");
    assert_eq!(v6.keyscan_argument(), "[::1]");
}

#[test]
fn non_ssh_remotes_never_open_the_dialog() {
    for url in [
        "https://github.com/org/repo.git",
        "http://github.com/org/repo",
        "git://github.com/org/repo",
        "file:///srv/repo",
        "/srv/repo",
        "C:\\work\\repo",
        "D:/work/repo",
        "origin",
    ] {
        assert_eq!(parse_ssh_remote(url), SshRemoteParse::NotSsh, "{url}");
    }
}

#[test]
fn keygen_listings_parse_into_the_forms_the_dialog_displays() {
    // Both fixture blocks are byte-for-byte from probe transcripts S2/S36.
    let (bits, sha256, comment, algo) = parse_keygen_listing(GITHUB_ED25519_LISTING).unwrap();
    assert_eq!(bits, 256);
    assert_eq!(sha256, "SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU");
    assert_eq!(comment, "github.com");
    assert_eq!(algo, "ED25519");

    let (bits, md5, _, _) = parse_keygen_listing(GITHUB_ED25519_MD5).unwrap();
    assert_eq!(bits, 256);
    assert_eq!(md5, "MD5:65:96:2d:fc:e8:d5:a9:11:64:0c:0f:ea:00:6e:5b:bd");

    // S36 fixture key's listing (generated locally, `keygen -l -f fake.pub`):
    // the same parser handles a comment with a path-like name.
    let fixture = "256 SHA256:cun4SbECDI3QJZiWsqvj8TDhIj5bA0hukoSQM95N/d0 probe-hostkey (ED25519)";
    let (_, hash, comment, _) = parse_keygen_listing(fixture).unwrap();
    assert_eq!(hash, "SHA256:cun4SbECDI3QJZiWsqvj8TDhIj5bA0hukoSQM95N/d0");
    assert_eq!(comment, "probe-hostkey");

    // Measured rejection: rc 255 with `(stdin) is not a public key file.`.
    assert!(parse_keygen_listing("(stdin) is not a public key file.").is_none());
}

#[test]
fn keyscan_chatter_filter_matches_the_measured_comment_shape() {
    assert!(is_keyscan_comment(KEYSCAN_CHATTER));
    assert!(!is_keyscan_comment(GITHUB_ED25519_LINE));
}

#[test]
fn validation_accepts_measured_lines_and_rejects_measured_garbage() {
    // The exact file content accept-new left behind (S5, kh_s5, 92 bytes with
    // trailing newline — the newline is NOT part of the validated line).
    assert_eq!(validate_known_hosts_line(GITHUB_ED25519_LINE), Ok(()));
    assert_eq!(pattern_of_line(GITHUB_ED25519_LINE), Some("github.com"));
    // S8 bracket fixture.
    let bracketed = "[github.com]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";
    assert_eq!(validate_known_hosts_line(bracketed), Ok(()));
    assert_eq!(pattern_of_line(bracketed), Some("[github.com]:2222"));
    // The malformed fixture from the earlier errcap probe: `ssh-keygen -R`
    // called it `invalid line` / `is not a valid known_hosts file.` (rc 1);
    // the pure gate refuses the same shape before anything is spawned.
    assert!(validate_known_hosts_line("github.com ssh-ed25519").is_err());
    assert!(validate_known_hosts_line("github ed25519 AAAA").is_err());
    assert!(validate_known_hosts_line("github.com ssh-ed25519 AAA$BAD").is_err());
    // A line whose family carries the `ssh-` prefix but whose body is not that
    // family's wire material. The pure gate **accepts** it, and that is the
    // design, not a hole: `line_type` is a prefix whitelist on purpose (an
    // unknown-but-plausible family must not be rejected by a table this project
    // maintains by hand, and the gate never claims to parse key material — its
    // doc names `ssh-keygen -l` as the authoritative parser). Measured on this
    // machine: `ssh-keygen -l -f -` on this exact line exits 255 with
    // `is not a public key file.`, which is what keeps it off disk —
    // `record_host_key` runs the shape gate, then the keygen gate, and only then
    // opens the file. Pinning the accept here is what makes that split a
    // contract: if the gate ever grows a family table, this assertion fails and
    // someone has to say why the whitelist is now closed.
    let wrong_wire = "github.com ssh-bogus AAAAC3NzaC1lZDI1NTE5";
    assert_eq!(validate_known_hosts_line(wrong_wire), Ok(()));
    assert_eq!(pattern_of_line(wrong_wire), Some("github.com"));
}

#[test]
fn primary_prefers_ed25519_over_keyscan_arrival_order() {
    // S1 delivered the three keys in arrival order ecdsa → rsa → ed25519;
    // `ssh -G` (S10b) prefers ssh-ed25519 first, so the dialog's primary is
    // the LAST arrival, not the first.
    let make = |key_type: &str| OfferedKeyDto {
        key_type: key_type.to_string(),
        bits: 256,
        sha256: "SHA256:placeholder".into(),
        md5: "MD5:placeholder".into(),
        known_hosts_line: format!("github.com {key_type} AAAA"),
    };
    let arrival = vec![
        make("ecdsa-sha2-nistp256"),
        make("ssh-rsa"),
        make("ssh-ed25519"),
    ];
    assert_eq!(select_primary(&arrival), Some(2));
}

#[test]
fn state_enum_round_trips_the_wire_contract() {
    // The dialog switches its whole warning level on this value; pin the
    // serde spelling the UI union expects (`first_contact` / `changed`).
    let first = serde_json::to_string(&HostKeyStateDto::FirstContact).unwrap();
    let changed = serde_json::to_string(&HostKeyStateDto::Changed).unwrap();
    assert_eq!(first, "\"first_contact\"");
    assert_eq!(changed, "\"changed\"");
}
