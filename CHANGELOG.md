# Changelog

Notable changes to git-desktop. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Versions are those in the workspace `Cargo.toml`; the project is pre-1.0, so the
public surface may still change.

## [Unreleased]

### Documentation

- `README.md`, `README.zh-CN.md` and `README.ja.md` rewritten on one shared
  layout (centered header with badges, language and navigation rows, hero
  screenshot, Why, At a glance, New in 0.1.0, Highlights, Interface with the
  nine tour steps, 47 palette commands and 19 shortcuts, Download, Run from
  source, Security model, Architecture, Tests, Known limits, Star History,
  Links, License). Outdated claims were corrected on the way: the guided-tour
  entry point (Settings > Appearance > Interface tour > Take the tour), the
  five whitespace-comparison options plus Show Whitespaces, the status-bar
  breadcrumb, `check-i18n` covering every locale, and the release workflow
  having built and published v0.1.0.

## [0.1.0] - 2026-12-31

First public release of git-desktop, an IntelliJ IDEA-style Git desktop client.

### Added

- IDEA Git parity for log, rewrite, branches, goto and file history: log
  first-parent / no-merges filters, Squash Commits / Fixup / Squash Into,
  Show Diff with Working Tree, Checkout and Rebase onto <current>, Go to
  Hash / Branch / Tag, and per-revision File History scope.
- Push dialog reworked on the IDEA layout: one target row with inline remote
  branch editing, force as a split-button drop-down (disabled on protected
  branches), tags as an off-by-default checkbox, a direct "Push and set
  upstream" primary action, and an expandable commit-files preview.
- Nine-step guided tour, each step with a short body and two or three
  concrete points naming what the highlighted surface can do.
- Keyboard list navigation shared across panes, with the active row washed in
  the `--ag-active-bg` colour instead of a focus ring.

### Fixed

- Credential-helper start-up failures are classified as
  `E_CREDENTIAL_HELPER_FAILED` / `error.credential_helper_failed` instead of
  an authentication failure: no login dialog is opened and the auth recovery
  is not offered, because the dialog saves through the same broken helper
  chain. Covers push, fetch, pull and clone.
- The classifier requires the credential-step closing line, so an MSYS
  `sh.exe` failure with no credential step stays `E_PUSH_FAILED`.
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
- Release staging (`scripts/release/stage-updater.mjs`) skips the AppImage
  bundler's downloaded tools under `appimage/tools/`: they match the AppImage
  name rule but are not app artifacts and have no `.sig` sidecar.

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
- The published v0.1.0 binaries are unsigned and the macOS bundles are not
  notarized: the release workflow wires Windows and macOS code signing and
  notarization as optional secret-backed steps, but those secrets are not
  configured. The updater archives are signed separately with the minisign key
  and listed in the published `latest.json`. The base `tauri.conf.json` carries
  no updater configuration, so only the release builds created by the workflow
  register the updater plugin; a local build reports `NotProvisioned`.
