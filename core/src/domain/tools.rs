//! External tool templates (DESIGN.md 2.14.4 with 4.10 "安全").
//!
//! The templates typed into the settings page ("工具" tab) are the only piece of
//! user configuration this application *executes*, so the rules of 4.10
//! ("模板命令执行前展示完整命令，绝不在不受信仓库执行仓库内脚本") are enforced here
//! mechanically instead of by convention:
//!
//! * A template is split into an argument **array**; no shell is involved, so
//!   `&&`, pipes or `$(...)` in a template are inert literal arguments.
//! * `{file}` must appear exactly once. Missing or repeated means the template
//!   cannot address a file, which is a configuration error worth reporting.
//! * `{line}` is dropped when the caller has no line number, and the separator it
//!   leaves behind (`path:` / `--line=`) is trimmed with it: dropping the
//!   placeholder alone would pass a dangling separator that is not a valid path.
//! * Substitution is literal and single-pass, so a file name that itself contains
//!   `{file}` is never re-expanded.
//! * Diff/merge templates address the four roles `{local}` `{remote}` `{base}`
//!   `{merged}` instead of `{file}`: required roles (per kind) must appear
//!   exactly once, the others may be absent and then drop — with the separator
//!   or flag that only they could feed (`resolve_roles`).
//!
//! Resolution is pure — no filesystem, no process — so the rules are unit-testable
//! and the shell stays the only place that spawns anything.

use std::ffi::{OsStr, OsString};
use std::path::Path;

/// Editor template placeholder for the target path (2.14.4).
pub const PLACEHOLDER_FILE: &str = "{file}";
/// Editor template placeholder for the 1-based line number (2.14.4).
pub const PLACEHOLDER_LINE: &str = "{line}";
/// Diff/merge template placeholders for the four named inputs of an external
/// comparison (2.14.4). The names are git's own vocabulary for merge tools
/// (`LOCAL`/`REMOTE`/`BASE`/`MERGED` in `git config merge.tool` documentation),
/// so a template copied from any Git-tool manual reads the same here.
pub const PLACEHOLDER_LOCAL: &str = "{local}";
pub const PLACEHOLDER_REMOTE: &str = "{remote}";
pub const PLACEHOLDER_BASE: &str = "{base}";
pub const PLACEHOLDER_MERGED: &str = "{merged}";

/// Separators that bind a value to a path or flag inside one template token
/// (`{file}:{line}` from 2.14.4, `--line={line}` / `--ours={local}` as the flag
/// style). Removed when a dropped placeholder would otherwise dangle at the end
/// of an argument.
const LINE_SEPARATORS: [char; 2] = [':', '='];

/// Which external tool a request targets; one variant per field of
/// `crate::settings::ToolSettings`, so an error can name the setting to fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    /// `settings.tools.external_editor` — open source file (2.14.4, P1).
    Editor,
    /// `settings.tools.diff_tool` — 2.14.4, P2.
    Diff,
    /// `settings.tools.merge_tool` — 2.14.4, P2.
    Merge,
    /// `settings.tools.terminal` — reserved for the Git console (M5).
    Terminal,
}

impl ToolKind {
    /// Settings field this tool reads, used as error context.
    pub fn settings_key(self) -> &'static str {
        match self {
            ToolKind::Editor => "tools.external_editor",
            ToolKind::Diff => "tools.diff_tool",
            ToolKind::Merge => "tools.merge_tool",
            ToolKind::Terminal => "tools.terminal",
        }
    }

    /// Roles a template for this kind must address. The set is what the tools
    /// cannot work without: a 2-pane diff needs LOCAL and REMOTE; a merge tool
    /// additionally needs the editable MERGED pane (git mergetool hands it a
    /// file to write results into). BASE is deliberately optional everywhere:
    /// Beyond Compare runs fine as a 2-pane diff and kdiff3 documents BASE-less
    /// invocations, so requiring it would reject working templates.
    pub fn required_roles(self) -> &'static [ToolRole] {
        match self {
            ToolKind::Editor | ToolKind::Terminal => &[],
            ToolKind::Diff => &[ToolRole::Local, ToolRole::Remote],
            ToolKind::Merge => &[ToolRole::Local, ToolRole::Remote, ToolRole::Merged],
        }
    }
}

/// One named input of an external diff/merge invocation (2.14.4). See
/// `super::tool_roles` for which scenario content feeds which role.
/// `Hash` is derived so shells can key a role → staged-file map directly
/// (`src-tauri::external_tools::stage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolRole {
    /// "Previous"/left side (git merge-tool LOCAL).
    Local,
    /// "Current"/right side (git merge-tool REMOTE).
    Remote,
    /// Common ancestor when one is known (git merge-tool BASE).
    Base,
    /// Editable output pane (git merge-tool MERGED).
    Merged,
}

impl ToolRole {
    /// Every role, in the order templates list them (`{local} {remote} {base}
    /// {merged}` — meld's documented argument order), so plans and previews
    /// are stable without sorting.
    pub const PLAN_ORDER: [ToolRole; 4] = [
        ToolRole::Local,
        ToolRole::Remote,
        ToolRole::Base,
        ToolRole::Merged,
    ];

    pub const fn placeholder(self) -> &'static str {
        match self {
            ToolRole::Local => PLACEHOLDER_LOCAL,
            ToolRole::Remote => PLACEHOLDER_REMOTE,
            ToolRole::Base => PLACEHOLDER_BASE,
            ToolRole::Merged => PLACEHOLDER_MERGED,
        }
    }

    /// Lowercase name for temp-file labels and previews.
    pub const fn label(self) -> &'static str {
        match self {
            ToolRole::Local => "local",
            ToolRole::Remote => "remote",
            ToolRole::Base => "base",
            ToolRole::Merged => "merged",
        }
    }
}

/// Why a template cannot be launched. Distinct variants because the remedy
/// differs: fill in the setting versus fix its syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolLaunchError {
    /// Nothing configured for this tool.
    Missing,
    /// Configured, but `{file}` is absent or repeated (editor lane), or a role
    /// template breaks its own rules (see `resolve_roles`).
    Invalid,
    /// A Windows `.cmd`/`.bat` wrapper cannot be built safely from these
    /// arguments (see `wrapper_command_line`).
    UnsafeName,
    /// The scenario cannot feed a role the template requires (e.g. a merge
    /// template without a resolvable MERGED side). Distinct from `Invalid`
    /// because the template itself is fine — the request is unsupported.
    MissingRole,
}

impl ToolLaunchError {
    pub fn message_key(self) -> &'static str {
        match self {
            ToolLaunchError::Missing => "tools.not_configured",
            ToolLaunchError::Invalid => "tools.template_invalid",
            ToolLaunchError::UnsafeName => "tools.name_unsupported",
            ToolLaunchError::MissingRole => "tools.role_missing",
        }
    }
}

/// Launch target. `line` is 1-based — the convention editors, terminals and
/// debuggers use — and `None` means "position does not apply".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolTarget {
    path: OsString,
    line: Option<u64>,
}

impl ToolTarget {
    pub fn file(path: &Path) -> Self {
        Self {
            path: path.as_os_str().to_os_string(),
            line: None,
        }
    }

    pub fn with_line(path: &Path, line: u64) -> Self {
        Self {
            path: path.as_os_str().to_os_string(),
            line: Some(line),
        }
    }

    pub fn path(&self) -> &OsStr {
        &self.path
    }

    pub fn line(&self) -> Option<u64> {
        self.line
    }
}

/// A resolved command, kept as data so the caller decides how to spawn it and so
/// tests can assert the exact argv.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCommand {
    program: OsString,
    args: Vec<OsString>,
    template: String,
}

impl ToolCommand {
    pub fn program(&self) -> &OsStr {
        &self.program
    }

    pub fn args(&self) -> &[OsString] {
        &self.args
    }

    /// The template this came from, for settings diagnostics.
    pub fn template(&self) -> &str {
        &self.template
    }

    /// Display form for "show the full command before running it" (4.10) and for
    /// error context. Quoting is cosmetic: execution uses the argument array.
    pub fn display(&self) -> String {
        let mut out = self.program.to_string_lossy().into_owned();
        for arg in &self.args {
            out.push(' ');
            out.push_str(&arg.to_string_lossy());
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placeholder {
    File,
    Line,
}

impl Placeholder {
    const fn as_str(self) -> &'static str {
        match self {
            Placeholder::File => PLACEHOLDER_FILE,
            Placeholder::Line => PLACEHOLDER_LINE,
        }
    }
}

/// Earliest placeholder in `text`, if any.
fn next_placeholder(text: &str) -> Option<(usize, Placeholder)> {
    let file = text.find(PLACEHOLDER_FILE);
    let line = text.find(PLACEHOLDER_LINE);
    match (file, line) {
        (Some(f), Some(l)) => {
            if f <= l {
                Some((f, Placeholder::File))
            } else {
                Some((l, Placeholder::Line))
            }
        }
        (Some(f), None) => Some((f, Placeholder::File)),
        (None, Some(l)) => Some((l, Placeholder::Line)),
        (None, None) => None,
    }
}

/// Expands every placeholder in one whitespace-delimited token. Single pass: the
/// substituted text is never rescanned.
fn expand(token: &str, target: &ToolTarget) -> String {
    let mut out = String::new();
    // Only a token that actually carried `{line}` may lose its separator, so a
    // literal argument that happens to end in `=` is passed through untouched.
    let dropped_line = token.contains(PLACEHOLDER_LINE) && target.line().is_none();
    let mut rest = token;
    while let Some((at, placeholder)) = next_placeholder(rest) {
        out.push_str(&rest[..at]);
        match placeholder {
            Placeholder::File => out.push_str(&target.path.to_string_lossy()),
            Placeholder::Line => {
                if let Some(line) = target.line() {
                    out.push_str(&line.to_string());
                }
            }
        }
        rest = &rest[at + placeholder.as_str().len()..];
    }
    out.push_str(rest);
    if dropped_line {
        // A dropped {line} must not leave `path:` or `--line=` behind.
        out = out.trim_end_matches(LINE_SEPARATORS.as_slice()).to_string();
    }
    out
}

/// Splits a template into tokens, honouring double quotes.
///
/// Every Windows editor lives under `Program Files` or `Microsoft VS Code`, so a
/// template whose first token contains spaces is the normal case, not an edge
/// case. Quotes are removed from the token they wrap; the argument array is built
/// from the unquoted value, which is what `std::process::Command` needs.
/// Whitespace inside a quoted run stays literal and an unclosed quote is treated
/// as quoted to the end — a half-typed template should still name the program the
/// user typed rather than truncate it.
fn split_tokens(template: &str) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    for ch in template.chars() {
        if ch == '"' {
            quoted = !quoted;
            started = true;
            continue;
        }
        if ch.is_whitespace() && !quoted {
            if started {
                tokens.push(std::mem::take(&mut current));
                started = false;
            }
            continue;
        }
        current.push(ch);
        started = true;
    }
    if started {
        tokens.push(current);
    }
    tokens
}

/// Wraps one token in quotes for the settings page so it survives
/// `split_tokens` on the way back. Detection uses this to write templates a user
/// can read and still edit by hand.
pub fn quote_token(token: &str) -> String {
    if token.chars().any(char::is_whitespace) {
        format!("\"{token}\"")
    } else {
        token.to_string()
    }
}

/// Pre-analysed template token: what it expands to, plus whether it becomes
/// meaningless when the target has no line number.
struct TokenPlan {
    expanded: String,
    /// The token is exactly the line placeholder.
    bare_line: bool,
    /// The token ends with the line placeholder and only a flag precedes it
    /// (`--line={line}`), so the flag would lose its value.
    flag_line: bool,
    /// The token is a bare flag such as `--line`; dropped only when the token
    /// directly after it is the bare line placeholder.
    bare_flag: bool,
}

/// Counts occurrences of a placeholder across tokens, to validate up front.
fn placeholder_count(tokens: &[&str], placeholder: &str) -> usize {
    tokens
        .iter()
        .map(|token| token.matches(placeholder).count())
        .sum()
}

/// Resolves a template into an executable plus an argument array.
///
/// Blank templates are `ToolLaunchError::Missing`; templates that cannot address
/// the target are `ToolLaunchError::Invalid`. Pure.
pub fn resolve_command(
    template: &str,
    target: &ToolTarget,
) -> Result<ToolCommand, ToolLaunchError> {
    let tokens = split_tokens(template);
    if tokens.is_empty() {
        return Err(ToolLaunchError::Missing);
    }
    let refs = tokens.iter().map(String::as_str).collect::<Vec<_>>();
    if placeholder_count(&refs, PLACEHOLDER_FILE) != 1 {
        return Err(ToolLaunchError::Invalid);
    }
    let mut iter = tokens.into_iter();
    // The first token is the program; it may itself carry a placeholder
    // (`/opt/tools/{file}` wrappers are legal, if unusual).
    let program = OsString::from(expand(iter.next().unwrap_or_default().as_str(), target));
    if program.is_empty() {
        return Err(ToolLaunchError::Invalid);
    }
    let plans: Vec<TokenPlan> = iter
        .map(|token| TokenPlan {
            expanded: expand(token.as_str(), target),
            flag_line: token
                .strip_suffix(PLACEHOLDER_LINE)
                .is_some_and(|prefix| prefix.starts_with('-')),
            bare_line: token == PLACEHOLDER_LINE,
            bare_flag: token.starts_with('-') && token != PLACEHOLDER_LINE,
        })
        .collect();
    let mut args = Vec::new();
    for index in 0..plans.len() {
        let plan = &plans[index];
        if target.line().is_none() {
            // No position available: the placeholder and the flag that only it
            // could feed are both meaningless, so neither is passed on.
            if plan.bare_line || plan.flag_line {
                continue;
            }
            if plan.bare_flag && plans.get(index + 1).is_some_and(|next| next.bare_line) {
                continue;
            }
        }
        if !plan.expanded.is_empty() {
            args.push(OsString::from(plan.expanded.clone()));
        }
    }
    Ok(ToolCommand {
        program,
        args,
        template: template.to_string(),
    })
}

/// Quotes one token for `cmd.exe`: double quotes are the only quoting cmd
/// honours, embedded quotes are removed (a file name cannot contain them on
/// Windows) and a token that needs no quoting is left bare, which is what the
/// VS Code / JetBrains launchers expect for their own flags.
fn quote_for_cmd(token: &str) -> String {
    let cleaned = token.replace('"', "");
    if !cleaned
        .chars()
        .any(|c| matches!(c, ' ' | '\t' | '&' | '|' | '<' | '>' | '^' | '(' | ')'))
    {
        return cleaned;
    }
    format!("\"{cleaned}\"")
}

/// Builds the single argument for `cmd.exe /d /s /c` when the configured program
/// is a `.cmd`/`.bat` wrapper (`code.cmd` ships exactly this way).
///
/// `cmd.exe` parses its command line itself, so this is the one place where
/// argument *text* carries meaning. Every token is therefore quoted so `&`, `|`
/// and friends from a repository file name cannot chain a second command.
/// Percent expansion happens even inside quotes, so a name containing `%` is
/// refused rather than handed over — expanding an environment variable picked by
/// a repository would be executing configuration the user never wrote (4.10).
pub fn wrapper_command_line(program: &OsStr, args: &[OsString]) -> Result<String, ToolLaunchError> {
    let mut out = String::new();
    for (index, token) in std::iter::once(program)
        .chain(args.iter().map(std::convert::AsRef::as_ref))
        .enumerate()
    {
        let text = token.to_string_lossy();
        if text.contains('%') {
            return Err(ToolLaunchError::UnsafeName);
        }
        if index > 0 {
            out.push(' ');
        }
        out.push_str(&quote_for_cmd(&text));
    }
    Ok(out)
}

/// A stored template counts as unset when it is blank, so a settings file with
/// `""` behaves exactly like a missing field instead of yielding an
/// unlaunchable command.
pub fn configured_template(raw: Option<&str>) -> Option<&str> {
    let trimmed = raw.map(str::trim).unwrap_or_default();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// Extensions `cmd.exe` executes: `code.cmd` and friends ship as batch wrappers
/// that CreateProcess cannot start directly, which is why the argument array has
/// to be flattened for them and only for them (4.10).
pub const CMD_WRAPPERS: [&str; 2] = [".cmd", ".bat"];

/// Interpreter for a batch wrapper: `/d` skips AutoRun, `/s` keeps the quoting of
/// the single command argument handed to it.
pub const CMD_EXE: &str = "cmd.exe";

/// Whether a resolved program has to go through `cmd.exe`.
pub fn is_cmd_wrapper(program: &OsStr) -> bool {
    let text = program.to_string_lossy().to_lowercase();
    CMD_WRAPPERS.iter().any(|suffix| text.ends_with(suffix))
}

/// Pure preview: resolves a stored template against a target and returns the
/// display form without executing anything (4.10 "模板命令执行前展示完整命令").
///
/// Both the settings "test" button and the repository right-click preview go
/// through here, so the line a user confirms is produced by exactly the same code
/// as the line the launcher builds. A batch wrapper gets its flattened cmd.exe
/// form, including the percent-name refusal, which is why the preview can already
/// report `UnsafeName` for a name that would later be refused.
pub fn preview_command(raw: Option<&str>, target: &ToolTarget) -> Result<String, ToolLaunchError> {
    let template = configured_template(raw).ok_or(ToolLaunchError::Missing)?;
    let command = resolve_command(template, target)?;
    if is_cmd_wrapper(command.program()) {
        let line = wrapper_command_line(command.program(), command.args())?;
        return Ok(format!("{CMD_EXE} /d /s /c {line}"));
    }
    Ok(command.display())
}

/// Earliest role placeholder in `text`, if any.
fn next_role_placeholder(text: &str) -> Option<(usize, ToolRole)> {
    ToolRole::PLAN_ORDER
        .iter()
        .filter_map(|role| text.find(role.placeholder()).map(|at| (at, *role)))
        .min_by_key(|(at, _)| *at)
}

/// Expands every role placeholder in one token. Same discipline as `expand`:
/// single literal pass, and a token that actually carried a placeholder the
/// caller could not provide loses its dangling separator, exactly like a
/// dropped `{line}` does. "Missing content" for a pane is an empty *file* by
/// planner decision (`super::tool_roles`), so `files(role) == None` here means
/// "this scenario has no answer for this role at all", which is a settings
/// mismatch (2-pane template used for a 4-pane tool), not missing content.
fn expand_roles(token: &str, files: &impl Fn(ToolRole) -> Option<OsString>) -> String {
    let mut out = String::new();
    // Only a token that actually carried an unavailable placeholder may lose
    // its separator, so a literal argument ending in `=` passes through.
    let mut dropped = false;
    let mut rest = token;
    while let Some((at, role)) = next_role_placeholder(rest) {
        out.push_str(&rest[..at]);
        match files(role) {
            Some(path) => out.push_str(&path.to_string_lossy()),
            None => dropped = true,
        }
        rest = &rest[at + role.placeholder().len()..];
    }
    out.push_str(rest);
    if dropped {
        // `--ours={base}` with no BASE must not pass `--ours=`.
        out = out.trim_end_matches(LINE_SEPARATORS.as_slice()).to_string();
    }
    out
}

/// Which role a token *is* when it is nothing but one placeholder.
fn bare_role(token: &str) -> Option<ToolRole> {
    ToolRole::PLAN_ORDER
        .into_iter()
        .find(|role| token == role.placeholder())
}

/// Which role a token *binds a flag to*: the token ends with the placeholder
/// and a dash-introduced prefix (`--base={base}`), so the flag would lose its
/// value when the role is dropped. Mirrors `TokenPlan::flag_line`.
fn bound_role(token: &str) -> Option<ToolRole> {
    ToolRole::PLAN_ORDER.into_iter().find(|role| {
        token
            .strip_suffix(role.placeholder())
            .is_some_and(|prefix| prefix.starts_with('-'))
    })
}

/// Pre-analysed role template token; the role twin of `TokenPlan`.
struct RoleTokenPlan {
    expanded: String,
    /// The token is exactly one role placeholder.
    bare: Option<ToolRole>,
    /// `--flag={role}`: the flag exists only to feed that role.
    bound: Option<ToolRole>,
    /// A bare flag such as `--base`; dropped only when the token directly
    /// after it is the bare placeholder of a role the caller cannot supply.
    bare_flag: bool,
}

/// Resolves a diff/merge template against a role → file mapping.
///
/// The role twin of `resolve_command`, with the same rules swapped in for the
/// editor placeholders:
///
/// * `{file}` and `{line}` are foreign to a diff/merge template; their
///   presence makes the template `Invalid` rather than silently ignored, so a
///   user who pastes an editor template into the diff field gets an error.
/// * Each role placeholder appears at most once — two panes fed the same file
///   is a typo in every real tool's calling convention.
/// * A role required by `kind` (`ToolKind::required_roles`) must appear in the
///   template; absence is a template error (`Invalid` — fix the settings
///   field). The template carries it but the caller cannot supply the file
///   (a 2-pane template pointed at a scenario that demands four inputs) is
///   `MissingRole`, which blames the request instead and renders with its own
///   message key.
/// * Placeholders for optional roles the caller cannot supply drop the whole
///   bare token, the flag bound to it, and a bare flag directly in front of
///   it — the exact `{line}` discipline, which is why the separator set and
///   the plan shape are shared.
pub fn resolve_roles(
    template: &str,
    kind: ToolKind,
    files: impl Fn(ToolRole) -> Option<OsString>,
) -> Result<ToolCommand, ToolLaunchError> {
    let tokens = split_tokens(template);
    if tokens.is_empty() {
        return Err(ToolLaunchError::Missing);
    }
    let refs = tokens.iter().map(String::as_str).collect::<Vec<_>>();
    if refs
        .iter()
        .any(|token| token.contains(PLACEHOLDER_FILE) || token.contains(PLACEHOLDER_LINE))
    {
        return Err(ToolLaunchError::Invalid);
    }
    for role in ToolRole::PLAN_ORDER {
        let count = placeholder_count(&refs, role.placeholder());
        if count > 1 || (count == 0 && kind.required_roles().contains(&role)) {
            return Err(ToolLaunchError::Invalid);
        }
    }
    // Probe each role once instead of inside the token loop. `PLAN_ORDER` is
    // the canonical order (see its doc), so a role's index in that table is
    // its index in `available`; `is_some_and` keeps the lookup panic-free.
    let available = ToolRole::PLAN_ORDER.map(|role| files(role).is_some());
    let has = |role: ToolRole| {
        ToolRole::PLAN_ORDER
            .iter()
            .position(|candidate| *candidate == role)
            .is_some_and(|index| available[index])
    };
    // A required role the template carries but the caller cannot supply makes
    // the launch impossible with this scenario: the request is at fault, not
    // the template (a required role is already guaranteed present in the
    // template by the loop above).
    for role in kind.required_roles() {
        if !has(*role) {
            return Err(ToolLaunchError::MissingRole);
        }
    }
    let mut iter = tokens.into_iter();
    // The first token is the program; a program carrying a dropped placeholder
    // expands toward empty and is rejected below, same as `resolve_command`.
    let program = std::ffi::OsString::from(expand_roles(
        iter.next().unwrap_or_default().as_str(),
        &files,
    ));
    if program.is_empty() {
        return Err(ToolLaunchError::Invalid);
    }
    let plans: Vec<RoleTokenPlan> = iter
        .map(|token| RoleTokenPlan {
            expanded: expand_roles(token.as_str(), &files),
            bare: bare_role(token.as_str()),
            bound: bound_role(token.as_str()),
            // A *truly* bare flag carries no placeholder itself: `--base`
            // exists only to feed the token after it, while `--base={base}`
            // is complete or dropped by the bound-role rule above and must
            // never be eaten by a following token's availability.
            bare_flag: token.starts_with('-') && !token.contains('{'),
        })
        .collect();
    let mut args = Vec::new();
    for index in 0..plans.len() {
        let plan = &plans[index];
        if let Some(role) = plan.bare.or(plan.bound) {
            // An optional role the caller cannot supply: the token and the
            // flag that only it could feed are both meaningless.
            if !has(role) {
                continue;
            }
        }
        if plan.bare_flag
            && plans
                .get(index + 1)
                .and_then(|next| next.bare)
                .is_some_and(|role| !has(role))
        {
            continue;
        }
        if !plan.expanded.is_empty() {
            args.push(std::ffi::OsString::from(plan.expanded.clone()));
        }
    }
    Ok(ToolCommand {
        program,
        args,
        template: template.to_string(),
    })
}

/// Pure preview for diff/merge templates: the exact twin of `preview_command`
/// so the settings test and the launch share one code path (4.10).
pub fn preview_roles(
    raw: Option<&str>,
    kind: ToolKind,
    files: impl Fn(ToolRole) -> Option<std::ffi::OsString>,
) -> Result<String, ToolLaunchError> {
    let template = configured_template(raw).ok_or(ToolLaunchError::Missing)?;
    let command = resolve_roles(template, kind, files)?;
    if is_cmd_wrapper(command.program()) {
        let line = wrapper_command_line(command.program(), command.args())?;
        return Ok(format!("{CMD_EXE} /d /s /c {line}"));
    }
    Ok(command.display())
}

/// One row of the auto-detection table (2.14.4 自动检测常见工具).
///
/// This is a *search specification*, not a decision: it names the executable to
/// look for and the directories each vendor documents as its install location;
/// the caller that owns the file system decides what exists. Nothing is guessed at
/// runtime and no third-party locator crate is pulled in.
///
/// Paths may contain a curly-brace ENV marker that the caller expands from the
/// process environment, because the install root is per-machine: PROGRAMFILES
/// differs per architecture and LOCALAPPDATA per user. Those markers are the
/// documented Windows install roots and the Filesystem Hierarchy Standard locations
/// on POSIX. The folder names (Microsoft VS Code, Beyond Compare 4, KDiff3, Meld)
/// are the default folder each installer creates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolCandidate {
    /// Display name shown in the settings page.
    pub name: &'static str,
    /// Which setting a pick writes to.
    pub kind: ToolKind,
    /// Program names to search for on PATH, in preference order.
    pub path_names: &'static [&'static str],
    /// Absolute program paths to probe on Windows; ENV markers allowed.
    pub windows: &'static [&'static str],
    /// Absolute program paths to probe on macOS and Linux.
    pub posix: &'static [&'static str],
    /// Argument template appended after the quoted program (2.14.4: editor uses
    /// {file} and {line}, a diff tool takes LOCAL and REMOTE plus BASE, a merge
    /// tool adds MERGED).
    pub args: &'static str,
}

/// The detection table. The four products named in 2.14.4 are covered. The editor
/// row is what the P1 editor picker applies; the diff and merge rows are carried
/// now so turning them on in P2 is a UI change rather than a schema change.
/// Terminal has no candidate on purpose: the Git console is the in-product answer
/// (DESIGN.md 2.12.7 「任务中心、Toast、控制台与输入框」) and an external terminal is a preference,
/// not a detection problem.
pub const TOOL_CANDIDATES: &[ToolCandidate] = &[
    ToolCandidate {
        name: "Visual Studio Code",
        kind: ToolKind::Editor,
        // Code.exe is the application, code.cmd is the CLI shim the installer puts
        // on PATH. Preferring the shim would route every launch through cmd.exe,
        // so the executable is listed first.
        path_names: &["Code.exe", "code", "code-insiders"],
        windows: &[
            r"{PROGRAMFILES}\Microsoft VS Code\Code.exe",
            r"{PROGRAMFILES(X86)}\Microsoft VS Code\Code.exe",
            r"{LOCALAPPDATA}\Programs\Microsoft VS Code\Code.exe",
        ],
        posix: &[
            "/usr/share/code/code",
            "/opt/visual-studio-code/bin/code",
            "/var/lib/flatpak/exports/bin/com.visualstudio.code",
        ],
        // -g file:line is the documented goto form and also works for a plain
        // file, which is why one template serves both targets.
        args: "-g {file}:{line}",
    },
    ToolCandidate {
        name: "Beyond Compare",
        kind: ToolKind::Diff,
        path_names: &["bcomp.exe", "bcomp"],
        windows: &[
            r"{PROGRAMFILES}\Beyond Compare 4\bcomp.exe",
            r"{PROGRAMFILES(X86)}\Beyond Compare 4\bcomp.exe",
        ],
        posix: &["/usr/bin/bcompare"],
        args: "{local} {remote}",
    },
    ToolCandidate {
        name: "KDiff3",
        kind: ToolKind::Diff,
        path_names: &["kdiff3.exe", "kdiff3"],
        windows: &[r"{PROGRAMFILES}\KDiff3\bin\kdiff3.exe"],
        posix: &["/usr/bin/kdiff3"],
        args: "{local} {remote} {base}",
    },
    ToolCandidate {
        name: "Meld",
        kind: ToolKind::Merge,
        path_names: &["meld.exe", "meld"],
        windows: &[
            r"{PROGRAMFILES}\Meld\bin\meld.exe",
            r"{LOCALAPPDATA}\Programs\Meld\meld.exe",
        ],
        posix: &["/usr/bin/meld"],
        args: "{local} {remote} {base} {merged}",
    },
];

/// Rows that apply to one setting.
pub fn candidates_for(kind: ToolKind) -> impl Iterator<Item = &'static ToolCandidate> {
    TOOL_CANDIDATES.iter().filter(move |row| row.kind == kind)
}

/// Sample target the settings page previews against (2.14.4 「测试」).
///
/// The settings page has no selected file, and a preview that echoes `{file}`
/// verbatim proves nothing about quoting, so the page previews against a path of
/// the same shape a real target has: absolute, under a directory whose name
/// contains a space on Windows (the case the quoting rules exist for), with line
/// 1, the only line every non-empty file has. The value is display-only: the
/// settings page never launches from it, and a real launch always carries a real
/// repository path.
pub fn sample_target() -> ToolTarget {
    #[cfg(windows)]
    let path = std::path::Path::new(r"C:\Users\Public\My Documents\main.rs");
    #[cfg(not(windows))]
    let path = std::path::Path::new("/home/public/My Documents/main.rs");
    ToolTarget::with_line(path, SAMPLE_LINE)
}

/// Line number used by [`sample_target`].
pub const SAMPLE_LINE: u64 = 1;
/// Splits a candidate path into the ENV marker segments a caller expands, e.g.
/// `{PROGRAMFILES}\app\x.exe` yields `[Env("PROGRAMFILES"),
/// Literal("\\app\\x.exe")]`. Kept pure so the marker syntax has one owner and the
/// caller only has to look up one variable name at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandidatePart<'a> {
    /// Environment variable name between the braces.
    Env(&'a str),
    /// Text between two markers, kept verbatim including its separators.
    Literal(&'a str),
}

pub fn candidate_parts(path: &str) -> Vec<CandidatePart<'_>> {
    let mut parts = Vec::new();
    let mut rest = path;
    loop {
        let Some(open) = rest.find('{') else {
            if !rest.is_empty() {
                parts.push(CandidatePart::Literal(rest));
            }
            return parts;
        };
        if open > 0 {
            parts.push(CandidatePart::Literal(&rest[..open]));
        }
        let Some(close) = rest[open..].find('}') else {
            // Unbalanced marker: treat the remainder as literal so a typo in the
            // table surfaces as a missing file rather than a panic.
            parts.push(CandidatePart::Literal(&rest[open..]));
            return parts;
        };
        parts.push(CandidatePart::Env(&rest[open + 1..open + close]));
        rest = &rest[open + close + 1..];
    }
}

/// The template a detected program turns into: quoted program plus the vendor
/// argument suffix, i.e. exactly what the user would have typed and can still edit
/// by hand. The 测试 button is only meaningful if the stored value is the editable
/// form (2.14.4).
pub fn candidate_template(row: &ToolCandidate, program: &str) -> String {
    format!("{} {}", quote_token(program), row.args)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn path() -> PathBuf {
        PathBuf::from(if cfg!(windows) {
            "D:\\repo\\src\\main.rs"
        } else {
            "/repo/src/main.rs"
        })
    }

    fn os(text: &str) -> OsString {
        OsString::from(text)
    }

    /// Windows install directories contain spaces, which is what the quoting
    /// rules of this module exist for.
    const VS_CODE: &str = r"C:\Program Files\Microsoft VS Code\Code.exe";
    const VS_CODE_QUOTED: &str = r#""C:\Program Files\Microsoft VS Code\Code.exe""#;
    const VS_CODE_TEMPLATE: &str =
        r#""C:\Program Files\Microsoft VS Code\Code.exe" -g {file}:{line}"#;
    const CODE_CMD: &str = r"C:\Program Files\Microsoft VS Code\bin\code.cmd";

    #[test]
    fn quoted_paths_with_spaces_stay_one_token() {
        let command = resolve_command(VS_CODE_TEMPLATE, &ToolTarget::with_line(&path(), 12))
            .expect("resolves");
        assert_eq!(command.program(), OsStr::new(VS_CODE));
        let mut expected = path().into_os_string();
        expected.push(":12");
        assert_eq!(command.args(), [os("-g"), expected]);
    }

    #[test]
    fn unclosed_quote_still_names_the_program() {
        // A half-typed template must not silently truncate the program path.
        let template = r#""C:\tools\my editor{file}"#;
        let command = resolve_command(template, &ToolTarget::file(&path())).expect("resolves");
        assert!(command.args().is_empty());
        let mut expected = OsString::from(r"C:\tools\my editor");
        expected.push(path());
        assert_eq!(command.program(), expected.as_os_str());
    }

    #[test]
    fn quote_token_round_trips_through_the_splitter() {
        assert_eq!(quote_token("code"), "code");
        assert_eq!(quote_token(VS_CODE), VS_CODE_QUOTED);
        assert_eq!(split_tokens(VS_CODE_QUOTED), [VS_CODE]);
    }

    #[test]
    fn blank_templates_count_as_unset() {
        assert_eq!(configured_template(None), None);
        assert_eq!(configured_template(Some("")), None);
        assert_eq!(configured_template(Some("   ")), None);
        assert_eq!(
            configured_template(Some("  code {file}  ")),
            Some("code {file}")
        );
    }

    #[test]
    fn missing_and_invalid_are_distinct() {
        let target = ToolTarget::file(&path());
        assert_eq!(
            resolve_command("   ", &target),
            Err(ToolLaunchError::Missing)
        );
        // No {file} at all, and a repeated one, both fail to address one file.
        assert_eq!(
            resolve_command("code --status", &target),
            Err(ToolLaunchError::Invalid)
        );
        assert_eq!(
            resolve_command("code {file} {file}", &target),
            Err(ToolLaunchError::Invalid)
        );
    }

    #[test]
    fn template_becomes_an_argument_array() {
        let command = resolve_command("idea64.exe diff --path {file}", &ToolTarget::file(&path()))
            .expect("resolves");
        assert_eq!(command.program(), OsStr::new("idea64.exe"));
        assert_eq!(
            command.args(),
            [os("diff"), os("--path"), path().into_os_string()]
        );
        assert_eq!(command.template(), "idea64.exe diff --path {file}");
    }

    #[test]
    fn line_placeholder_is_used_when_known() {
        let command = resolve_command("code -g {file}:{line}", &ToolTarget::with_line(&path(), 42))
            .expect("resolves");
        let mut expected = path().into_os_string();
        expected.push(":42");
        assert_eq!(command.args(), [os("-g"), expected]);
    }

    #[test]
    fn line_placeholder_is_dropped_with_its_separator_when_unknown() {
        // The documented {file}:{line} template must keep working for a double
        // click, where no line number exists.
        let command =
            resolve_command("code -g {file}:{line}", &ToolTarget::file(&path())).expect("resolves");
        assert_eq!(command.args(), [os("-g"), path().into_os_string()]);

        // The flag form collapses completely instead of passing a bare --line.
        let flag = resolve_command("code --line={line} {file}", &ToolTarget::file(&path()))
            .expect("resolves");
        assert_eq!(flag.args(), [path().into_os_string()]);

        // IntelliJ uses a separate value token; flag and value leave together.
        let spaced = resolve_command(
            "idea64.exe --line {line} {file}",
            &ToolTarget::file(&path()),
        )
        .expect("resolves");
        assert_eq!(spaced.args(), [path().into_os_string()]);
    }

    #[test]
    fn line_flags_survive_when_the_line_is_known() {
        let target = ToolTarget::with_line(&path(), 7);
        assert_eq!(
            resolve_command("code --line={line} {file}", &target)
                .expect("resolves")
                .args(),
            [os("--line=7"), path().into_os_string()]
        );
        assert_eq!(
            resolve_command("idea64.exe --line {line} {file}", &target)
                .expect("resolves")
                .args(),
            [os("--line"), os("7"), path().into_os_string()]
        );
    }

    #[test]
    fn unrelated_flags_are_never_dropped() {
        // Only the flag that feeds {line} may disappear; -g and --diff stay.
        let command =
            resolve_command("code -g {file} --diff", &ToolTarget::file(&path())).expect("resolves");
        assert_eq!(
            command.args(),
            [os("-g"), path().into_os_string(), os("--diff")]
        );
    }

    #[test]
    fn shell_metacharacters_stay_literal() {
        let command = resolve_command("code {file} && rm -rf /", &ToolTarget::file(&path()))
            .expect("resolves");
        // No shell is involved, so && is one inert argument.
        assert_eq!(
            command.args(),
            [
                path().into_os_string(),
                os("&&"),
                os("rm"),
                os("-rf"),
                os("/")
            ]
        );
        assert!(command.display().contains("&&"));
    }

    #[test]
    fn substituted_text_is_never_reexpanded() {
        let mut weird = path().into_os_string();
        weird.push(PLACEHOLDER_FILE);
        let target = ToolTarget {
            path: weird.clone(),
            line: None,
        };
        let command = resolve_command("code {file}", &target).expect("resolves");
        assert_eq!(command.args(), [weird]);
    }

    #[test]
    fn program_may_be_a_wrapped_path() {
        let command =
            resolve_command("{file} --self-test", &ToolTarget::file(&path())).expect("resolves");
        assert_eq!(command.program(), path().as_os_str());
        assert_eq!(command.args(), [os("--self-test")]);
    }

    #[test]
    fn cmd_wrapper_line_quotes_every_dangerous_token() {
        let line = wrapper_command_line(
            OsStr::new(CODE_CMD),
            &[path().into_os_string(), os("-g"), os("a&b|c.rs")],
        )
        .expect("wrappers are supported");
        let mut expected = String::from(r#""C:\Program Files\Microsoft VS Code\bin\code.cmd""#);
        expected.push(' ');
        expected.push_str(&path().to_string_lossy());
        expected.push_str(" -g ");
        expected.push_str(r#""a&b|c.rs""#);
        // cmd never sees a bare & or | that came from a repository file name.
        assert_eq!(line, expected);
    }

    #[test]
    fn percent_names_are_refused_for_wrappers() {
        // Percent expansion survives cmd quoting, so such names are not handed
        // to a wrapper at all.
        let error = wrapper_command_line(OsStr::new("code.cmd"), &[os("%USERPROFILE%.rs")])
            .expect_err("refused");
        assert_eq!(error, ToolLaunchError::UnsafeName);
        assert_eq!(error.message_key(), "tools.name_unsupported");
    }

    #[test]
    fn settings_keys_name_the_configured_setting() {
        assert_eq!(ToolKind::Editor.settings_key(), "tools.external_editor");
        assert_eq!(ToolKind::Diff.settings_key(), "tools.diff_tool");
        assert_eq!(ToolKind::Merge.settings_key(), "tools.merge_tool");
        assert_eq!(ToolKind::Terminal.settings_key(), "tools.terminal");
    }

    #[test]
    fn message_keys_are_a_stable_contract() {
        assert_eq!(
            ToolLaunchError::Missing.message_key(),
            "tools.not_configured"
        );
        assert_eq!(
            ToolLaunchError::Invalid.message_key(),
            "tools.template_invalid"
        );
        assert_eq!(
            ToolLaunchError::UnsafeName.message_key(),
            "tools.name_unsupported"
        );
        assert_eq!(
            ToolLaunchError::MissingRole.message_key(),
            "tools.role_missing"
        );
    }

    /// 2.14.4 names the products explicitly; the table is that contract.
    #[test]
    fn detection_covers_the_documented_products() {
        let names = TOOL_CANDIDATES
            .iter()
            .map(|row| row.name)
            .collect::<Vec<_>>();
        for expected in ["Visual Studio Code", "Beyond Compare", "KDiff3", "Meld"] {
            assert!(names.contains(&expected), "missing {expected}");
        }
    }

    #[test]
    fn editor_candidates_resolve_through_the_validator() {
        let editors = candidates_for(ToolKind::Editor).collect::<Vec<_>>();
        assert_eq!(editors.len(), 1);
        assert_eq!(editors[0].args, "-g {file}:{line}");
        // A detected value has to be launchable by the same rules a hand-typed one
        // is checked against, otherwise detected would not mean usable.
        let template = candidate_template(editors[0], VS_CODE);
        let command =
            resolve_command(&template, &ToolTarget::with_line(&path(), 3)).expect("launches");
        assert_eq!(command.program(), OsStr::new(VS_CODE));
        let mut expected = path().into_os_string();
        expected.push(":3");
        assert_eq!(command.args(), [os("-g"), expected]);
    }

    #[test]
    fn diff_and_merge_rows_address_their_placeholders() {
        for row in candidates_for(ToolKind::Diff).chain(candidates_for(ToolKind::Merge)) {
            assert!(row.args.contains("{local}"), "{} lacks LOCAL", row.name);
            assert!(row.args.contains("{remote}"), "{} lacks REMOTE", row.name);
        }
        let meld = candidates_for(ToolKind::Merge).next().expect("meld row");
        assert!(meld.args.contains("{base}"));
        assert!(meld.args.contains("{merged}"));
    }

    #[test]
    fn candidate_paths_split_at_env_markers() {
        assert_eq!(
            candidate_parts(r"{PROGRAMFILES(X86)}\Microsoft VS Code\Code.exe"),
            vec![
                CandidatePart::Env("PROGRAMFILES(X86)"),
                CandidatePart::Literal(r"\Microsoft VS Code\Code.exe"),
            ]
        );
        assert_eq!(
            candidate_parts("/usr/bin/meld"),
            vec![CandidatePart::Literal("/usr/bin/meld")]
        );
        // Unbalanced markers degrade to a literal instead of panicking.
        assert_eq!(
            candidate_parts("{BROKEN"),
            vec![CandidatePart::Literal("{BROKEN")]
        );
    }

    /// The preview line is what the confirmation dialog shows, so it has to carry
    /// the cmd.exe flattening already and still execute nothing (4.10).
    #[test]
    fn preview_reports_the_flattened_wrapper_line() {
        let template = format!("{} {}", quote_token(CODE_CMD), PLACEHOLDER_FILE);
        let preview =
            preview_command(Some(&template), &ToolTarget::file(&path())).expect("previews");
        assert_eq!(
            preview,
            format!(
                "{CMD_EXE} /d /s /c {} {}",
                quote_token(CODE_CMD),
                path().to_string_lossy()
            )
        );
    }

    #[test]
    fn preview_of_an_executable_joins_the_argument_array() {
        let preview = preview_command(Some(VS_CODE_TEMPLATE), &ToolTarget::with_line(&path(), 7))
            .expect("previews");
        assert_eq!(
            preview,
            format!("{VS_CODE} -g {}:7", path().to_string_lossy())
        );
    }

    #[test]
    fn preview_refuses_percent_names_for_wrappers() {
        let template = format!(
            "{} %USERPROFILE%{}",
            quote_token(CODE_CMD),
            PLACEHOLDER_FILE
        );
        let error =
            preview_command(Some(&template), &ToolTarget::file(&path())).expect_err("refused");
        assert_eq!(error, ToolLaunchError::UnsafeName);
    }

    #[test]
    fn preview_of_an_unset_template_is_not_configured() {
        for raw in [None, Some("  ")] {
            let error = preview_command(raw, &ToolTarget::file(&path())).expect_err("unset");
            assert_eq!(error, ToolLaunchError::Missing);
        }
    }
}
