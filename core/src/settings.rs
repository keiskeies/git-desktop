//! Typed application settings (DESIGN.md 2.13.1).
//!
//! Stored as `settings.json` by the shell; this module owns
//! the schema, defaults, validation and effective (global + per-repository)
//! merge so the UI and backend share one definition.
//!
//! The write goes through the shell's `settings_save` command, which lands the
//! document with `write_settings_document` — the one writer of that file.
//! `tauri-plugin-store` was registered here for a while and never read: it would have
//! put a second, unschema'd copy of the user's settings somewhere the settings screen
//! and the export do not look. (DESIGN.md D193)

use crate::domain::diff::WhitespaceStrategy;
use crate::domain::protected::ProtectedBranches;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SETTINGS_SCHEMA_VERSION: u32 = 1;

/// 80%-200% UI zoom is the documented accessibility range (4.9).
pub const ZOOM_MIN: f32 = 0.8;
pub const ZOOM_MAX: f32 = 2.0;
/// IDEA's default auto-fetch interval; configurable (2.10.5).
pub const DEFAULT_AUTO_FETCH_MINUTES: u32 = 20;
/// Restoring more diff tabs than this causes startup jank (2.13.3).
pub const DEFAULT_RESTORE_DIFF_TABS: u8 = 5;
/// Upper bound of repositories reopened at startup (2.13.3 会话与草稿).
///
/// DESIGN.md 3 budgets 冷启动 TTI < 300ms and 4.6 allows ≤ 10MB per non-active
/// repository -- both assume 挂起, and a session cannot suspend yet, so every
/// reopened tab still holds a watcher and a status engine. The read lane
/// ([`crate::app::executors::read_lane`]) is a process-wide pool of `min(4, cores)`
/// threads
/// (4.12.3), so once more than a handful of sessions start at once the tabs queue
/// behind each other's full status scan and the repository the user actually looked
/// at last paints *last*. Five is the
/// active tab plus one round of read lanes: beyond that, restoring more tabs
/// makes startup measurably slower than opening the one tab by hand.
pub const MAX_RESTORE_TABS: u8 = 5;
/// Unified-diff context lines; matches git's -U3 default and IDEA.
pub const DEFAULT_CONTEXT_LINES: u8 = 3;
/// Bounds of the context-lines setting. The lower bound is one line, not zero:
/// a change rendered without surrounding text cannot be located or continued
/// from, and `FileDiff::compute_lines` groups hunks on a one-line gap, so zero
/// would silently behave like one anyway (a setting that lies is worse than a
/// missing one). The upper bound is the largest value the mainstream GUI clients
/// offer; past it every change merges into one hunk and the user wants the
/// whole file, which is what the external editor path is for (2.13.1 Diff).
pub const CONTEXT_LINES_MIN: u8 = 1;
pub const CONTEXT_LINES_MAX: u8 = 20;
const MAX_AUTO_FETCH_MINUTES: u32 = 24 * 60;

/// Bounds for the UI font size. 13px is the design baseline (5.2); below 11px
/// file paths and the diff gutter stop being readable on a laptop panel, and
/// above 20px text no longer fits the 28px control height (6, risk table).
pub const FONT_SIZE_MIN: u8 = 11;
pub const FONT_SIZE_MAX: u8 = 20;

/// Bounds of the open-repository-tab cap (`behavior.maxOpenRepos`, DESIGN.md 4.7
/// 「默认最多 10 个仓库标签」 surfaced as a setting).
///
/// The lower bound is 2: 4.7's workspace is 「任一时刻只有 1 个 Active」 plus the
/// tab the user switched away from parked (Suspended, resumed on switch-back).
/// That promise needs two slots -- with one, opening a second repository can only
/// *close* the first, and the 挂起 workflow the memory budget is priced against
/// never happens.
///
/// The upper bound is 88, the same envelope the design default 10 is priced
/// against (see `MAX_OPEN_REPOS` in `app::suspension`), solved with the measured
/// terms: one Active tab at
/// its budgeted 150MB (5.6 row; §3 空闲 RSS budget, measured 141.8MB release) plus
/// (N - 1) Suspended tabs at the measured <= 10MB each (5.6 row, `bench suspend`,
/// D37) inside the 1GB workspace envelope: 150 + 10 x (N - 1) <= 1024 gives
/// N <= 88.4, floor to 88. Nothing tightens it first: a parked tab holds no
/// watcher handle (4.7 「挂起 = 关 watcher」) and the tab strip scrolls (5.1), so
/// the memory bound is the binding one. It fits in `u8` (see `restore_open_tabs`
/// for why a tab count is a byte), so no platform cap tightens it further.
pub const MAX_OPEN_REPOS_MIN: u8 = 2;
pub const MAX_OPEN_REPOS_MAX: u8 = 88;
/// The setting's default is the design default -- the very constant the engine
/// falls back to when nothing is configured
/// ([`MAX_OPEN_REPOS`](crate::app::suspension::MAX_OPEN_REPOS)), not a second 10
/// that could drift from it.
pub const DEFAULT_MAX_OPEN_REPOS: u8 = crate::app::suspension::MAX_OPEN_REPOS as u8;

/// Largest settings document the shell will read off disk, in bytes.
///
/// This is a **read-allocation ceiling**, not a format limit: nothing in the
/// schema caps the document, so the size is known only after the bytes have been
/// read. The shell therefore refuses from `symlink_metadata`'s `len()` *before*
/// allocating, which is the same discipline every other size gate in the engine
/// uses (`adapters::fsread` refuses a working-tree file from its stat, never from
/// a failed read). Without it, one hand-edited or corrupted preferences file
/// turns every read of it — the UI's load, an import, and the startup policy read
/// — into an unbounded allocation that ends in the OOM killer rather than in a
/// sentence the user can act on.
///
/// # Why 1 MiB
///
/// The document has two kinds of content, and both costs below are printed by
/// `read_ceiling_still_admits_thousands_of_repository_records` in this module's
/// test suite rather than quoted from a spreadsheet — rerun that test after any
/// schema change and the numbers here are wrong in an enumerable way.
///
/// - **Fixed**: the global blocks [`Settings::to_json`] always writes, measured as
///   1,361 bytes for a default profile. This is the whole document for most users
///   forever, because a record only exists once a repository has an override.
/// - **Growable**: `repositories`, one entry per repository the user has ever
///   configured. `reset_repository` is the only thing that removes an entry and
///   nothing prunes records for repositories that no longer exist, so the count
///   grows with use and no other constant bounds it — the tab cap
///   (`MAX_OPEN_REPOS_MAX` = 88) limits tabs *open now*, not records kept, so it
///   cannot be the derivation. Measured per entry in this serializer's 2-space
///   pretty output:
///   - 636 bytes for a record at a 43-character path carrying every field except a
///     branch list.
///   - 1,181 bytes for the same record at a 72-character path with 16 protected
///     branch names — the spread between the two is path bytes and branch-list
///     bytes, which is why the branch-list marginal is priced on its own below.
///   - 32 bytes per additional branch name, and that marginal is the written line
///     and nothing else: 20 characters for a branch name, two quotes, a comma, a
///     newline, and eight spaces of indent at the array's depth. The test asserts
///     that equality term by term, so a change that nests an object per name is
///     caught here rather than silently multiplying the ceiling's headroom.
///
/// Against those numbers, 1 MiB admits 1,648 records at the plain shape and 887 at
/// the configured one, and is 770x the default document. The design's own maximum
/// workspace — 88 tabs, each at the worst tab shape the test builds (long path,
/// every diff field, 116 branch names, 4,381 bytes) — is 386,889 bytes, 37% of the
/// ceiling, and that is before counting the records for the repositories whose tabs
/// were closed years ago. The ceiling must stay that generous because the file is
/// user-editable and merged by hand (2.13.1 导入/导出): refusing a document the user
/// legitimately wrote is a worse failure than the allocation it prevents.
///
/// 1 MiB is also the number the design already publishes for this exact
/// question — 4.10 「单条消息上限 1MB」, implemented as
/// [`crate::api::frames::IPC_MESSAGE_CAP_BYTES`] — and the settings document is
/// subject to it independently: `settings_load` and `settings_import` return it
/// whole as an ordinary command payload, not through the frame encoder that the
/// clause was written for. Above this size there is no document to show, only a
/// refusal, so refusing it at the `stat` costs one syscall instead of one
/// allocation and one failed transfer. Naming the design's number rather than
/// choosing a fresh one is also what keeps one clause from acquiring a second
/// owner that can drift (the reason `api::trace` reads that constant instead of
/// restating it).
///
/// # Deliberately not capped here
///
/// `git.protectedBranches` and the per-repository `protected_branches` lists are
/// left uncapped: the ceiling above is on the whole document, so a list large
/// enough to matter is refused by the ceiling, and a list inside it costs bounded
/// memory — the per-name cost is the written line, asserted term by term by
/// `protected_branch_list_grows_by_exactly_its_names`.
/// Bounding the list separately would refuse a legitimate configuration to protect
/// against a size that is already refused.
///
/// A fresh install is invisible against this ceiling: the default document is
/// 1,361 bytes, 0.13% of it, and `default_document_is_far_below_the_read_ceiling`
/// pins how far.
pub const SETTINGS_DOCUMENT_MAX_BYTES: usize = 1 << 20;

/// One settings document read off disk: its text, or the refusal that stopped it.
///
/// Distinguishing the two refusals from an I/O failure is the point of the type.
/// "Too big to read safely" and "not valid JSON" both have to be *reported*;
/// "no file yet" must not be, because a first run has no document and the shell
/// uses the defaults. Collapsing the over-cap refusal into a parse error — the
/// cheap version — tells the user their preferences file is malformed when it is
/// merely enormous, which sends them to repair a file that is fine.
#[derive(Debug)]
pub enum SettingsDocument {
    /// The file's contents, already known to be at or under the ceiling.
    Text(String),
    /// No document at this path. A first run, not a failure.
    Absent,
    /// The document is larger than [`SETTINGS_DOCUMENT_MAX_BYTES`]. Carries the
    /// two numbers the user needs in the log line: how big it is, and how big we
    /// will go.
    OverCap { length: u64, cap: usize },
    /// Present but not a readable regular file — a directory, a link, or a file
    /// that failed to read between the stat and the read (see
    /// [`read_settings_document`]).
    NotAFile,
}

/// Classify a settings path by stat, then read it only if it is safe to.
///
/// `symlink_metadata` rather than `metadata`, for two reasons that are both about
/// the ceiling being real: following a link would let a 40-byte link stand in for
/// a multi-gigabyte target and pass the check, and reading through one would
/// replace the user's preferences file with whatever the link pointed at the
/// moment they pressed Save. A settings file that is a symlink is therefore
/// refused rather than read — the same reasoning `read_one_editable` gives for
/// the editor's working-tree reads.
///
/// The over-cap answer never touches the bytes: one `stat`, no allocation, which
/// is the entire reason this function exists instead of a length check after
/// `read_to_string`.
pub fn read_settings_document(path: &std::path::Path) -> SettingsDocument {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return SettingsDocument::Absent;
        }
        // A permissions or traversal failure is not "absent": reporting it as such
        // would reset a configured user to defaults and then let the next Save
        // overwrite the file they cannot currently read.
        Err(_) => return SettingsDocument::NotAFile,
    };
    if !metadata.file_type().is_file() {
        return SettingsDocument::NotAFile;
    }
    let length = metadata.len();
    if length > SETTINGS_DOCUMENT_MAX_BYTES as u64 {
        return SettingsDocument::OverCap {
            length,
            cap: SETTINGS_DOCUMENT_MAX_BYTES,
        };
    }
    match std::fs::read_to_string(path) {
        Ok(text) => SettingsDocument::Text(text),
        // The file can be replaced or locked between the stat and the read. That is
        // a failure to look, and it must not read as an empty document — an empty
        // string is a parse error at worst and a silently-defaulted profile at best.
        Err(_) => SettingsDocument::NotAFile,
    }
}

/// The engine copy key for a document that was read but refused by size.
///
/// Lives here rather than as a [`SettingsError`] variant because it is produced
/// *before* parsing: no `SettingsError` arm can report it, since every arm needs
/// the text it is complaining about and this refusal deliberately never reads
/// text. The shell maps it onto an `ApiError` with this key.
pub const SETTINGS_OVER_CAP_KEY: &str = "settings.over_cap";

/// Human-readable size for the log line, e.g. `3.2 MiB`.
///
/// Binary units deliberately: the ceiling is a power of two, and a document
/// reported in decimal MB against a binary cap invites "it said 1.0 MB, why was
/// it refused" support tickets. Only the two scales the number can realistically
/// land on are spelled out — a settings document that reaches GiB scale is
/// refused by the same arm and reads no differently.
pub fn format_document_size(bytes: u64) -> String {
    const MIB: u64 = 1 << 20;
    const KIB: u64 = 1 << 10;
    if bytes >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    } else if bytes >= KIB {
        format!("{:.1} KiB", bytes as f64 / KIB as f64)
    } else {
        format!("{bytes} B")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    Light,
    Dark,
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum LanguageMode {
    ZhCn,
    ZhTw,
    EnUs,
    JaJp,
    KoKr,
    DeDe,
    FrFr,
    EsEs,
    RuRu,
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    Comfortable,
    Compact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum UpdateStrategy {
    Ask,
    Merge,
    Rebase,
    Reset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum CredentialMode {
    /// OS keyring / git credential manager.
    Keyring,
    /// Ask every time, never persist.
    Session,
}

impl From<CredentialMode> for crate::domain::credentials::CredentialPolicy {
    /// The one mapping between the stored setting and the credential lane's policy.
    ///
    /// Lives next to [`CredentialMode`] on purpose: the exhaustiveness check that
    /// forces a new mode to be handled here is only useful where the variants are
    /// declared.
    fn from(mode: CredentialMode) -> Self {
        match mode {
            CredentialMode::Keyring => Self::Keyring,
            CredentialMode::Session => Self::Session,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum HighlightLevel {
    Lines,
    Words,
    SplitChanges,
    Characters,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum DoubleClickAction {
    ShowDiff,
    OpenSource,
}

/// High-contrast mode (O6): the user's stance towards the high-contrast palette.
///
/// A tri-state rather than a boolean because the dialog offers three answers and
/// two of them are *not* the same decision. `Standard` is an explicit refusal
/// that must beat an OS asking for more contrast; `System` is the absence of an
/// answer, where the OS `prefers-contrast: more` is the default source. A boolean
/// collapses those two, so a user who pressed 「标准」 on a
/// `prefers-contrast: more` machine would get high contrast back on the next
/// launch — the exact "the settings do not stick" failure this lane exists to
/// avoid. `ui/src/lib/contrast.ts`'s `resolveContrast` pins the resolution
/// table these three values feed.
///
/// Same shape and rationale as [`ThemeMode::System`] (which is why 「system + high
/// contrast」 is a legal combination and a fourth `ThemeMode` value could not
/// express it): `System` means "read the OS", `Light`/`Dark` and
/// `Standard`/`High` mean "I decided".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ContrastMode {
    /// Follow `prefers-contrast: more`; the default, and the state of a document
    /// that never mentions contrast.
    System,
    /// Explicitly declined: high contrast stays off even when the OS asks for it.
    Standard,
    /// Explicitly requested.
    High,
}

impl ContrastMode {
    /// Whether the high-contrast token override applies, given what the OS wants.
    ///
    /// The single resolution rule for the engine side: an explicit answer wins,
    /// otherwise the system preference *is* the value. The UI mirrors it in
    /// `resolveContrast` (kept in sync by the two unit tests, because the
    /// engine has no media query to read — the OS preference lives in the webview).
    pub fn is_high(self, system_prefers_more: bool) -> bool {
        match self {
            Self::High => true,
            Self::Standard => false,
            Self::System => system_prefers_more,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct AppearanceSettings {
    pub theme: ThemeMode,
    pub language: LanguageMode,
    pub font_size: u8,
    pub ui_scale: f32,
    pub density: Density,
    /// High-contrast token override (O6, DESIGN.md 11; the D52 item this
    /// round implements). Orthogonal to `theme`: it strengthens the current
    /// light/dark palette (WCAG AA -> AAA text, SC 1.4.11 borders/focus), so
    /// making it a fourth `ThemeMode` value could not express
    /// 「system + high contrast」. The default comes from the container-level
    /// `default` — [`ContrastMode::System`] is the semantically right answer for
    /// "the user never chose", so no field `default =` is needed and the
    /// `max_open_repos` zero-value trap (a wrong answer for an absent numeric)
    /// cannot apply to an enum.
    ///
    /// Why old documents *must* keep loading (the real failure surface):
    /// `settings_load` (src-tauri/src/main.rs) maps a parse error to
    /// `ApiError` and writes nothing back; the UI settings store then shows
    /// 「settings.parse」 and refuses to save over an unread document. So a
    /// rejected file is a visible, persistent settings-panel error, not a
    /// silent reset -- every schema addition has to stay loadable, which the
    /// container default guarantees here and
    /// [`pre_high_contrast_settings_json_follows_the_system`] pins. A document
    /// carrying the short-lived boolean form is migrated by `from_value` rather
    /// than rejected ([`AppearanceSettings::legacy_high_contrast`]).
    ///
    /// `prefers-contrast: more` is the *default source* only while this holds
    /// `System`; `Standard` and `High` are the user's explicit answers and always
    /// win. The UI keeps the same answer in a `localStorage` mirror purely so the
    /// first painted frame is right (`ui/src/lib/contrast.ts`) — that mirror is a
    /// cache of this field, never a second opinion.
    pub contrast: ContrastMode,
}

impl AppearanceSettings {
    /// Reads the short-lived boolean `appearance.highContrast` out of a *raw*
    /// settings document, as the contrast stance it meant.
    ///
    /// This is the migration, not the model: the key is read by hand because a
    /// serde `#[serde(alias)]` cannot bridge `bool` -> enum variant, and the
    /// project deliberately ignores unknown keys instead of failing on them
    /// (`removed_global_trust_switch_is_ignored_not_fatal` pins that a stale key
    /// must never be fatal), so the legacy key survives a load and has to be
    /// picked up *after* the document parses — see
    /// [`Settings::from_value`], which applies it only while the parsed value is
    /// still [`ContrastMode::System`]. A document that carries both keys keeps
    /// the canonical `contrast` answer, which is the only one a current build
    /// writes.
    fn legacy_high_contrast(value: &serde_json::Value) -> Option<ContrastMode> {
        value
            .get("appearance")
            .and_then(|appearance| appearance.get("highContrast"))
            .and_then(|flag| flag.as_bool())
            .map(|on| {
                if on {
                    ContrastMode::High
                } else {
                    ContrastMode::System
                }
            })
    }
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        // UI font 13px / compact density are the design baseline (5.2).
        Self {
            theme: ThemeMode::System,
            language: LanguageMode::System,
            font_size: 13,
            ui_scale: 1.0,
            density: Density::Compact,
            contrast: ContrastMode::System,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct GitSettings {
    pub git_path: Option<String>,
    pub auto_fetch_minutes: u32,
    pub auto_fetch_enabled: bool,
    pub update_strategy: UpdateStrategy,
    pub auto_apply_non_conflicting: bool,
    /// 「Push 被拒后自动更新」 (2.11.3 「或设置自动更新」): after a push the remote
    /// refused as non-fast-forward, update with the configured strategy and push
    /// again without asking which history to build.
    ///
    /// Default `false`, deliberately the opposite of the neighbouring
    /// `auto_apply_non_conflicting`: that switch saves a click inside a state the
    /// user opened on purpose, while a rejected push has two recoveries whose
    /// results differ in ways the user cannot undo (a rebase rewrites commits
    /// collaborators may already have fetched; a merge adds a commit). Publishing
    /// that choice has to be opt-in and visible (2.13.1 keeps destructive
    /// defaults off), so the first rejection still shows the panel — and that
    /// panel's 「记住此选择」 is where the user can turn this on for later.
    ///
    /// The policy lives with the document, not the engine: the engine exposes
    /// `pull` and `push` and refuses to decide their order for a human. This
    /// flag and the strategy it uses are read by the push surface that owns the
    /// recovery, which is also where the two guardrails below are enforced.
    ///
    /// What it can never do: run a reset (a rejection arrives while the local
    /// commits are exactly the thing being published), and force (a refusal of a
    /// force push is a disagreement about remote history, not a request to retry
    /// the disagreement).
    pub push_auto_update: bool,
    /// 「先暂存本地变更」 — the default answer of the Update Project dialog's
    /// first checkbox (2.11.3): stash the working tree before the update, restore
    /// it afterwards.
    ///
    /// Default `false`, for the rule D48 closes with: 「凡是用户看不见的拉取，
    /// 就不能取破坏性档位」. Stashing is the destructive tier of an update: it
    /// relocates uncommitted work into a stash entry that is invisible in the
    /// worktree, so a user who forgets it is off can lose track of their own
    /// changes. An update that moves uncommitted work must be a click made in
    /// the dialog, not a remembered default that fires on an auto-update path
    /// nobody is watching. The same rule already keeps `push_auto_update` off
    /// and keeps the `reset` tier out of every invisible pull.
    ///
    /// It is a setting rather than dialog-only state because the user who wants
    /// the IDEA behavior should only have to ask once — globally or for one
    /// repository — and the dialog checkbox stays the per-run escape hatch in
    /// both directions.
    pub update_stash_changes: bool,
    /// 「清理已删除分支」 — the default answer of the Update Project dialog's
    /// second checkbox (2.11.3): after the update, delete local branches whose
    /// remote-tracking branch is gone.
    ///
    /// Default `false`, same rule as `update_stash_changes` and for a stronger
    /// reason: deleting local branches is destructive in the same way a stash
    /// move is, and worse — a stash entry is restorable, a deleted branch may
    /// not be (its only record can be a commit no other ref reaches). D48:
    /// 「能力可以按仓库覆盖，破坏性的那一档永远需要一次看得见的点击」 — the
    /// capability is real and overridable per repository, the destructive tier
    /// needs the visible click.
    pub update_clean_deleted: bool,
    pub protected_branches: Vec<String>,
    /// Global "Run Git hooks" switch (2.11.2), the fallback for every request that leaves
    /// its `run_hooks` field empty.
    ///
    /// Its scope is "the hooks this app's own spawn would fire", and that scope is data, not
    /// prose: [`crate::domain::hooks::HOOK_BEARING_VERBS`] lists every verb measured to fire
    /// hooks *and* to honour `-c core.hooksPath=`, and
    /// [`crate::domain::hooks::HOOK_EXEMPT_VERBS`] lists the measured exceptions. Earlier
    /// text here claimed the setting covered "two places" — the commit lane and `worktree
    /// add` — which was already false when it was written (rebase, merge, cherry-pick,
    /// revert, amend and every sequencer `--continue` also fire hooks; a two-commit
    /// `git rebase` fires six of them, `.tmp/hookpick-1212/out3.log:28`), and the
    /// measurements in `.tmp/hookpick-1212/out*.log` are now
    /// encoded in those two tables instead. The application point is
    /// [`crate::ports::GitWrite::attach_hook_policy`] and its twin on
    /// [`crate::ports::GitSync`], so it is read at spawn time by every open session rather
    /// than only by the lanes that remember to ask; the sync half arrived later and closed
    /// the case where 「运行 Git hooks」 off meant the merge button silenced the repository and
    /// the Update button did not (`.tmp/pullhooks-1212/EVIDENCE.md`).
    ///
    /// Known exemptions, each with its own reason:
    /// - libgit2's own checkout path fires no hook at all (the app's checkout is libgit2),
    ///   so there is nothing here to suppress;
    /// - the sequencer's teardown legs (`--abort`, `reset`, `--quit`, the `--no-commit`
    ///   legs) reach only `post-index-change` and `reference-transaction`, which the option
    ///   does not silence — measured, `HOOK_EXEMPT_VERBS`;
    /// - `clone` fires no hook of the *repository's* — a clone does not copy the source's
    ///   `.git/hooks`, so the `post-checkout` that fires is the user's own template or
    ///   machine-level one, and suppressing it would silence configuration the user chose
    ///   outside this app (`.tmp/clonepush-1212/out5.log` C1/C2/C3);
    /// - `push` is suppressible and deliberately is not: a failing `pre-push` is git's own
    ///   refusal of the push, and with the option the same hook exits 1 while the push lands
    ///   anyway (out5.log P3 against P4) — suppressing it would remove a guard, not a check;
    /// - `git hook run`, which is the deliberate "run this hook" lane, must never receive
    ///   the option;
    /// - signing's `commit-tree -S` is plumbing and takes a separate deadline lane.
    ///
    /// It is deliberately *not* a general "disable hooks" promise — git runs hooks in flows
    /// this app does not spawn at all (a background `gc`, a hook a repository chains to), and
    /// a checkout still applies `.gitattributes` smudge filters. Turning a repository's
    /// code-execution surface off entirely is the trust gate's job (2.13.2), not this
    /// setting's.
    pub run_hooks: bool,
    /// Global "let git watch the worktree" intent (4.4 「结合 git 自身的
    /// `core.fsmonitor` / untracked cache，把 status 从「扫描」变「核对」»).
    ///
    /// The name is deliberately about the observable behaviour rather than the
    /// mechanism: the persisted key outlives whichever watcher git ends up
    /// shipping, and the user-facing promise is "changes show up faster", not
    /// "a daemon runs".
    ///
    /// Default `false` (opt-in), derived in `domain::watchlane::WATCHLANE_BY_DEFAULT`;
    /// the assertion below pins the two together. The reason is measured rather than
    /// assumed: this app's change list is built by the in-process gix lane, which reads
    /// the watcher token and then ignores it, so a daemon started by default would cost
    /// one `git fsmonitor--daemon` process per opened repository — a process that does
    /// not exit by itself — while speeding up only the on-demand 「忽略的文件」 panel.
    /// Someone who opens that panel on very large trees can turn it on; everyone else
    /// keeps the process count at zero. Closing a repository stops a watcher this app
    /// started (`GitRead::stop_watch_lane`) and never one it found running.
    ///
    /// Unlike `run_hooks` this is not a safety switch — an untrusted repository
    /// is refused before any status runs (2.13.2), and the neutralising half
    /// (injecting `core.fsmonitor=false` when this is off) runs regardless of
    /// the value. Flipping it off is a resource decision, not a sandbox.
    pub file_watch: bool,
    /// Global "sign commits" intent (2.9.8 "签名提交", 4.10 "GPG / SSH 提交
    /// 签名通过系统工具完成"). Applied to the router on startup and on every save;
    /// a per-commit `CommitOptionsDto::sign` overrides it for one commit only.
    ///
    /// Default `false` (see `defaults_match_design_baseline`): enabling it would make
    /// the first commit in every repository without a signing key fail, so the switch
    /// has to be an opt-in the user sees rather than a default that breaks the happy
    /// path. This lane writes no git config — `commit.gpgsign` stays untouched, which
    /// is what keeps a repository's own git usage identical after using this app.
    pub sign_commits: bool,
    /// The credential policy (2.11 "凭据策略", open question Q3), live since the
    /// credential prompt landed. `Session` means network commands run with the
    /// helper chain switched off (`-c credential.helper=`) and saves are held in
    /// memory only. `settings_save` and startup push it through
    /// `Router::set_credential_policy`, so the document on disk and the policy
    /// the engine applies move together (600 ms of UI debounce aside).
    pub credential_mode: CredentialMode,
}

impl Default for GitSettings {
    fn default() -> Self {
        Self {
            git_path: None,
            auto_fetch_minutes: DEFAULT_AUTO_FETCH_MINUTES,
            // IDEA enables auto-fetch by default (2.10.5).
            auto_fetch_enabled: true,
            update_strategy: UpdateStrategy::Ask,
            auto_apply_non_conflicting: true,
            push_auto_update: false,
            // Both Update-dialog defaults off: see the destructive-tier rule on
            // the fields (D48) and `defaults_match_design_baseline`.
            update_stash_changes: false,
            update_clean_deleted: false,
            protected_branches: Vec::new(),
            run_hooks: true,
            file_watch: crate::domain::watchlane::WATCHLANE_BY_DEFAULT,
            sign_commits: false,
            credential_mode: CredentialMode::Keyring,
        }
    }
}

impl GitSettings {
    pub fn protected(&self) -> ProtectedBranches {
        ProtectedBranches::new(self.protected_branches.iter().cloned())
    }
}

/// Diff layout preference (2.13.1 Diff "视图模式"). The two renderers share one
/// scroll container and one aligned row model, so switching the mode never
/// changes what is compared, only how the aligned rows are painted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum DiffViewMode {
    /// Two columns, old left / new right (5.4 default).
    Side,
    /// Single column with +/- markers, for long lines and narrow windows.
    Unified,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DiffSettings {
    /// Renderer chosen by the toolbar view-mode menu (5.4).
    pub view_mode: DiffViewMode,
    pub whitespace: WhitespaceStrategySetting,
    pub highlight: HighlightLevel,
    pub context_lines: u8,
    pub show_whitespaces: bool,
    pub show_line_numbers: bool,
    pub show_indent_guides: bool,
    pub soft_wrap: bool,
    pub align_changes: bool,
    /// Path breadcrumb above a diff (DESIGN.md 2.5, D75 缺口一).
    ///
    /// This slot exists because the menu row was already shipped disabled *on the
    /// absence of this field* — D75 forbids the UI from keeping store state the
    /// engine cannot persist, so the toggle could not be wired until the settings
    /// model carried it. Adding it here is the whole unlock: the row is one
    /// `disabled` flag away from working, and a repository can override it through
    /// [`PartialDiffSettings`] like every other diff rendering choice.
    ///
    /// Default **on**: the diff header already shows the full path in one label
    /// (`ag-diff-path`), and a breadcrumb renders the identical information split
    /// into segments, so nothing is added or lost at depth 1 and the only change
    /// is that deep paths become segment-wise readable. The width concern that
    /// would make default-off the safe choice is answered by the renderer's
    /// middle-segment collapse rather than by hiding the feature — the label is
    /// bounded the same way the single-line path was.
    pub show_breadcrumbs: bool,
    /// Collapse the unchanged stretches between hunks into one clickable
    /// placeholder row (DESIGN.md 5.4, D216).
    ///
    /// Purely a rendering choice, like `soft_wrap`: the engine still renders at
    /// `context_lines` and the real diff rows are untouched — the switch only
    /// decides whether the viewer inserts a placeholder over the gaps the hunks
    /// already leave in the data, and a click widens that one gap by re-reading
    /// the same pair at a larger context.
    ///
    /// Default **on** (D220, flipping the D216 first-release opt-in): the shipped
    /// default made the feature invisible — hunk-adjacent diffs looked identical
    /// and users reported the toggle as missing because they never opened the
    /// menu that held it. The gap is pure padding between changes, and IDEA —
    /// the reference this feature was asked for by name — collapses it by
    /// default too; the placeholder row names its line count and expands on one
    /// click, so nothing is hidden *from* the reader, only queued. The toolbar
    /// now carries a visible toggle next to ⚙ for the reader who wants the full
    /// column back, which is what made the opt-in defensible in the first place.
    pub collapse_unchanged: bool,
    /// Color the code itself, not just what changed (DESIGN.md D234).
    ///
    /// A front-end-only layer: the diff data chain is untouched and the
    /// viewer tokenizes each hunk-side with a lazily loaded highlight.js
    /// grammar. The word-level change marks keep the foreground — a syntax
    /// color decorates inside a <mark>, never replaces it — so the two
    /// features compose instead of competing. Default on: an invisible-by-
    /// default feature is the collapse-unchanged mistake (D220) repeating.
    pub syntax_highlighting: bool,
}

impl Default for DiffSettings {
    fn default() -> Self {
        Self {
            view_mode: DiffViewMode::Side,
            whitespace: WhitespaceStrategySetting::DoNotIgnore,
            highlight: HighlightLevel::Words,
            context_lines: DEFAULT_CONTEXT_LINES,
            show_whitespaces: false,
            show_line_numbers: true,
            show_indent_guides: false,
            // Q4: soft wrap ships on — a long line is a reading case, not an
            // exception, and an opt-in hides the feature from the reader who
            // needs it. An explicit stored `false` still wins because this is
            // only the fallback for a missing field (`PartialDiffSettings` keeps
            // `Option<bool>` presence).
            soft_wrap: true,
            align_changes: true,
            show_breadcrumbs: true,
            collapse_unchanged: true,
            syntax_highlighting: true,
        }
    }
}

/// Wire-friendly mirror of the domain whitespace strategy (settings file must
/// stay stable even if the viewer changes its internal representation).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum WhitespaceStrategySetting {
    DoNotIgnore,
    TrimWhitespaces,
    IgnoreWhitespaces,
    IgnoreWhitespacesAndEmptyLines,
    IgnoreFormatting,
}

impl From<WhitespaceStrategySetting> for WhitespaceStrategy {
    fn from(value: WhitespaceStrategySetting) -> Self {
        match value {
            WhitespaceStrategySetting::DoNotIgnore => WhitespaceStrategy::DoNotIgnore,
            WhitespaceStrategySetting::TrimWhitespaces => WhitespaceStrategy::TrimWhitespaces,
            WhitespaceStrategySetting::IgnoreWhitespaces => WhitespaceStrategy::IgnoreWhitespaces,
            WhitespaceStrategySetting::IgnoreWhitespacesAndEmptyLines => {
                WhitespaceStrategy::IgnoreWhitespacesAndEmptyLines
            }
            WhitespaceStrategySetting::IgnoreFormatting => WhitespaceStrategy::IgnoreFormatting,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolSettings {
    /// Templates use `{file}` / `{line}`; executed as argument arrays, never
    /// through a shell (4.10).
    pub external_editor: Option<String>,
    pub diff_tool: Option<String>,
    pub merge_tool: Option<String>,
    pub terminal: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct BehaviorSettings {
    pub confirm_dangerous_actions: bool,
    pub double_click: DoubleClickAction,
    pub restore_diff_tabs: u8,
    /// Reopen the repositories of the previous session (2.13.3). On by default
    /// because DESIGN.md 2.13.3 makes the session continuous; switchable because
    /// a shared or CI machine must not re-open somebody else's checkouts.
    pub restore_session: bool,
    /// Repositories reopened at startup, newest tab first (2.13.3).
    pub restore_open_tabs: u8,
    /// Open repository tabs before the suspension ledger evicts (DESIGN.md 4.7,
    /// 「默认最多 10 个仓库标签」). The number the engine counts against
    /// ([`MAX_OPEN_REPOS`](crate::app::suspension::MAX_OPEN_REPOS) is this value's
    /// default), applied at startup and on every save.
    ///
    /// `default =` instead of the struct-level fallback: a settings.json saved
    /// *before* this key existed would otherwise get serde's zero for the
    /// missing field, and zero tabs is a semantically wrong read of "you never
    /// chose" -- exactly the trap `MAX_RESTORE_TABS` documents. A fn because the
    /// default is a `usize`-sourced constant this `u8` field borrows.
    #[serde(default = "default_max_open_repos")]
    pub max_open_repos: u8,
    /// The pre-commit line-ending guard (DESIGN.md 2.10.4 「CRLF 警告」, 2.10.5
    /// 「相同；设置可关闭」). Three states on purpose:
    ///
    /// * `None` — follow the repository: the gate runs and reports what git's own
    ///   `core.autocrlf` / `.gitattributes` / `core.safecrlf` imply, which is silent
    ///   where git is silent. This is the default, so a settings.json written before
    ///   the key existed reads back as "the user never chose", which is exactly the
    ///   right meaning for `Option<bool>` here — unlike `max_open_repos`, where
    ///   serde's zero would have been a wrong answer.
    /// * `Some(true)` — always evaluate and always show the dialog when something is
    ///   lossy, even in a repository whose `core.safecrlf` is off. For a user who
    ///   works across repositories with inconsistent configuration and wants the
    ///   question asked everywhere.
    /// * `Some(false)` — never ask. DESIGN.md 2.10.5 lists 「设置可关闭」 as the
    ///   explicit escape hatch; the engine skips the content read entirely rather
    ///   than computing a verdict it has been told to hide.
    ///
    /// Deliberately *not* a writer for `core.safecrlf`: that key belongs to the
    /// repository and is shared with everyone who clones it, so editing it behind the
    /// user's back would change their collaborators' behaviour from a local UI switch.
    /// See [`crate::app::eol::resolve_policy`] for how the three states combine with
    /// the repository's own config.
    pub crlf_guard: Option<bool>,
    /// The pre-commit disk-space advisory (DESIGN.md 2.10.3 「磁盘空间 / 权限不足 |
    /// 写操作 | 预检提示，避免半途失败」, D119).
    ///
    /// A plain `bool` rather than the `Option<bool>` of [`Self::crlf_guard`] directly
    /// above, and the difference is the point: `crlf_guard` needs three states because
    /// there is a *repository* setting (`core.safecrlf`) whose value 「跟随仓库」 has to
    /// mean, while no git configuration decides how much free space a volume has. A
    /// third state here would therefore be indistinguishable from `Some(true)` — a
    /// setting the user can set to a value that changes nothing. Two states, both of
    /// which do something, is the honest shape.
    ///
    /// Default on. The asymmetry is what chooses it: a false warning costs one click on
    /// a dialog whose primary button commits anyway, while a missed warning costs a
    /// commit that dies partway through with a half-written object store — the failure
    /// DESIGN.md names. The estimate is also deliberately an overestimate for a
    /// many-small-file commit (see [`crate::domain::space`]), so "needed more than there
    /// is" on such a commit means the volume is already close to full.
    ///
    /// Off means the engine skips the path stat walk and the volume probe entirely, not
    /// that it computes a verdict and hides it — the same posture as `crlf_guard`'s
    /// `Some(false)`.
    pub space_guard: bool,
}

fn default_max_open_repos() -> u8 {
    DEFAULT_MAX_OPEN_REPOS
}

impl Default for BehaviorSettings {
    fn default() -> Self {
        Self {
            confirm_dangerous_actions: true,
            double_click: DoubleClickAction::ShowDiff,
            restore_diff_tabs: DEFAULT_RESTORE_DIFF_TABS,
            restore_session: true,
            restore_open_tabs: MAX_RESTORE_TABS,
            max_open_repos: DEFAULT_MAX_OPEN_REPOS,
            crlf_guard: None,
            space_guard: true,
        }
    }
}

/// How often the app may ask its endpoint whether a newer build exists
/// (DESIGN.md 4.11 「启动时静默检查更新（可关）」).
///
/// Three states where the spec asks for a switch, because 「可关」 conflates two
/// different intents that need different behaviour:
///
/// * [`Automatic`](Self::Automatic) — check on the startup cadence
///   ([`CHECK_THROTTLE_SECS`](crate::domain::appupdate::CHECK_THROTTLE_SECS)).
/// * [`ManualOnly`](Self::ManualOnly) — 「别自己打电话回家，但我按按钮时要能用」.
///   This is the answer for a machine that must not emit background traffic
///   (air-gapped, metered, monitored) while still wanting security patches.
///   A boolean cannot express it, and without it such a user must choose between
///   telemetry they refused and updates they cannot get.
/// * [`Disabled`](Self::Disabled) — no background traffic and no offer; the panel
///   still says which version is running so the version number is never hidden.
///
/// Narrowing is the only direction this document can move the lane: the endpoints
/// and the signing key are build inputs, so a settings file can close the channel
/// but never open or redirect one (see `crate::domain::appupdate`'s header).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum SoftwareUpdateCheck {
    #[default]
    Automatic,
    ManualOnly,
    Disabled,
}

impl From<SoftwareUpdateCheck> for crate::domain::appupdate::CheckPolicy {
    /// The one mapping from the stored setting to the gate's policy; placed where
    /// the variants are declared so a new arm fails to compile here.
    fn from(value: SoftwareUpdateCheck) -> Self {
        match value {
            SoftwareUpdateCheck::Automatic => Self::Automatic,
            SoftwareUpdateCheck::ManualOnly => Self::ManualOnly,
            SoftwareUpdateCheck::Disabled => Self::Disabled,
        }
    }
}

/// Which releases this installation accepts (DESIGN.md 4.11 「stable / beta 通道」).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum SoftwareUpdateChannel {
    /// Only final releases. Default: a Git client is a daily driver, and a beta
    /// that corrupts a working tree costs more than the feature it was testing.
    #[default]
    Stable,
    /// Pre-releases too, for users who opt into earlier feedback.
    Beta,
}

impl From<SoftwareUpdateChannel> for crate::domain::appupdate::Channel {
    fn from(value: SoftwareUpdateChannel) -> Self {
        match value {
            SoftwareUpdateChannel::Stable => Self::Stable,
            SoftwareUpdateChannel::Beta => Self::Beta,
        }
    }
}

/// Software-update preferences (DESIGN.md 4.11 「更新与集成」).
///
/// Kept separate from [`GitSettings`]'s `update_strategy`, which is the *repository*
/// Update dialog — two different words for "update" in the same product, and one
/// struct each is what keeps the settings page from offering to rebase a repository
/// when the user meant to upgrade the app.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct SoftwareUpdateSettings {
    pub check: SoftwareUpdateCheck,
    pub channel: SoftwareUpdateChannel,
    /// 「跳过此版本」 (4.11). The exact version the user declined, not a boolean:
    /// dismissal must survive a new release *and* must not hide a security patch
    /// published on the line the user skipped. Stored normalized — see
    /// [`normalize`](Settings::normalize) — so a republish under a new build tag
    /// stays dismissed ([`normalize_version`](crate::domain::appupdate::normalize_version)).
    pub dismissed_version: Option<String>,
}

/// Per-repository overrides. Only user-facing, repo-specific settings exist
/// here; process-wide settings stay global (2.13.1).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct RepositoryOverrides {
    pub theme: Option<ThemeMode>,
    /// Explicit trust decision for a repository with executable config/hooks
    /// (2.13.2). `None` means "not decided" and opens restricted.
    pub trusted: Option<bool>,
    pub update_strategy: Option<UpdateStrategy>,
    /// Per-repository 「Push 被拒后自动更新」 (2.11.3). A repository that rebase-merges
    /// onto a shared branch is exactly where the user may want the recovery to run
    /// unattended — or exactly where they never want it again — so the switch
    /// belongs to the same override record as the strategy it consumes.
    pub push_auto_update: Option<bool>,
    /// Per-repository default for the Update dialog's 「先暂存本地变更」. Lives in
    /// this record for the reason on the global field: a repository where the
    /// user always parks work before updating should say so once. Presence means
    /// overridden (see the record-level doc), including when the value happens to
    /// match the global — the destructive tier keeps its 恢复全局 marker.
    pub update_stash_changes: Option<bool>,
    /// Per-repository default for the Update dialog's 「清理已删除分支」. The
    /// capability is overridable per repository; D48 keeps the destructive tier
    /// itself behind the dialog click, which is why the global default stays off.
    pub update_clean_deleted: Option<bool>,
    pub protected_branches: Option<Vec<String>>,
    pub diff: Option<PartialDiffSettings>,
    pub ui_scale: Option<f32>,
}

/// "Overridden" means the key is *present* in this record, not that its value
/// differs from the global one (2.13.1 "已覆盖" 标记). The marker mirrors the
/// user's action -- setting a value *is* the action, whatever the value -- so
/// every present key deserves a visible 恢复全局. Comparing against the global
/// would silently hide entries that were set intentionally before the global
/// moved elsewhere, and `effective()` would keep honoring them invisibly.
///
/// The `diff` block counts as overridden by presence alone: the settings layer
/// exposes it as the unit a repository deviates its diff rendering with, and
/// [`effective`](Settings::effective) honors every key inside it.
///
/// `trusted` is excluded on purpose: trust is a per-repository *security*
/// decision with its own row in the Git tab (2.13.2), not a preference
/// override the panel offers to restore.
impl RepositoryOverrides {
    pub fn is_empty(&self) -> bool {
        self.theme.is_none()
            && self.update_strategy.is_none()
            && self.push_auto_update.is_none()
            && self.update_stash_changes.is_none()
            && self.update_clean_deleted.is_none()
            && self.protected_branches.is_none()
            && self.ui_scale.is_none()
            && self.diff.is_none()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct PartialDiffSettings {
    pub view_mode: Option<DiffViewMode>,
    pub whitespace: Option<WhitespaceStrategySetting>,
    pub highlight: Option<HighlightLevel>,
    pub context_lines: Option<u8>,
    pub show_whitespaces: Option<bool>,
    pub show_line_numbers: Option<bool>,
    pub show_indent_guides: Option<bool>,
    pub soft_wrap: Option<bool>,
    pub align_changes: Option<bool>,
    pub show_breadcrumbs: Option<bool>,
    pub collapse_unchanged: Option<bool>,
    pub syntax_highlighting: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub schema_version: u32,
    pub appearance: AppearanceSettings,
    pub git: GitSettings,
    pub diff: DiffSettings,
    pub tools: ToolSettings,
    pub behavior: BehaviorSettings,
    /// The app's own updates, as distinct from a repository's (4.11).
    pub software_update: SoftwareUpdateSettings,
    /// Key = repository absolute path (same identity as RepoId).
    pub repositories: BTreeMap<String, RepositoryOverrides>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            appearance: AppearanceSettings::default(),
            git: GitSettings::default(),
            diff: DiffSettings::default(),
            tools: ToolSettings::default(),
            behavior: BehaviorSettings::default(),
            software_update: SoftwareUpdateSettings::default(),
            repositories: BTreeMap::new(),
        }
    }
}

/// Concrete view after applying repository overrides.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectiveSettings {
    pub appearance: AppearanceSettings,
    pub git: GitSettings,
    pub diff: DiffSettings,
    pub behavior: BehaviorSettings,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsIssue {
    pub field: &'static str,
    pub message_key: &'static str,
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("settings.future_schema")]
    FutureSchema { found: u32 },
    #[error("settings.parse: {0}")]
    Parse(String),
}

impl SettingsError {
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::FutureSchema { .. } => "settings.future_schema",
            Self::Parse(_) => "settings.parse",
        }
    }
}

impl Settings {
    pub fn load(json: &str) -> Result<Self, SettingsError> {
        let value: serde_json::Value =
            serde_json::from_str(json).map_err(|error| SettingsError::Parse(error.to_string()))?;
        Self::from_value(value)
    }

    /// Migration entry point. v1 is the first shipped schema; a future schema is
    /// rejected instead of being silently truncated (cache rules, 4.12.4).
    pub fn from_value(mut value: serde_json::Value) -> Result<Self, SettingsError> {
        let found = value
            .get("schemaVersion")
            .and_then(|version| version.as_u64())
            .unwrap_or(SETTINGS_SCHEMA_VERSION as u64) as u32;
        if found > SETTINGS_SCHEMA_VERSION {
            return Err(SettingsError::FutureSchema { found });
        }
        // Legacy key replay (contrast bool -> enum), read before the document is
        // consumed by the parse. Deliberately applied *after* the parse rather
        // than as a serde alias: unknown keys are tolerated by design
        // (`removed_global_trust_switch_is_ignored_not_fatal`), so an old
        // document loads fine and its stale key has to be honoured here or the
        // user silently loses a choice they can still see in the file.
        let legacy_contrast = AppearanceSettings::legacy_high_contrast(&value);
        let mut settings: Settings = serde_json::from_value(value.take())
            .map_err(|error| SettingsError::Parse(error.to_string()))?;
        // Gated on the parsed value being untouched, so a document carrying both
        // spellings answers with `contrast` — the only one a current build writes.
        if settings.appearance.contrast == ContrastMode::System {
            if let Some(legacy) = legacy_contrast {
                settings.appearance.contrast = legacy;
            }
        }
        settings.schema_version = SETTINGS_SCHEMA_VERSION;
        settings.normalize();
        Ok(settings)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into())
    }

    pub fn effective(&self, repository: Option<&str>) -> EffectiveSettings {
        let mut appearance = self.appearance.clone();
        let mut git = self.git.clone();
        let mut diff = self.diff.clone();
        let behavior = self.behavior.clone();
        if let Some(repository) = repository {
            if let Some(overrides) = self.repositories.get(repository) {
                if let Some(theme) = overrides.theme {
                    appearance.theme = theme;
                }
                if let Some(scale) = overrides.ui_scale {
                    appearance.ui_scale = clamp_scale(scale);
                }
                if let Some(strategy) = overrides.update_strategy {
                    git.update_strategy = strategy;
                }
                if let Some(auto_update) = overrides.push_auto_update {
                    git.push_auto_update = auto_update;
                }
                if let Some(stash) = overrides.update_stash_changes {
                    git.update_stash_changes = stash;
                }
                if let Some(clean) = overrides.update_clean_deleted {
                    git.update_clean_deleted = clean;
                }
                if let Some(protected) = &overrides.protected_branches {
                    git.protected_branches = protected.clone();
                }
                if let Some(partial) = &overrides.diff {
                    partial.apply(&mut diff);
                }
            }
        }
        EffectiveSettings {
            appearance,
            git,
            diff,
            behavior,
        }
    }

    /// Clamps user-editable numeric ranges. Called on load and after any UI
    /// update; out-of-range values are corrected instead of breaking the app.
    pub fn normalize(&mut self) {
        self.appearance.ui_scale = clamp_scale(self.appearance.ui_scale);
        self.appearance.font_size = self
            .appearance
            .font_size
            .clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
        self.git.auto_fetch_minutes = self.git.auto_fetch_minutes.clamp(1, MAX_AUTO_FETCH_MINUTES);
        self.diff.context_lines = self
            .diff
            .context_lines
            .clamp(CONTEXT_LINES_MIN, CONTEXT_LINES_MAX);
        self.behavior.restore_diff_tabs = self
            .behavior
            .restore_diff_tabs
            .min(DEFAULT_RESTORE_DIFF_TABS);
        self.behavior.restore_open_tabs = self.behavior.restore_open_tabs.min(MAX_RESTORE_TABS);
        self.behavior.max_open_repos = self
            .behavior
            .max_open_repos
            .clamp(MAX_OPEN_REPOS_MIN, MAX_OPEN_REPOS_MAX);
        // The dismissal key is stored normalized so a republish of the same
        // version under a new build tag cannot re-offer an update the user already
        // declined. A value this build cannot parse is left verbatim rather than
        // dropped: dismissal is matched by equality, so an unparsable key simply
        // never matches, whereas deleting it would silently resurrect a banner the
        // user dismissed — a settings save must never *increase* interruption.
        if let Some(raw) = self.software_update.dismissed_version.as_deref() {
            self.software_update.dismissed_version = Some(
                crate::domain::appupdate::normalize_version(raw).unwrap_or_else(|| raw.to_string()),
            );
        }
        for overrides in self.repositories.values_mut() {
            if let Some(scale) = overrides.ui_scale {
                overrides.ui_scale = Some(clamp_scale(scale));
            }
            if let Some(diff) = overrides.diff.as_mut() {
                if let Some(lines) = diff.context_lines {
                    diff.context_lines = Some(lines.clamp(CONTEXT_LINES_MIN, CONTEXT_LINES_MAX));
                }
            }
        }
    }

    pub fn issues(&self) -> Vec<SettingsIssue> {
        let mut issues = Vec::new();
        if !(ZOOM_MIN..=ZOOM_MAX).contains(&self.appearance.ui_scale) {
            issues.push(SettingsIssue {
                field: "appearance.uiScale",
                message_key: "settings.zoom_range",
            });
        }
        if !(CONTEXT_LINES_MIN..=CONTEXT_LINES_MAX).contains(&self.diff.context_lines) {
            issues.push(SettingsIssue {
                field: "diff.contextLines",
                message_key: "settings.context_range",
            });
        }
        issues
    }

    pub fn set_override(&mut self, repository: &str, overrides: RepositoryOverrides) {
        self.repositories.insert(repository.to_string(), overrides);
    }

    /// The per-repository protection lists the engine has to enforce (2.13.1
    /// 作用域 + 2.10.4 受保护分支), as `(repository path, patterns)` in the document
    /// map's own order (a `BTreeMap`, so sorted by path -- stable output for a stable
    /// document, which is what makes the vector comparable in tests and loggable).
    /// Repositories that carry no `protectedBranches` key are *omitted* rather than
    /// mapped to an empty list: "no override" and "override that protects nothing" are
    /// different answers, and the second must win when the user chose it (see
    /// [`RepositoryOverrides`]'s presence rule).
    ///
    /// This is the settings document's only per-repository *git* answer that the
    /// engine enforces itself; the rest of `effective` is either rendering the UI
    /// resolves for itself (diff, appearance) or process-wide policy that cannot be
    /// scoped per tab (git path, credential policy, hooks).
    pub fn repository_protected_branches(&self) -> Vec<(String, ProtectedBranches)> {
        self.repositories
            .iter()
            .filter_map(|(path, overrides)| {
                overrides.protected_branches.as_ref().map(|patterns| {
                    (
                        path.clone(),
                        ProtectedBranches::new(patterns.iter().cloned()),
                    )
                })
            })
            .collect()
    }

    /// Every trust decision the document actually carries, as `(repository path,
    /// decision)`. Both directions are returned, because the engine's authority is a
    /// *complete replacement* of the trusted set: a repository the user unchecked must
    /// be told to stop, and a filter on `Some(true)` would silently leave it running
    /// hooks (2.13.2). Repositories with `trusted: None` are omitted — "not decided"
    /// is not a decision, and the per-repository audit answers that one (a repository
    /// without executable config needs no trust at all, and one with it opens
    /// restricted), so the engine must not see either case in this list.
    ///
    /// The order is the document map's own (a `BTreeMap`, sorted by path), which is
    /// what makes the vector comparable in tests and stable in logs — same rule as
    /// [`Settings::repository_protected_branches`].
    pub fn repository_trust_decisions(&self) -> Vec<(String, bool)> {
        self.repositories
            .iter()
            .filter_map(|(path, overrides)| {
                overrides.trusted.map(|trusted| (path.clone(), trusted))
            })
            .collect()
    }

    pub fn reset_repository(&mut self, repository: &str) {
        self.repositories.remove(repository);
    }

    /// Whether the repository record carries any preference override at all
    /// (2.13.1 已覆盖标记). Presence-based for the same reason as
    /// [`RepositoryOverrides::is_empty`]; trust does not count.
    pub fn has_any_override(&self, repository: &str) -> bool {
        self.repositories
            .get(repository)
            .is_some_and(|overrides| !overrides.is_empty())
    }

    pub fn reset_all(&mut self) {
        *self = Self::default();
    }
}

impl PartialDiffSettings {
    fn apply(&self, diff: &mut DiffSettings) {
        if let Some(value) = self.view_mode {
            diff.view_mode = value;
        }
        if let Some(value) = self.whitespace {
            diff.whitespace = value;
        }
        if let Some(value) = self.highlight {
            diff.highlight = value;
        }
        if let Some(value) = self.context_lines {
            diff.context_lines = value;
        }
        if let Some(value) = self.show_whitespaces {
            diff.show_whitespaces = value;
        }
        if let Some(value) = self.show_line_numbers {
            diff.show_line_numbers = value;
        }
        if let Some(value) = self.show_indent_guides {
            diff.show_indent_guides = value;
        }
        if let Some(value) = self.soft_wrap {
            diff.soft_wrap = value;
        }
        if let Some(value) = self.align_changes {
            diff.align_changes = value;
        }
        if let Some(value) = self.show_breadcrumbs {
            diff.show_breadcrumbs = value;
        }
        if let Some(value) = self.collapse_unchanged {
            diff.collapse_unchanged = value;
        }
        if let Some(value) = self.syntax_highlighting {
            diff.syntax_highlighting = value;
        }
    }
}

fn clamp_scale(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(ZOOM_MIN, ZOOM_MAX)
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_design_baseline() {
        let settings = Settings::default();
        assert_eq!(settings.schema_version, SETTINGS_SCHEMA_VERSION);
        assert_eq!(settings.appearance.theme, ThemeMode::System);
        assert_eq!(settings.appearance.font_size, 13);
        assert_eq!(settings.appearance.density, Density::Compact);
        assert_eq!(settings.git.auto_fetch_minutes, 20);
        assert!(settings.git.auto_fetch_enabled);
        assert_eq!(settings.git.update_strategy, UpdateStrategy::Ask);
        assert!(settings.git.auto_apply_non_conflicting);
        // 2.11.3 「或设置自动更新」 ships off: the two recoveries behind this switch
        // differ in ways the user cannot undo, so the first rejection has to show
        // the panel and the user has to turn the shortcut on themselves.
        assert!(!settings.git.push_auto_update);
        // Same D48 rule for the two Update-dialog defaults: stashing relocates
        // uncommitted work into an entry the worktree no longer shows, and deleting
        // local branches can destroy the only record of a commit. Both tiers need
        // the click in the dialog until the user asks for them once, globally or per
        // repository.
        assert!(!settings.git.update_stash_changes);
        assert!(!settings.git.update_clean_deleted);
        // Reserved-for-M5+ defaults: signing by default would fail every repository
        // without a signing key, and Keyring keeps git's own helper chain (4.10
        // "凭据优先级: Git credential helper -> 系统 keyring -> 本次输入").
        assert!(!settings.git.sign_commits);
        assert_eq!(settings.git.credential_mode, CredentialMode::Keyring);
        // 2.11.2 「提交默认运行 `.git/hooks`」: the document's default and the engine's
        // baseline are one fact with two owners, and this is the direction layering allows
        // the check to run — settings reads domain, never the other way (4.12.2).
        assert_eq!(
            settings.git.run_hooks,
            crate::domain::hooks::HOOKS_RUN_BY_DEFAULT
        );
        // 4.4 「结合 git 自身的 core.fsmonitor」: same one-fact-two-owners rule as the
        // hooks line above, and the same reason the measurement lives in domain — the
        // default is derived from the probe numbers, not from taste.
        assert_eq!(
            settings.git.file_watch,
            crate::domain::watchlane::WATCHLANE_BY_DEFAULT
        );
        assert_eq!(settings.diff.view_mode, DiffViewMode::Side);
        assert_eq!(settings.diff.context_lines, 3);
        assert!(settings.diff.show_line_numbers);
        // D220: gap collapsing ships on — the D216 opt-in hid the feature so
        // completely that its first user report was "where is it?". See the
        // field document on `DiffSettings::collapse_unchanged`.
        assert!(settings.diff.collapse_unchanged);
        // Q4: soft wrap is on by default too — a long line is the ordinary
        // reading case in a diff, and the menu toggle is how a reader opts out.
        assert!(settings.diff.soft_wrap);
        assert_eq!(settings.behavior.restore_diff_tabs, 5);
        assert!(settings.behavior.confirm_dangerous_actions);
        // 2.13.3 makes the session continuous, so a first run restores it.
        assert!(settings.behavior.restore_session);
        assert_eq!(settings.behavior.restore_open_tabs, MAX_RESTORE_TABS);
        // 4.7 「默认最多 10 个仓库标签」: the setting ships at the engine default.
        assert_eq!(
            settings.behavior.max_open_repos,
            crate::app::suspension::MAX_OPEN_REPOS as u8
        );
        // D119: the disk advisory ships on, the CRLF guard ships as "follow the
        // repository". The two defaults differ because the two guards fail differently
        // — see the field documents on `BehaviorSettings`.
        assert!(settings.behavior.space_guard);
        assert_eq!(settings.behavior.crlf_guard, None);
    }

    /// A `settings.json` written before 2.13.3 existed must keep the documented
    /// defaults rather than the per-field zero values: serde fills missing
    /// fields from `Default::default()` of the whole struct, and a `u8` field
    /// would otherwise silently mean "restore nothing".
    #[test]
    fn missing_behavior_fields_keep_struct_defaults() {
        let settings = Settings::load(r#"{"behavior":{"doubleClick":"open_source"}}"#)
            .expect("load pre-session settings");
        assert!(settings.behavior.restore_session);
        assert_eq!(settings.behavior.restore_open_tabs, MAX_RESTORE_TABS);
        assert_eq!(
            settings.behavior.restore_diff_tabs,
            DEFAULT_RESTORE_DIFF_TABS
        );
        assert_eq!(
            settings.behavior.double_click,
            DoubleClickAction::OpenSource
        );
        assert_eq!(settings.behavior.max_open_repos, DEFAULT_MAX_OPEN_REPOS);
    }

    /// Q4: soft wrap ships on, and being absent from an existing settings.json
    /// must mean the new default rather than `false` — serde fills a missing
    /// field from `DiffSettings::default`. A stored `false` is an explicit
    /// choice and has to survive both the load and a repository override that
    /// sets either direction; `PartialDiffSettings.soft_wrap` is `Option<bool>`
    /// precisely so `false` is distinguishable from "not set".
    #[test]
    fn soft_wrap_defaults_on_but_explicit_false_survives() {
        assert!(Settings::default().diff.soft_wrap);
        // No diff block at all, and a diff block missing the key: both are a
        // pre-Q4 document and both have to read as the new default.
        assert!(Settings::load("{}").unwrap().diff.soft_wrap);
        assert!(Settings::load(r#"{"diff":{}}"#).unwrap().diff.soft_wrap);
        let off = Settings::load(r#"{"diff":{"softWrap":false}}"#).unwrap();
        assert!(
            !off.diff.soft_wrap,
            "an explicit false must not be overwritten by the new default"
        );
        // Round trip: the written document still carries the explicit false.
        let reloaded = Settings::load(&off.to_json()).unwrap();
        assert!(!reloaded.diff.soft_wrap);
        // Repository override in the opposite direction: Some(false) beats the
        // global true, and an absent key keeps the global.
        let mut settings = Settings::default();
        settings.set_override(
            "C:/repo",
            RepositoryOverrides {
                diff: Some(PartialDiffSettings {
                    soft_wrap: Some(false),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        assert!(!settings.effective(Some("C:/repo")).diff.soft_wrap);
        assert!(settings.effective(Some("C:/other")).diff.soft_wrap);
        assert!(settings.diff.soft_wrap);
    }

    #[test]
    fn json_roundtrip_uses_camel_case() {
        let settings = Settings::default();
        let json = settings.to_json();
        assert!(json.contains("\"schemaVersion\""));
        assert!(json.contains("\"autoFetchMinutes\""));
        assert!(json.contains("\"updateStashChanges\""));
        assert!(json.contains("\"updateCleanDeleted\""));
        assert!(json.contains("\"viewMode\""));
        assert!(json.contains("\"maxOpenRepos\""));
        let loaded = Settings::load(&json).unwrap();
        assert_eq!(loaded, settings);
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let settings = Settings::load("{\"appearance\":{\"theme\":\"dark\"}}").unwrap();
        assert_eq!(settings.appearance.theme, ThemeMode::Dark);
        assert_eq!(settings.appearance.font_size, 13);
        assert_eq!(settings.git.auto_fetch_minutes, 20);
    }

    /// A `settings.json` written before O6 shipped carries no contrast key at
    /// all. The container-level `default` (the contract
    /// `missing_fields_fall_back_to_defaults` pins) fills [`ContrastMode::System`]
    /// = "the user never chose", so every existing user's document keeps loading
    /// *and* keeps following the OS. That matters twice over: a rejected parse is
    /// not a silent reset (`settings_load` returns `ApiError` and writes nothing
    /// back, so the settings panel shows 「settings.parse」 until the file is
    /// fixed by hand — see the field doc on [`AppearanceSettings::contrast`]), and
    /// a wrong *default* would be worse than a crash because it is invisible:
    /// shipping `Standard` here would quietly disable high contrast for the exact
    /// users whose OS is asking for it.
    #[test]
    fn pre_high_contrast_settings_json_follows_the_system() {
        let settings =
            Settings::load(r#"{"appearance":{"theme":"dark","density":"compact"}}"#).unwrap();
        assert_eq!(settings.appearance.contrast, ContrastMode::System);
        // `System` is not an answer of its own: it defers to the OS, which is the
        // whole reason it is a variant rather than a boolean default.
        assert!(settings.appearance.contrast.is_high(true));
        assert!(!settings.appearance.contrast.is_high(false));
        assert_eq!(settings.appearance.theme, ThemeMode::Dark);
    }

    /// All three stances round-trip through the document. `standard` is the one
    /// that cannot be expressed as a boolean and is therefore the point of this
    /// schema: it is an explicit refusal, distinct from "never chose", and the UI
    /// must be able to persist it or a `prefers-contrast: more` machine would put
    /// high contrast back on at next launch.
    #[test]
    fn every_contrast_stance_roundtrips() {
        for (mode, key) in [
            (ContrastMode::System, "\"system\""),
            (ContrastMode::Standard, "\"standard\""),
            (ContrastMode::High, "\"high\""),
        ] {
            let mut settings = Settings::default();
            settings.appearance.contrast = mode;
            let json = settings.to_json();
            assert!(
                json.contains(&format!("\"contrast\": {key}")),
                "{mode:?} did not serialize as {key}: {json}"
            );
            let loaded = Settings::load(&json).unwrap();
            assert_eq!(loaded.appearance.contrast, mode);
            assert_eq!(loaded, settings, "{mode:?} round-trip changed the document");
        }
    }

    /// An explicit stance ignores the OS: this is the two rows a boolean default
    /// gets wrong, pinned on the engine's own resolution helper so a UI/engine
    /// drift in `ui/src/lib/contrast.ts`'s `resolveContrast` has a second
    /// witness.
    #[test]
    fn explicit_contrast_beats_the_system_preference() {
        assert!(ContrastMode::High.is_high(false));
        assert!(!ContrastMode::Standard.is_high(true));
    }

    /// The boolean form lived in released builds for a short time; a document
    /// carrying it must load *and* keep its meaning. `"highContrast": true` can
    /// only have come from a user who pressed the switch, so it means `High`;
    /// `false` was that build's "never chose / pressed standard" collapse — the
    /// ambiguity this schema removes — and is read as the benign `System`, which
    /// is the choice nobody loses: an OS asking for more contrast gets it, and one
    /// that is silent stays standard.
    #[test]
    fn legacy_boolean_high_contrast_is_migrated_not_rejected() {
        let on = Settings::load(r#"{"appearance":{"theme":"dark","highContrast":true}}"#).unwrap();
        assert_eq!(on.appearance.contrast, ContrastMode::High);
        assert_eq!(on.appearance.theme, ThemeMode::Dark);

        let off = Settings::load(r#"{"appearance":{"highContrast":false}}"#).unwrap();
        assert_eq!(off.appearance.contrast, ContrastMode::System);

        // A non-boolean under the legacy key is not a choice either way — the key
        // is ignored like any other stale one (see the field doc on
        // `Settings::from_value`), never a parse failure.
        let junk = Settings::load(r#"{"appearance":{"highContrast":"yes"}}"#).unwrap();
        assert_eq!(junk.appearance.contrast, ContrastMode::System);
    }

    /// After a migration the next save writes only the canonical key, so the
    /// legacy spelling leaves the document instead of accumulating in it. A
    /// document carrying both spellings is ambiguous on disk and answers with
    /// `contrast`, because that is the only key a current build writes.
    #[test]
    fn migration_writes_the_canonical_key_and_drops_the_legacy_one() {
        let migrated = Settings::load(r#"{"appearance":{"highContrast":true}}"#).unwrap();
        let json = migrated.to_json();
        assert!(json.contains("\"contrast\": \"high\""));
        assert!(
            !json.contains("highContrast"),
            "legacy key survived a save: {json}"
        );

        let both = Settings::load(r#"{"appearance":{"highContrast":true,"contrast":"standard"}}"#)
            .unwrap();
        assert_eq!(both.appearance.contrast, ContrastMode::Standard);
    }

    /// Trust is a per-repository decision (D11 / D22). The schema once carried a
    /// global "trust untrusted repositories" kill-switch that nothing read; a
    /// hand-edited settings.json must not resurrect it, and must still load.
    #[test]
    fn removed_global_trust_switch_is_ignored_not_fatal() {
        let settings = Settings::load(r#"{"git":{"trustUntrustedRepositories":true}}"#).unwrap();
        assert_eq!(settings, Settings::default());
    }

    /// The scroll-synchronisation switch was removed rather than shipped as a
    /// control with no effect: both renderers share one scroll container, so the
    /// columns are always in step and the toggle could never be observed. Its
    /// persisted value must be ignored, not fatal, and must not resurrect a field
    /// the UI no longer renders (same policy as the trust switch above).
    #[test]
    fn removed_scroll_switch_is_ignored_not_fatal() {
        let settings =
            Settings::load(r#"{"diff":{"syncScroll":false,"viewMode":"unified"}}"#).unwrap();
        assert_eq!(settings.diff.view_mode, DiffViewMode::Unified);
        let defaults = Settings {
            diff: DiffSettings {
                view_mode: DiffViewMode::Unified,
                ..DiffSettings::default()
            },
            ..Settings::default()
        };
        assert_eq!(settings, defaults);
    }

    #[test]
    fn reserved_m5_fields_survive_roundtrip() {
        let mut settings = Settings::default();
        settings.git.sign_commits = true;
        settings.git.credential_mode = CredentialMode::Session;
        assert_eq!(Settings::load(&settings.to_json()).unwrap(), settings);
    }

    #[test]
    fn future_schema_is_rejected() {
        let error = Settings::load("{\"schemaVersion\":99}").unwrap_err();
        assert_eq!(error.message_key(), "settings.future_schema");
    }

    #[test]
    fn repository_overrides_apply_only_to_that_repo() {
        let mut settings = Settings::default();
        settings.set_override(
            "C:/repo",
            RepositoryOverrides {
                theme: Some(ThemeMode::Dark),
                trusted: None,
                update_strategy: Some(UpdateStrategy::Rebase),
                push_auto_update: Some(true),
                update_stash_changes: Some(true),
                update_clean_deleted: Some(true),
                protected_branches: Some(vec!["main".into()]),
                ui_scale: Some(1.25),
                diff: Some(PartialDiffSettings {
                    view_mode: Some(DiffViewMode::Unified),
                    whitespace: Some(WhitespaceStrategySetting::IgnoreWhitespaces),
                    context_lines: Some(6),
                    ..PartialDiffSettings::default()
                }),
            },
        );
        let effective = settings.effective(Some("C:/repo"));
        assert_eq!(effective.appearance.theme, ThemeMode::Dark);
        assert_eq!(effective.diff.view_mode, DiffViewMode::Unified);
        assert_eq!(effective.git.update_strategy, UpdateStrategy::Rebase);
        assert!(effective.git.push_auto_update);
        assert!(effective.git.update_stash_changes);
        assert!(effective.git.update_clean_deleted);
        assert!(effective.git.protected().is_protected("main"));
        assert_eq!(effective.appearance.ui_scale, 1.25);
        assert_eq!(effective.diff.context_lines, 6);
        assert_eq!(effective.diff.highlight, HighlightLevel::Words);

        let other = settings.effective(Some("C:/other"));
        assert_eq!(other.appearance.theme, ThemeMode::System);
        assert_eq!(other.diff.context_lines, 3);
        // The recovery switch is per-repository like the strategy it modifies: a
        // repository the user never configured keeps the safe default.
        assert!(!other.git.push_auto_update);
        assert!(!other.git.update_stash_changes);
        assert!(!other.git.update_clean_deleted);
    }

    /// Both Update-dialog defaults override in either direction — `true` wins
    /// over a global `false` and `false` wins over a global `true` — and an
    /// override whose value equals the current global still counts as overridden
    /// (presence semantics), so 恢复全局 stays reachable even when the global has
    /// drifted to match the repository.
    #[test]
    fn update_dialog_defaults_override_in_both_directions() {
        let mut settings = Settings::default();
        settings.set_override(
            "C:/on",
            RepositoryOverrides {
                update_stash_changes: Some(true),
                update_clean_deleted: Some(true),
                ..Default::default()
            },
        );
        let on = settings.effective(Some("C:/on"));
        assert!(on.git.update_stash_changes);
        assert!(on.git.update_clean_deleted);
        assert!(settings.has_any_override("C:/on"));

        settings.git.update_stash_changes = true;
        settings.git.update_clean_deleted = true;
        settings.set_override(
            "C:/off",
            RepositoryOverrides {
                update_stash_changes: Some(false),
                update_clean_deleted: Some(false),
                ..Default::default()
            },
        );
        let off = settings.effective(Some("C:/off"));
        assert!(!off.git.update_stash_changes);
        assert!(!off.git.update_clean_deleted);
        // Presence equals global, yet the record is still an override: value
        // comparison would hide the 恢复全局 entry while effective() honored it.
        assert!(settings.has_any_override("C:/off"));
        // A third repository keeps the (now-on) global for the stash default but
        // is untouched by per-repository state it never set.
        let untouched = settings.effective(Some("C:/untouched"));
        assert!(untouched.git.update_stash_changes);
        assert!(untouched.git.update_clean_deleted);
    }

    /// The engine's per-repository protection feed (2.13.1 作用域 + 2.10.4). Only the
    /// repositories that actually carry the key are returned: an absent key means
    /// "answer from the global list", while an empty list is a choice the user made and
    /// must keep protecting nothing. A `Vec` that maps the key to `Some(vec![])` would
    /// silently turn 恢复全局 back into "protect nothing" for that one repository.
    #[test]
    fn repository_protected_branches_lists_only_answered_repositories() {
        let mut settings = Settings::default();
        settings.set_override(
            "C:/strict",
            RepositoryOverrides {
                protected_branches: Some(vec!["main".into(), "release/*".into()]),
                ..Default::default()
            },
        );
        settings.set_override(
            "C:/loose",
            RepositoryOverrides {
                protected_branches: Some(vec![]),
                ..Default::default()
            },
        );
        settings.set_override(
            "C:/theme-only",
            RepositoryOverrides {
                theme: Some(ThemeMode::Dark),
                ..Default::default()
            },
        );

        let entries = settings.repository_protected_branches();
        let paths: Vec<&str> = entries.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(
            paths,
            ["C:/loose", "C:/strict"],
            "a repository that carries no protection key must not appear at all, and the \
             order is the document map's (sorted by path), not insertion order"
        );

        let strict = entries
            .iter()
            .find(|(path, _)| path == "C:/strict")
            .map(|(_, branches)| branches)
            .unwrap();
        assert!(strict.is_protected("main"));
        assert!(strict.is_protected("release/2.0"));
        assert!(!strict.is_protected("feature/login"));
        let loose = entries
            .iter()
            .find(|(path, _)| path == "C:/loose")
            .map(|(_, branches)| branches)
            .unwrap();
        assert!(
            loose.is_empty(),
            "an explicit empty list survives as an empty list, not as an absent key"
        );

        // The feed is what the router stores verbatim, so it must survive a save/load
        // round-trip or a restart would quietly widen the protection again.
        let loaded = Settings::load(&settings.to_json()).unwrap();
        assert_eq!(loaded.repository_protected_branches(), entries);
    }

    #[test]
    fn repository_trust_roundtrips_in_overrides() {
        let mut settings = Settings::default();
        settings.set_override(
            "C:/repo",
            RepositoryOverrides {
                trusted: Some(true),
                ..Default::default()
            },
        );
        let loaded = Settings::load(&settings.to_json()).unwrap();
        assert_eq!(
            loaded
                .repositories
                .get("C:/repo")
                .and_then(|overrides| overrides.trusted),
            Some(true)
        );
    }

    /// The engine replaces its whole trusted set from this list, so both directions
    /// must be answerable from one call: a `false` has to be distinguishable from
    /// "the document never spoke about this repository" only in the sense that both
    /// mean *not trusted* -- what must never happen is a `false` being filtered out
    /// and the engine therefore keeping the previous grant.
    #[test]
    fn repository_trust_decisions_answers_both_directions_in_document_order() {
        let mut settings = Settings::default();
        settings.set_override(
            "C:/trusted",
            RepositoryOverrides {
                trusted: Some(true),
                ..Default::default()
            },
        );
        settings.set_override(
            "C:/revoked",
            RepositoryOverrides {
                trusted: Some(false),
                ..Default::default()
            },
        );
        settings.set_override("C:/undecided", RepositoryOverrides::default());

        let decisions = settings.repository_trust_decisions();
        assert_eq!(
            decisions,
            vec![
                ("C:/revoked".to_string(), false),
                ("C:/trusted".to_string(), true),
            ],
            "an undecided repository must not appear (its audit answers it), and the \
             order is the document map's (sorted by path)"
        );

        let loaded = Settings::load(&settings.to_json()).unwrap();
        assert_eq!(loaded.repository_trust_decisions(), decisions);
    }

    #[test]
    fn normalize_clamps_unsafe_ranges() {
        let mut settings = Settings::default();
        settings.appearance.ui_scale = 9.0;
        settings.git.auto_fetch_minutes = 0;
        settings.diff.context_lines = 200;
        settings.behavior.restore_diff_tabs = 99;
        settings.normalize();
        assert_eq!(settings.appearance.ui_scale, ZOOM_MAX);
        assert_eq!(settings.git.auto_fetch_minutes, 1);
        assert_eq!(settings.diff.context_lines, CONTEXT_LINES_MAX);
        settings.diff.context_lines = 0;
        settings.normalize();
        assert_eq!(settings.diff.context_lines, CONTEXT_LINES_MIN);
        assert_eq!(
            settings.behavior.restore_diff_tabs,
            DEFAULT_RESTORE_DIFF_TABS
        );
        settings.behavior.restore_open_tabs = 99;
        settings.normalize();
        assert_eq!(settings.behavior.restore_open_tabs, MAX_RESTORE_TABS);
        settings.appearance.font_size = 4;
        settings.normalize();
        assert_eq!(settings.appearance.font_size, FONT_SIZE_MIN);
        settings.appearance.font_size = 99;
        settings.normalize();
        assert_eq!(settings.appearance.font_size, FONT_SIZE_MAX);
        // The tab cap is clamped too: below the minimum the "previous tab parks,
        // current tab works" promise of 4.7 breaks; above it the memory envelope
        // of 5.6 is gone. Both directions clamp rather than reset to default.
        settings.behavior.max_open_repos = 0;
        settings.normalize();
        assert_eq!(settings.behavior.max_open_repos, MAX_OPEN_REPOS_MIN);
        settings.behavior.max_open_repos = 250;
        settings.normalize();
        assert_eq!(settings.behavior.max_open_repos, MAX_OPEN_REPOS_MAX);
        settings.behavior.max_open_repos = MAX_OPEN_REPOS_MIN + 3;
        settings.normalize();
        assert_eq!(
            settings.behavior.max_open_repos,
            MAX_OPEN_REPOS_MIN + 3,
            "an in-range choice must survive normalize untouched"
        );
        assert!(settings.issues().is_empty());
    }

    /// A settings.json saved before `maxOpenRepos` existed carries no key at
    /// all; serde's zero for the missing field would mean "zero tabs" — a
    /// semantically wrong reading of "never chose", so the field-level default
    /// restores the design value instead (same trap class as the struct-level
    /// comment on `missing_behavior_fields_keep_struct_defaults`).
    #[test]
    fn pre_setting_settings_json_gets_the_design_tab_cap() {
        let settings = Settings::load(r#"{"behavior":{"restoreSession":true}}"#).unwrap();
        assert_eq!(settings.behavior.max_open_repos, DEFAULT_MAX_OPEN_REPOS);
        // Out-of-range persisted values are clamped on load, not stored broken.
        let settings = Settings::load(r#"{"behavior":{"maxOpenRepos":250}}"#).unwrap();
        assert_eq!(settings.behavior.max_open_repos, MAX_OPEN_REPOS_MAX);
        let settings = Settings::load(r#"{"behavior":{"maxOpenRepos":0}}"#).unwrap();
        assert_eq!(settings.behavior.max_open_repos, MAX_OPEN_REPOS_MIN);
    }

    #[test]
    fn protected_branches_bridge_to_domain() {
        let mut settings = Settings::default();
        settings.git.protected_branches = vec!["main".into(), "release/*".into()];
        let protected = settings.git.protected();
        assert!(protected.is_protected("release/2.0"));
        assert!(!protected.is_protected("dev"));
    }

    #[test]
    fn reset_repository_removes_only_that_override() {
        let mut settings = Settings::default();
        settings.set_override(
            "a",
            RepositoryOverrides {
                theme: Some(ThemeMode::Dark),
                ..Default::default()
            },
        );
        settings.set_override(
            "b",
            RepositoryOverrides {
                theme: Some(ThemeMode::Light),
                ..Default::default()
            },
        );
        settings.reset_repository("a");
        assert_eq!(
            settings.effective(Some("a")).appearance.theme,
            ThemeMode::System
        );
        assert_eq!(
            settings.effective(Some("b")).appearance.theme,
            ThemeMode::Light
        );
    }

    /// The 「已覆盖」 marker is presence-based, not value-based (2.13.1). An
    /// override that happens to equal the global value is still a recorded
    /// user action and must still be marked and restorable; value-comparison
    /// would hide entries the moment the global drifted to meet them while
    /// `effective()` kept honoring them. A `diff` block present with no field
    /// set counts too: the block itself is the unit the override panel edits,
    /// so 恢复全部 must be able to remove it.
    #[test]
    fn override_matching_global_value_still_counts_as_overridden() {
        let mut settings = Settings::default();
        settings.appearance.theme = ThemeMode::Dark;
        settings.set_override(
            "C:/repo",
            RepositoryOverrides {
                theme: Some(ThemeMode::Dark),
                ..Default::default()
            },
        );
        assert!(settings.has_any_override("C:/repo"));

        let mut settings = Settings::default();
        settings.repositories.insert(
            "C:/empty-diff".into(),
            RepositoryOverrides {
                diff: Some(PartialDiffSettings::default()),
                ..Default::default()
            },
        );
        assert!(settings.has_any_override("C:/empty-diff"));
        // Trust alone is not a preference override (2.13.2 has its own row).
        settings.set_override(
            "C:/trusted-only",
            RepositoryOverrides {
                trusted: Some(true),
                ..Default::default()
            },
        );
        assert!(!settings.has_any_override("C:/trusted-only"));
        assert!(!settings.has_any_override("C:/unknown"));
    }

    /// 恢复全局 is key deletion, never a stored `false`/`0`/clone-of-global:
    /// once the key is gone `effective()` falls back again, and the emptied
    /// record survives the settings.json round-trip without resurrecting keys.
    #[test]
    fn restoring_override_removes_keys_and_falls_back() {
        let mut settings = Settings::default();
        settings.set_override(
            "C:/repo",
            RepositoryOverrides {
                theme: Some(ThemeMode::Dark),
                trusted: Some(true),
                diff: Some(PartialDiffSettings {
                    context_lines: Some(9),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        assert_eq!(settings.effective(Some("C:/repo")).diff.context_lines, 9);
        // Field-level restore: drop `theme` and the whole diff block; only
        // trust survives the record.
        let overrides = settings.repositories.get_mut("C:/repo").expect("record");
        overrides.theme = None;
        overrides.diff = None;
        assert!(!settings.has_any_override("C:/repo"));
        assert_eq!(
            settings.effective(Some("C:/repo")).diff.context_lines,
            DEFAULT_CONTEXT_LINES
        );
        let loaded = Settings::load(&settings.to_json()).unwrap();
        let overrides = loaded.repositories.get("C:/repo").expect("record survives");
        assert_eq!(overrides.trusted, Some(true));
        assert_eq!(overrides.diff, None);
        assert_eq!(overrides.theme, None);
        // Full restore drops the record entirely.
        settings.reset_repository("C:/repo");
        assert!(!settings.repositories.contains_key("C:/repo"));
        let loaded = Settings::load(&settings.to_json()).unwrap();
        assert!(loaded.repositories.is_empty());
    }

    #[test]
    fn whitespace_setting_maps_to_domain() {
        let strategy: WhitespaceStrategy = WhitespaceStrategySetting::IgnoreFormatting.into();
        assert_eq!(strategy, WhitespaceStrategy::IgnoreFormatting);
    }

    /// The ceiling's derivation claims a fresh install is invisible against it. A
    /// claim in a doc-comment is worth exactly what the test suite makes it worth:
    /// without this check, adding a fat default block (a bundled tool template list,
    /// say) would quietly eat the headroom the derivation is priced against and the
    /// comment would go on asserting a number nobody re-measured.
    #[test]
    fn default_document_is_far_below_the_read_ceiling() {
        let size = Settings::default().to_json().len();
        // The claim being pinned is the order of magnitude, not the byte count: a
        // default document that grows past 1% of the ceiling means the derivation's
        // "the growable part dominates" premise needs re-reading, not that one field
        // was added. `>= 100` is the headroom the comment rests on — a fresh install
        // refusable by a ceiling meant for thousands of records would be the
        // derivation failing at its own purpose.
        assert!(
            size * 100 <= SETTINGS_DOCUMENT_MAX_BYTES,
            "default document is {size} bytes, under 1% of {SETTINGS_DOCUMENT_MAX_BYTES}"
        );
    }

    /// The two record shapes the constant's derivation prices. Named so the comment
    /// and the test cannot describe different documents: the character counts are
    /// printed by `read_ceiling_still_admits_thousands_of_repository_records` rather
    /// than restated here.
    const CHEAP_RECORD_PATH: &str = "C:/Users/dev/source-control/projects/ai-git";
    const HEAVY_RECORD_PATH: &str =
        "C:/Users/dev/Documents/Work/client workspaces/inventory-service-frontend";

    /// One repository record's marginal cost over a document with no records: the
    /// global blocks are always written, so what a user's checkout collection adds to
    /// the file is exactly this difference. The number is *computed* rather than
    /// restated — what the tests own is the claims built on it, not the byte count.
    fn record_cost(path: &str, branches: usize, full_diff: bool) -> usize {
        let mut settings = Settings::default();
        settings.repositories.insert(
            path.to_string(),
            RepositoryOverrides {
                theme: Some(ThemeMode::Dark),
                trusted: Some(true),
                update_strategy: Some(UpdateStrategy::Ask),
                protected_branches: (branches > 0).then(|| {
                    (0..branches)
                        .map(|index| format!("protected-branch-{index:03}"))
                        .collect()
                }),
                diff: full_diff.then_some(PartialDiffSettings {
                    view_mode: Some(DiffViewMode::Side),
                    whitespace: Some(WhitespaceStrategySetting::IgnoreFormatting),
                    highlight: Some(HighlightLevel::Words),
                    context_lines: Some(9),
                    show_whitespaces: Some(false),
                    show_line_numbers: Some(false),
                    show_indent_guides: Some(false),
                    soft_wrap: Some(true),
                    align_changes: Some(true),
                    show_breadcrumbs: Some(false),
                    collapse_unchanged: Some(true),
                    syntax_highlighting: Some(true),
                }),
                ui_scale: Some(1.1),
                ..Default::default()
            },
        );
        // The marginal over the document with no records, which is the "fixed" half of
        // the derivation: the global blocks are always written, so what a user's
        // checkout collection adds to the file is exactly this difference.
        settings.to_json().len() - Settings::default().to_json().len()
    }

    /// What the ceiling has to survive: the document this app writes at its most
    /// populated. Both claims are computed here from what the serializer actually
    /// emits, so this is what fails when a schema change fattens the record — not
    /// years later on a user's machine as a refused document.
    ///
    /// The test also prints the figures the constant's derivation quotes (`cargo test
    /// -p git-core --lib -- settings::tests::read_ceiling -- --nocapture`). A comment
    /// that states numbers has to state *reproducible* ones, and the way to keep them
    /// honest across a schema change is to have a test emit them.
    #[test]
    fn read_ceiling_still_admits_thousands_of_repository_records() {
        let fixed = Settings::default().to_json().len();
        let plain = record_cost(CHEAP_RECORD_PATH, 0, true);
        let configured = record_cost(HEAVY_RECORD_PATH, 16, true);
        let per_name = (record_cost(HEAVY_RECORD_PATH, 116, true) - configured) / 100;
        // The worst tab the design allows a user to configure: a long path, every
        // scalar overridden, and a 116-name branch list (the 16 above plus 100 more).
        let worst_tab = configured + 100 * per_name;
        println!(
            "MEASURED default_document={fixed} plain_record={plain} ({} chars) \
             configured_record={configured} ({} chars, 16 names) per_name={per_name} \
             worst_tab={worst_tab} max_tabs_total={} plain_records={} configured_records={}",
            CHEAP_RECORD_PATH.chars().count(),
            HEAVY_RECORD_PATH.chars().count(),
            fixed + MAX_OPEN_REPOS_MAX as usize * worst_tab,
            SETTINGS_DOCUMENT_MAX_BYTES / plain,
            SETTINGS_DOCUMENT_MAX_BYTES / configured,
        );

        // A document full of ordinary repository records still fits by the
        // hundred-to-thousand. Records are never pruned (`reset_repository` is the
        // only remover), so this count — not the tab cap, which bounds tabs open
        // *now* — is what the ceiling is really priced against.
        assert!(
            SETTINGS_DOCUMENT_MAX_BYTES / plain >= 1_000,
            "{plain} bytes per record admits only {}",
            SETTINGS_DOCUMENT_MAX_BYTES / plain
        );
        assert!(
            SETTINGS_DOCUMENT_MAX_BYTES / configured >= 800,
            "{configured} bytes per fully-configured record admits only {}",
            SETTINGS_DOCUMENT_MAX_BYTES / configured
        );

        // The invariant that makes the ceiling safe to ship: a user who has every tab
        // the design allows (4.7's cap) open *and* has configured each of those
        // repositories to the worst shape this app can write still uses under half the
        // ceiling — the other half is headroom for the records of repositories that
        // no longer exist, the one part of the document nothing bounds. Refusing at a
        // lower number would refuse a configuration the product itself recommends.
        assert!(
            fixed + MAX_OPEN_REPOS_MAX as usize * worst_tab <= SETTINGS_DOCUMENT_MAX_BYTES / 2,
            "the design's own maximum configuration costs {} bytes, over half of {SETTINGS_DOCUMENT_MAX_BYTES}",
            fixed + MAX_OPEN_REPOS_MAX as usize * worst_tab,
        );
    }

    /// A branch name costs exactly the bytes it takes to write that name — no hidden
    /// multiplier, no per-entry nesting. That is the property the derivation needs from
    /// the list: the document is bounded, so the list does not need bounding too, and
    /// it only holds if a name's marginal stays proportional to the name itself.
    #[test]
    fn protected_branch_list_grows_by_exactly_its_names() {
        let ten = record_cost(HEAVY_RECORD_PATH, 10, true);
        let hundred = record_cost(HEAVY_RECORD_PATH, 100, true);
        let thousand = record_cost(HEAVY_RECORD_PATH, 1000, true);
        let first_span = (hundred - ten) / 90;
        let second_span = (thousand - hundred) / 900;
        assert!(first_span > 0, "branch names must not be free");
        // The names are fixed-width ([`record_cost`] pads the index to three digits),
        // so every name in both spans is the same number of characters and the two
        // spans are exactly comparable. A change that nested an object per name, or
        // made the entry's cost depend on how many entries there are, splits them.
        assert_eq!(
            first_span, second_span,
            "the first 90 names cost {first_span} bytes each, the next 900 cost {second_span}"
        );

        // And the marginal resolves to the written line, term by term. An item added
        // to a 2-space pretty array is `"name"` plus a comma, a newline, and one
        // indent level per enclosing object — the document, `repositories`, the
        // repository path, and the record — so eight spaces:
        //   `"protected-branch-099",\n`  =  20 + 2 + 1 + 1 + 8.
        let name_width = format!("protected-branch-{:03}", 0).chars().count();
        let line_overhead: usize = 8 + 2 + 1 + 1;
        assert_eq!(
            second_span,
            name_width + line_overhead,
            "a branch name now costs {second_span} bytes, not its own written width of {}",
            name_width + line_overhead
        );
    }

    /// An oversized document is refused as *too big*, never as unparseable, and
    /// without its bytes being read. The distinction is the whole reason
    /// [`SettingsDocument`] exists: a user whose preferences file is merely enormous
    /// must not be told it is malformed and sent to repair a file that is fine.
    #[test]
    fn oversized_document_is_refused_by_size_not_by_parse() {
        let dir = tempfile::tempdir().expect("scratch dir");
        let path = dir.path().join("settings.json");
        // Valid JSON, deliberately: the refusal must come from the size alone, so a
        // document that would have parsed has to be refused anyway.
        let filler = "x".repeat(SETTINGS_DOCUMENT_MAX_BYTES + 1);
        let text = format!("{{\"_filler\":\"{filler}\"}}");
        std::fs::write(&path, &text).expect("write oversized document");

        match read_settings_document(&path) {
            SettingsDocument::OverCap { length, cap } => {
                assert_eq!(length, text.len() as u64);
                assert_eq!(cap, SETTINGS_DOCUMENT_MAX_BYTES);
                assert!(SETTINGS_OVER_CAP_KEY.starts_with("settings."));
            }
            other => panic!("an oversized document must refuse by size, got {other:?}"),
        }
    }

    /// Exactly at the ceiling is *read*. The check is `>` not `>=`, and the
    /// difference matters for the reason the ceiling is generous in the first place:
    /// a document the user legitimately wrote must load, and an off-by-one here
    /// refuses it with a sentence about size that no arithmetic explains.
    #[test]
    fn document_at_exactly_the_ceiling_is_read() {
        let dir = tempfile::tempdir().expect("scratch dir");
        let path = dir.path().join("settings.json");
        let text = "x".repeat(SETTINGS_DOCUMENT_MAX_BYTES);
        std::fs::write(&path, &text).expect("write document at the ceiling");
        assert!(matches!(
            read_settings_document(&path),
            SettingsDocument::Text(ref loaded) if loaded.len() == SETTINGS_DOCUMENT_MAX_BYTES
        ));

        let over = dir.path().join("over.json");
        std::fs::write(&over, format!("{text}x")).expect("write one byte over");
        assert!(matches!(
            read_settings_document(&over),
            SettingsDocument::OverCap { length, .. } if length == SETTINGS_DOCUMENT_MAX_BYTES as u64 + 1
        ));
    }

    /// The two refusals that read alike to a caller — "no file" and "not a file" —
    /// must not collapse. The first is a first run and answers with the defaults; the
    /// second is a failure to look, and defaulting on it would show a configured user
    /// an empty settings page and then let the next Save overwrite a document that is
    /// perfectly fine and merely unreadable right now.
    #[test]
    fn absent_and_unreadable_documents_stay_separate_answers() {
        let dir = tempfile::tempdir().expect("scratch dir");
        assert!(matches!(
            read_settings_document(&dir.path().join("first-run.json")),
            SettingsDocument::Absent
        ));

        // A directory where the document is expected: present, not readable, and
        // definitely not "the user has no settings yet".
        let as_dir = dir.path().join("settings.json");
        std::fs::create_dir(&as_dir).expect("create a directory at the document path");
        assert!(matches!(
            read_settings_document(&as_dir),
            SettingsDocument::NotAFile
        ));

        // And the ordinary case still answers `Text` — the check above must not be a
        // blanket refusal that happens to look correct on the one path it names.
        std::fs::remove_dir(&as_dir).expect("drop the directory");
        std::fs::write(&as_dir, "{}").expect("write a readable document");
        assert!(matches!(
            read_settings_document(&as_dir),
            SettingsDocument::Text(_)
        ));
    }

    /// Sizes are reported in binary units at the two scales a refusal can land on,
    /// so the log line and the ceiling are stated in the same arithmetic. The
    /// boundaries are where a `>=`/`>` mistake hides.
    #[test]
    fn document_size_formats_at_the_scale_boundaries() {
        assert_eq!(format_document_size(0), "0 B");
        assert_eq!(format_document_size(1023), "1023 B");
        assert_eq!(format_document_size(1024), "1.0 KiB");
        assert_eq!(format_document_size(1024 * 1024 - 1), "1024.0 KiB");
        assert_eq!(format_document_size(1024 * 1024), "1.0 MiB");
        assert_eq!(format_document_size(3 * 1024 * 1024 / 2), "1.5 MiB");
        // The cap itself reads as exactly the number the design publishes, which is
        // what makes the refusal sentence checkable against 4.10.
        assert_eq!(
            format_document_size(SETTINGS_DOCUMENT_MAX_BYTES as u64),
            "1.0 MiB"
        );
    }
}
