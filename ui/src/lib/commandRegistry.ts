/**
 * The command palette registry (DESIGN.md 2.9.3 「技术」: 命令注册表
 * （id / 标题 / 上下文条件 / 快捷键 / 执行器）, merged with the
 * 2.12.8 `CommandRegistry: id / labelKey / icon / shortcut / enabledWhen / run`
 * shape per DESIGN.md 2.12.8 「与 2.9.3 命令注册表合并」).
 *
 * Deliberately pure — no React, no antd, no stores, no `components/` import —
 * so `ui/src/lib/__tests__/commandRegistry.test.ts` can assert the whole
 * availability matrix (项、顺序、禁用原因, DESIGN.md 2.12.8 测试) in plain node
 * without a DOM. Two consequences of that purity, both load-bearing:
 *
 * - Titles are stored as i18n KEYS, never resolved strings. The palette
 *   re-renders on language switch (CommandPalette holds `t` from
 *   `useTranslation`); a string captured at registry-build time would freeze
 *   the language of every title. `resolvePaletteCommands` takes the translate
 *   function as a parameter so resolution stays at the call site.
 * - The EXECUTOR is not stored here. A `run` closure would have to capture
 *   store actions (DESIGN.md 2.12.7 命令执行统一走 dispatcher), which is exactly
 *   the store import this module must not do. Consumers key executors by
 *   command id in a `Record<PaletteCommandId, () => void>`, which makes the
 *   compiler prove every registry entry has exactly one executor.
 *
 * `icon` from the 2.12.8 shape is intentionally absent: the palette renders no
 * icon slot today, and a field nothing reads drifts. It lands with the
 * context-menu host that needs it (2.12.8 buildMenu), not before.
 *
 * Registry size: 47 commands (24 git / 18 view / 5 settings), one per
 * user-facing action the app exposes today — the same inventory the palette
 * component hand-wrote before this module existed, carried over unchanged
 * including authoring order, which doubles as the same-rank tie-break
 * priority (see the sort comment in CommandPalette.rows). The two additions
 * are the commands the keyboard table proved existed but the registry did not
 * list: the palette's own Ctrl+Shift+P, and the commit-options button Ctrl+O
 * really pressed (see lib/shortcuts.ts). After that the inventory grew by the
 * entry points the surfaces lacked: the 3-way staging editor (DESIGN.md 2.11.2) and the two
 * ignore-file editors (2.11.1 「编辑入口」, gap ④), the latter because
 * `.git/info/exclude` has no row anywhere to right-click.
 */
import { shortcutForCommand } from './shortcuts';
// The direction copy table, so the palette title and the toolbar button are the
// same literal. This does not breach the module's purity contract: lib/stageScope
// imports only *types* (its store reference is `import type`), so nothing but data
// arrives on this module's runtime path — `node --test` still loads the registry
// with no DOM and no store.
import { HUNK_WRITE_UNSUPPORTED_SCOPE, STAGE_DIRECTION_COPY, type StageDirection } from './stageScope';

/** The three DESIGN.md 2.9.3 分组: Git / 视图 / 设置. */
export type PaletteGroup = 'git' | 'view' | 'settings';

/**
 * Availability input. Every guard below is a pure function of this record,
 * which the consumer derives from the stores in one place; a test constructs
 * the object literally. Keep it to data the palette actually consults —
 * adding a field nobody reads is how registries rot.
 */
export interface PaletteContext {
  /** A repository tab is open (AppStore.activeRepoId is set). */
  readonly hasRepo: boolean;
  /** The diff viewer has an active tab (DiffStore.activeTabId is set). */
  readonly hasActiveDiff: boolean;
  /** Ignored files are currently listed (AppStore.showIgnored). */
  readonly showIgnored: boolean;
  /**
   * The active diff tab's scope permits the 3-way staging editor
   * (`tabScope(activeTab).threeWayStagable`). Carried as the resolved
   * boolean rather than the tab kind because the palette's context is booleans
   * only — no path, no id — so the executor cannot re-derive it, and the guard
   * must be a pure function of this record (see the module header).
   */
  readonly threeWayStagable: boolean;
  /**
   * The active diff tab compares the pair a hunk-level write projects
   * (`tabScope(activeTab).hunkWritable`). This is the axis that decides whether
   * the command exists here at all, and it is deliberately NOT folded into
   * `hunkDirection`: a commit tab has no direction *and* no hunk write, but the
   * two facts have different reasons and therefore different copy (see
   * `HUNK_WRITE_UNSUPPORTED_SCOPE` in lib/stageScope), and a future read-only tab
   * over a HEAD-vs-something pair would have the write without the direction.
   */
  readonly hunkWritable: boolean;
  /**
   * Which index write the active diff tab performs, or null for a viewer
   * (`tabScope(activeTab).direction`). The hunk command's TITLE reads this,
   * because 「暂存已包含的变更块」 on a staged tab is a promise the tab cannot keep —
   * that tab takes hunks back out. Same resolution-at-the-call-site reason as
   * `threeWayStagable`: the palette holds `t`, the registry holds keys.
   */
  readonly hunkDirection: StageDirection | null;
  /**
   * This window is a detached Diff pane (DESIGN.md 缺口二 / D75). Optional rather
   * than required for the same reason `disabled` is: the four guards that read it
   * treat "absent" as "not a pane", so the record every existing test and caller
   * already builds stays valid, and the one consumer that knows its window role
   * (`CommandPalette`) is the only place allowed to set it.
   *
   * It is one boolean because the palette's contract is booleans only (see the
   * header): the pane's *fact* is "this window shows one comparison and none of the
   * application chrome", and each refusal below is that one fact seen from a
   * different command — not four separate facts someone has to keep in sync.
   */
  readonly detached?: boolean;
}

/** Exhaustive id union — `Record<PaletteCommandId, () => void>` in the consumer. */
export type PaletteCommandId =
  | 'open'
  | 'clone'
  | 'init'
  | 'fetch'
  | 'fetch-all'
  | 'pull'
  | 'push'
  | 'refresh'
  | 'rollback'
  | 'stash'
  | 'worktree-add'
  | 'new-branch'
  | 'new-tag'
  | 'remotes'
  | 'op-history'
  | 'show-reflog'
  | 'apply-patch'
  /**
   * The two ignore files, as two commands rather than one "Edit ignore file"
   * that guesses. A palette entry has no selection to route, so a single entry
   * would have to pick a file for the user — and for a scoped `.gitignore`, or
   * for someone who meant the exclude file and got the tracked one, the guess
   * writes to versioned state they did not choose. `toggle-ignored` already
   * shows the list the rows come from, which is where a scoped file is reached.
   */
  | 'edit-gitignore'
  | 'edit-exclude'
  | 'git-console'
  | 'interactive-rebase'
  | 'goto-ref'
  | 'stage-hunks'
  | 'toggle-blame'
  | 'task-center'
  | 'expand'
  | 'collapse'
  | 'group-dir'
  | 'group-module'
  | 'focus-commit'
  | 'focus-search'
  | 'toggle-ignored'
  | 'reset-layout'
  | 'settings'
  | 'theme-light'
  | 'theme-dark'
  | 'theme-system'
  | 'language'
  | 'log-tab'
  | 'worktree-tab'
  | 'submodule-tab'
  | 'lfs-tab'
  | 'close-diff'
  | 'close-repo'
  | 'open-palette'
  | 'open-commit-options'
  | 'compare-three-way';

/** Title as a key, or a context-derived choice between keys (toggle-style commands). */
export type PaletteLabelKey = string | ((ctx: PaletteContext) => string);

export interface PaletteCommandDef {
  readonly id: PaletteCommandId;
  readonly group: PaletteGroup;
  readonly labelKey: PaletteLabelKey;
  /**
   * Availability as data (DESIGN.md 2.9.3 执行: 不可用命令置灰并显示原因):
   * return an i18n reason key when the command cannot run (undefined = OK).
   * Disabled commands STAY IN THE LIST — the rule is disable-with-reason,
   * never hide.
   */
  readonly disabled?: (ctx: PaletteContext) => string | undefined;
}

const needsRepo = (ctx: PaletteContext): string | undefined => (ctx.hasRepo ? undefined : 'palette.needsRepo');
const needsDiff = (ctx: PaletteContext): string | undefined => (ctx.hasActiveDiff ? undefined : 'palette.noDiff');
/**
 * Whether this refusal is the detached-pane one.
 *
 * A helper rather than `ctx.detached ? … : …` at each site for the reason the whole
 * module exists: one rule, one spelling, four rows.
 */
const inDetachedPane = (ctx: PaletteContext): boolean => ctx.detached === true;
/**
 * Rows whose target component a detached Diff pane does not mount (DESIGN.md
 * 缺口二). The commit panel is the whole surface these commands act on — the change
 * tree and its grouping, the message box, the options button, the rollback dialog
 * (2.10) — and this window has no commit panel and no way to get one.
 */
const noCommitPanelSurface = (ctx: PaletteContext): string | undefined =>
  inDetachedPane(ctx) ? 'palette.detachedNoCommitPanel' : undefined;
/**
 * The three rows that attach a repository — open, clone, init (DESIGN.md 缺口二).
 *
 * These are refused in a detached pane even though every one of them *runs* here: the
 * dialog mounts, the engine opens the repository, and then the result is a repository
 * this window has no way to name. The pane has no tab strip, so the newly opened
 * repository cannot be selected, listed or closed, and `DiffArea` reads the window's
 * active repository — the pane would silently retarget away from the comparison its
 * title bar names, which is the one outcome worse than not running the command.
 * Opening repositories is the main window's job precisely because that is where the
 * inventory is visible; the refusal says so rather than pretending the command is
 * broken.
 *
 * Note what is NOT refused: the operations that address the repository this pane is
 * already showing (fetch, push, stash, branch/tag, the ignore files, the console).
 * Their dialogs name their repository, and a window that can stage individual hunks
 * from its diff (2.12.5) cannot coherently claim it is too delicate to commit.
 */
const needsOpenableInventory = (ctx: PaletteContext): string | undefined =>
  inDetachedPane(ctx) ? 'palette.detachedSingleComparison' : undefined;
/**
 * The task centre is anchored in the status bar (2.9.8), and a detached pane has no
 * status bar: its own frame is the comparison, with no strip of application chrome to
 * hold the button. Long operations started from this window still report in the main
 * window's task centre, which is why the sentence is about the surface rather than the
 * job — the job runs fine here, only its progress list lives elsewhere.
 */
const needsTaskCenterSurface = (ctx: PaletteContext): string | undefined =>
  inDetachedPane(ctx) ? 'palette.detachedNoTaskCenter' : undefined;
/**
 * Closing a *repository* is refused in a detached pane even though the repository is
 * open and the row's normal guard passes. Two independent reasons, one sentence:
 * the engine keys a session by canonical repository path (DESIGN.md 4.7), so this
 * window's close takes the session away from the main window's tab as well — and the
 * pane itself would be left with no repository and no tab strip to get one back.
 * `close-diff` stays available by contrast: a Diff tab is per-window state, the
 * session is shared. That difference is the whole content of this guard.
 *
 * There is deliberately no `needsRepo` leg: the row must stay usable for a tab whose
 * path could not be opened (5.10 — its `repoId` is null but the user still wants it
 * out of the strip), so the guard cannot read `hasRepo`. In a detached pane a missing
 * repository is not reachable through this row anyway — the pane has no strip.
 */
const needsPrivateSession = (ctx: PaletteContext): string | undefined =>
  inDetachedPane(ctx) ? 'palette.detachedSharedSession' : undefined;
/**
 * The 3-way editor needs a tab AND a scope that writes the index. Two reasons,
 * in that order, because they are different dead ends: with no diff open there
 * is no file to name, and with a commit/stash tab the file is named but the
 * middle column would promise a write the scope does not have. The second
 * reuses `diff.threeWayUnsupportedScope` — the menu hint for the same refusal —
 * so the palette and the right-click menu cannot word one rule two ways.
 */
const needsThreeWay = (ctx: PaletteContext): string | undefined =>
  !ctx.hasActiveDiff ? 'palette.noDiff' : ctx.threeWayStagable ? undefined : 'diff.threeWayUnsupportedScope';

/**
 * The hunk-tier sibling of `needsThreeWay`, in the same two-step shape: no tab
 * names no file, and a tab whose comparison is not the pair a hunk write
 * projects has nothing to move.
 *
 * `hunkWritable` rather than `hunkDirection`, because the reason must be the
 * *scope* fact. The direction decides the title, and a no-direction tab is
 * already covered by `hunkWritable: false` in every scope today — the one
 * exception is a viewer tab over a HEAD-vs-something pair, which would be
 * offered with the neutral legacy title rather than refused with a sentence about
 * a write it could perform. Deriving availability from the direction instead
 * would refuse that tab by accident the day such a scope lands.
 */
const needsHunkWrite = (ctx: PaletteContext): string | undefined =>
  !ctx.hasActiveDiff ? 'palette.noDiff' : ctx.hunkWritable ? undefined : HUNK_WRITE_UNSUPPORTED_SCOPE;

/**
 * Registry order == the tie-break priority list the palette sorts stable against.
 *
 * No `shortcut` field here by design: displayed shortcuts come from the binding
 * table (`shortcutForCommand` in resolve below). A hand-written string per
 * command is what let the old registry advertise `Ctrl+O` for "Open
 * repository…" while the app hub bound Ctrl+O to the commit-options button —
 * two sources of truth, and the prose one lost. A command shows a shortcut only
 * when lib/shortcuts.ts actually binds one.
 */
export const PALETTE_COMMANDS: readonly PaletteCommandDef[] = [
  { id: 'open', group: 'git', labelKey: 'palette.openRepo', disabled: needsOpenableInventory },
  { id: 'clone', group: 'git', labelKey: 'palette.clone', disabled: needsOpenableInventory },
  { id: 'init', group: 'git', labelKey: 'palette.initRepo', disabled: needsOpenableInventory },
  { id: 'fetch', group: 'git', labelKey: 'palette.fetch' },
  // 「获取全部远程」 is all of *this* repository's remotes (`fetchAll` in App.tsx
  // dispatches against `activeRepoId`), so the pane has everything it needs and the
  // row stays live — unlike the rows above, which address a surface this window omits.
  { id: 'fetch-all', group: 'git', labelKey: 'palette.fetchAll' },
  { id: 'pull', group: 'git', labelKey: 'palette.pull' },
  { id: 'push', group: 'git', labelKey: 'palette.push' },
  { id: 'refresh', group: 'git', labelKey: 'palette.refresh' },
  // The rollback dialog is opened by the commit panel's own listener (2.10): the
  // file list a rollback selects from is the change tree, so this row addresses a
  // component the pane does not mount.
  { id: 'rollback', group: 'git', labelKey: 'palette.rollback', disabled: noCommitPanelSurface },
  { id: 'stash', group: 'git', labelKey: 'palette.stash' },
  { id: 'worktree-add', group: 'git', labelKey: 'palette.worktreeAdd', disabled: needsRepo },
  { id: 'new-branch', group: 'git', labelKey: 'palette.newBranch' },
  { id: 'new-tag', group: 'git', labelKey: 'palette.newTag' },
  { id: 'remotes', group: 'git', labelKey: 'palette.remotes' },
  { id: 'op-history', group: 'git', labelKey: 'palette.operationHistory', disabled: needsRepo },
  { id: 'show-reflog', group: 'git', labelKey: 'palette.showReflog', disabled: needsRepo },
  { id: 'apply-patch', group: 'git', labelKey: 'palette.applyPatch', disabled: needsRepo },
  // Gap ④ (DESIGN.md 2.11.1 「编辑入口」). The exclude file needs its own entry
  // because it has no row anywhere to right-click: `.git` is filtered out of the
  // untracked listing on purpose, so without this command the file would only be
  // reachable as a write target ("Add to …"), never as something to read.
  { id: 'edit-gitignore', group: 'git', labelKey: 'palette.editGitignore', disabled: needsRepo },
  { id: 'edit-exclude', group: 'git', labelKey: 'palette.editExclude', disabled: needsRepo },
  { id: 'git-console', group: 'git', labelKey: 'palette.gitConsole', disabled: needsRepo },
  { id: 'interactive-rebase', group: 'git', labelKey: 'palette.interactiveRebase', disabled: needsRepo },
  // §5.4 Go to Hash / Branch / Tag. Lives in the log pane's toolbar dialog, so
  // the repo is the only precondition: the dialog itself decides whether the
  // typed target is loaded, scoped, or an explicit hash filter.
  { id: 'goto-ref', group: 'git', labelKey: 'palette.gotoRef', disabled: needsRepo },
  {
    id: 'stage-hunks',
    group: 'git',
    // Same key pair the toolbar button prints (lib/stageScope's hunk copy), so the
    // palette can never advertise 「暂存已包含的变更块」 on a tab whose button says
    // 「取消暂存已包含的变更块」. With no direction there is no write to name, and the
    // neutral legacy title stands (see `needsHunkWrite` for why it is also the
    // disabled case for every no-direction tab today).
    labelKey: (ctx) =>
      ctx.hunkDirection === null
        ? 'palette.stageIncludedHunks'
        : STAGE_DIRECTION_COPY[ctx.hunkDirection].hunkToolbarKey,
    disabled: needsHunkWrite,
  },
  // The 3-way editor's keyboard/palette entry (DESIGN.md 2.11.2). Sits beside
  // `stage-hunks` because that is what it is: the finer instrument of the same
  // write. Label reuses the menu key `diff.compareThreeWay` rather than minting
  // `palette.compareThreeWay` — one action, one wording, and the module header
  // names wording drift as the failure mode to design against.
  { id: 'compare-three-way', group: 'git', labelKey: 'diff.compareThreeWay', disabled: needsThreeWay },
  { id: 'toggle-blame', group: 'view', labelKey: 'palette.toggleBlame', disabled: needsDiff },
  { id: 'task-center', group: 'view', labelKey: 'palette.taskCenter', disabled: needsTaskCenterSurface },
  {
    id: 'expand',
    group: 'view',
    labelKey: 'palette.expand',
    // The change tree lives in the panel; with it hidden this command has no
    // target, so it says so instead of doing nothing.
    disabled: noCommitPanelSurface,
  },
  { id: 'collapse', group: 'view', labelKey: 'palette.collapse', disabled: noCommitPanelSurface },
  // Both grouping modes render only in the commit panel's change tree (and the
  // rollback dialog, which the pane lacks for the same reason), so in a detached
  // pane they would write shared application state that no surface here displays.
  { id: 'group-dir', group: 'view', labelKey: 'palette.groupDirectory', disabled: noCommitPanelSurface },
  { id: 'group-module', group: 'view', labelKey: 'palette.groupModule', disabled: noCommitPanelSurface },
  { id: 'focus-commit', group: 'view', labelKey: 'palette.focusCommit', disabled: noCommitPanelSurface },
  { id: 'focus-search', group: 'view', labelKey: 'palette.focusSearch' },
  {
    id: 'toggle-ignored',
    group: 'view',
    labelKey: (ctx) => (ctx.showIgnored ? 'palette.hideIgnored' : 'palette.showIgnored'),
    // The listing lives in the commit panel; toggling it while the panel is
    // hidden would change nothing the user can see (DESIGN.md 2.9.3).
    disabled: noCommitPanelSurface,
  },
  { id: 'reset-layout', group: 'view', labelKey: 'palette.resetLayout' },
  { id: 'settings', group: 'settings', labelKey: 'palette.settings' },
  { id: 'theme-light', group: 'settings', labelKey: 'palette.themeLight' },
  { id: 'theme-dark', group: 'settings', labelKey: 'palette.themeDark' },
  { id: 'theme-system', group: 'settings', labelKey: 'palette.themeSystem' },
  { id: 'language', group: 'settings', labelKey: 'palette.language' },
  { id: 'log-tab', group: 'view', labelKey: 'palette.logTab' },
  { id: 'worktree-tab', group: 'view', labelKey: 'palette.worktreeTab' },
  { id: 'submodule-tab', group: 'view', labelKey: 'palette.submoduleTab' },
  // Same "surface lacked the entry point" addition as worktree/submodule above:
  // the LFS pane (D88) is mounted on the tab strip but had no palette row, so a
  // keyboard-only user could not name it.
  { id: 'lfs-tab', group: 'view', labelKey: 'palette.lfsTab' },
  { id: 'close-diff', group: 'view', labelKey: 'palette.closeDiff' },
  { id: 'close-repo', group: 'view', labelKey: 'palette.closeRepo', disabled: needsPrivateSession },
  // The two commands the binding table proved existed but this list did not
  // carry (see the header note): the palette's own key, and the button Ctrl+O
  // has always pressed. They sit at the end of the view block so existing
  // registry-order tie-breaks are untouched.
  { id: 'open-palette', group: 'view', labelKey: 'palette.open' },
  {
    id: 'open-commit-options',
    group: 'view',
    labelKey: 'palette.openCommitOptions',
    // The executor presses the options button by element id, and that button is
    // rendered by the commit panel — the same absent component as the rest of
    // this block, so the row would otherwise advertise a shortcut that silently
    // finds no element here.
    disabled: noCommitPanelSurface,
  },
];

/**
 * A registry entry with its i18n keys resolved for one render: the shape the
 * palette list renders. `reason` is present only while the command is
 * unavailable (DESIGN.md 2.9.3: greyed out with the reason, never hidden).
 */
export interface ResolvedPaletteCommand {
  readonly id: PaletteCommandId;
  readonly label: string;
  readonly group: PaletteGroup;
  readonly shortcut?: string;
  readonly reason?: string;
}

/**
 * Resolve every command against one context. `translate` is the caller's `t`
 * (or, in tests, the identity function — which is how the tests assert the
 * reason KEYS without standing up i18next). Resolution runs per render, so a
 * language switch retitles the list immediately.
 *
 * `shortcut` is NOT translated and NOT authored here: `shortcutForCommand`
 * derives it from the lib/shortcuts binding table (platform-neutral `Ctrl`
 * spelling — lib/platform.displayShortcut renders Cmd on macOS, and `F5`
 * passes through as the one functional key), so what the list shows is always
 * what the app actually binds.
 */
export function resolvePaletteCommands(
  ctx: PaletteContext,
  translate: (key: string) => string,
): ResolvedPaletteCommand[] {
  return PALETTE_COMMANDS.map((def) => {
    const reasonKey = def.disabled?.(ctx);
    const shortcut = shortcutForCommand(def.id);
    return {
      id: def.id,
      label: translate(typeof def.labelKey === 'function' ? def.labelKey(ctx) : def.labelKey),
      group: def.group,
      ...(shortcut === undefined ? {} : { shortcut }),
      ...(reasonKey === undefined ? {} : { reason: translate(reasonKey) }),
    };
  });
}

/**
 * The availability context a detached Diff pane presents when it can have everything it
 * can have: a repository, an on-screen comparison, and the `showIgnored` flag left ON —
 * it is shared with the main window, so this window really does read it true while the
 * components it describes are absent. That is precisely the state a chord can be pressed
 * in. Field-for-field it is the `DETACHED` fixture of `__tests__/commandRegistry.test.ts`,
 * and the two must stay equal: the test asserts that every guard is silent for the same
 * record minus `detached`, so this can only ever produce a pane-shaped refusal.
 */
const DETACHED_PANE_CONTEXT: PaletteContext = {
  hasRepo: true,
  hasActiveDiff: true,
  showIgnored: true,
  threeWayStagable: true,
  hunkWritable: true,
  hunkDirection: 'stage',
  detached: true,
};

/**
 * The refusal sentence the keyboard hub should print for `commandId` in a detached pane,
 * or undefined when the pane runs the chord normally (DESIGN.md 缺口二).
 *
 * Derived from the guards rather than spelled out as a list of command ids, for the same
 * reason the palette derives its displayed shortcut from lib/shortcuts: a second table
 * naming the refused rows is a second thing to keep in sync, and the registry already
 * owns the answer. Because every guard is a pure function of the context and every guard
 * is silent for {@link DETACHED_PANE_CONTEXT} apart from the four detached ones (pinned
 * by the refusal-map test), a transient reason like 「请先展开提交面板」 cannot leak out of
 * this function — a key is never scolded for a state the user could actually fix.
 *
 * Takes a `string`, not `PaletteCommandId`: the caller has the keyboard table's
 * `commandId?: string`, and an unknown id answering "no refusal" is the right fallback —
 * a binding that grows a palette twin later is refused or not by the registry alone.
 */
export function detachedRefusalFor(commandId: string): string | undefined {
  const def = PALETTE_COMMANDS.find((entry) => entry.id === commandId);
  return def?.disabled?.(DETACHED_PANE_CONTEXT);
}
