# Security policy

git-desktop is a pre-1.0 desktop Git client. This file tells you how to report a
problem privately, what is in scope, and which security-relevant limits are
known today.

## Reporting a vulnerability

Please report suspected vulnerabilities **privately** through GitHub's security
advisory flow: open the repository's **Security** tab and choose **Report a
vulnerability** (direct link:
[new security advisory](https://github.com/keiskeies/git-desktop/security/advisories/new)).
Do **not** open a public issue, pull request, or discussion for a vulnerability.

Include what you can:

- affected version or commit (`Cargo.toml` currently declares `0.1.0`),
- platform and how it was installed or built,
- reproduction steps and the impact you observed,
- any supporting log lines or a proof of concept.

This is a small, volunteer-maintained project: there is no bug bounty, no
service-level agreement, and no guaranteed response time. Reports are read and
handled as time allows. Please do not include real credentials, access tokens,
private repository contents, or personal data from other people; redact them
first.

## Supported versions

Only the tip of `main` (and the latest commit the maintainer is working from) is
supported. The project has not made a stable release yet; there are no
back-port branches. If you build from a fork or a modified tree, say so.

## Scope

In scope, for the code in this repository:

- the Tauri shell in `src-tauri/` (IPC commands, settings handling, external
  tool launching, single-instance and update plumbing),
- the engine in `core/` (gix / libgit2 / system-git lanes),
- the React UI in `ui/`,
- repository-access safety: argument injection into system git, path traversal,
  writing outside the chosen destination, credential or token exposure.

Out of scope:

- the system `git`, the user's credential helper, SSH agent, GPG, or OS keychain:
  those are separate products with their own security policies;
- third-party crates and npm packages: report the issue to the upstream project
  (we will pick up the fixed version),
- problems that require the attacker to already control the machine, the user's
  account, or the repository they are telling the user to open;
- the missing release signing, notarization, or auto-update pipeline described
  in `DESIGN.md` 4.11: it is a known gap, not a vulnerability report. Builds from
  this repository are not signed, so verify the source you build from.

## Credential model

Credentials are governed by two mutually exclusive settings modes
(`settings::CredentialMode`, `DESIGN.md` §4.10 and §2.11.3):

- **Keyring** (the default) delegates entirely to the user's Git credential
  helper. Whether a credential is saved in an OS keychain or on disk is the
  helper's decision and policy. git-desktop does not own a credential store or a
  keyring.
- **Session** accepts a credential for the current operation and keeps it in
  process memory only. It is not written to app files. Logs are redacted by the
  same pipeline as in every mode.

Regardless of the mode, credentials must not be written to logs or to the
settings document. If you find a path that does, that is an in-scope report.

Executable Git configuration and hooks (`core.sshCommand`, `core.hooksPath`,
`diff.external`, filters, credential helpers) stay disabled for read-only
operations. A repository that carries them opens in a restricted state and the
user must explicitly trust it before write operations may run them; the trust
dialog names the executable keys and the hooks it found (`DESIGN.md` §4.10).

## Diagnostic data

git-desktop sends no telemetry. Its diagnostic log is local (the settings Privacy tab
shows the directory), rotated by size and count (2 MiB per file, 10 MiB in
total), with field caps and path masking. Nothing is uploaded automatically; a
support report attaches whatever the user chooses to share.

## Known limitations

- **No native panic hook or crash reporter.** Renderer (React) failures are
  caught by the UI's own boundary and report path, but a panic in the Rust
  process is not written to a dedicated crash file. For a hard native crash,
  include the rotated diagnostic log and, if the OS produced one, its crash
  record.
- **A failing `post-commit` hook is a warning, not an error.** Git has already
  created the commit at that point and a post-commit hook cannot veto it; the
  app logs a warning and continues.
- **Declared minimum Rust version is 1.85; the pin is 1.96.0.**
  `rust-toolchain.toml` and CI build and test with 1.96.0. `rust-version =
  "1.85"` in the workspace manifest is a declaration, not a tested matrix entry.
- **Settings export is atomic.** It writes a sibling temporary file, syncs it,
  and renames it over the destination, removing the temporary file on failure.
  The save dialog is the overwrite confirmation; there is no second prompt.
