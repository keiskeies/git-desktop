# Changelog

Notable changes to git-desktop. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Versions are those in the workspace `Cargo.toml`; the project is pre-1.0, so the
public surface may still change.

## [Unreleased]

### Fixed

- `drop_commit_paths` now returns the read error when the repository's operation
  flags cannot be read, instead of falling back to an empty state that could
  report an in-progress rebase or merge as finished. The UI already surfaces the
  returned error and refreshes after a mutation.
- `domain_oid_to_git` no longer substitutes the zero OID for a 20-byte domain OID
  that fails to convert; the conversion is infallible for that fixed-width input
  and now states the invariant.
- Settings export writes a sibling temporary file, flushes it, and renames it
  over the destination (removing the temporary file on failure). An export that
  is interrupted or runs out of disk no longer truncates the previously valid
  file. The save dialog remains the overwrite confirmation.

### Documentation

- README (English, Simplified Chinese, Japanese): the performance budget table
  now separates directly measured engine rows, declared CI proxies, and the four
  webview-only rows that are checked only in `docs/manual-smoke-checklist.md`.
  The `bench coverage` command is the authoritative classification.
- README credentials wording now distinguishes Session mode (credentials stay in
  process memory and are not written by the app) from the default Keyring mode
  (the git credential helper may store them in an OS keychain or on disk).
- README gates section names the CI workflow and points to the manual checklist;
  the benchmark section marks each `bench` command as measured or proxy.
- Added `docs/SECURITY.md` (private reporting route, scope, credential model and
  known limitations) and this changelog.

### Known limitations

- Native Rust panics are not captured by a dedicated panic hook or crash-reporter
  file. Renderer (React) failures have their own boundary in the UI. A support
  report about a hard native crash should include the rotated diagnostic log plus
  the OS crash record if one exists.
- A failing `post-commit` git hook is logged as a warning and does not fail the
  commit: git has already created the commit and a post-commit hook cannot veto
  it. The warning is the only signal the app can give.
- The manifest declares `rust-version = 1.85`; `rust-toolchain.toml` and CI pin
  1.96.0. The pin is what is built and tested; 1.85 is a declared minimum and is
  not covered by a dedicated CI job.
- Signing, auto-update, and macOS notarization are described in `DESIGN.md` 4.11
  but are not wired in this repository.
