/**
 * Pure builders for the two DESIGN.md 2.12.5 right-click menus DiffArea opens
 * when the content under the pointer has no addressable text line: the
 * blank-area display-option menu and the file-level menu for non-text diffs
 * (image / binary / oversized / absent).
 *
 * They live here, not inline, because their correctness is STRUCTURAL — which
 * rows exist, which are disabled, which reason a disabled row must state — and
 * `__tests__/diff-viewer-menus.test.ts` pins that table in a plain Node
 * process without a React renderer (the same reason lib/editMenu.ts exists).
 * DiffArea supplies the live i18n function, settings scope and store callbacks;
 * the builders only compute the entry list. `threeWayItem` lives here too
 * because it is one row shared by every Diff menu — a per-surface copy is how
 * "when may this run" starts to disagree between two menus on the same file.
 */
import type { DiffSettings, HighlightLevel } from '../../api/types';
import { item, separator, type MenuEntry } from '../common/ContextMenu';
import { STAGE_DIRECTION_COPY, lineActionLabel, revertHunkHintKeyForNonText, type StageScope } from '../../lib/stageScope';

/**
 * The five levels the engine's `HighlightLevel` accepts (api/types.ts). The
 * keys are spelled as literals, not derived, so `scripts/check-i18n.mjs` can
 * resolve every one — a template would let a missing translation ship.
 */
export const HIGHLIGHT_OPTIONS: { value: HighlightLevel; key: string }[] = [
  { value: 'lines', key: 'diff.highlightLines' },
  { value: 'words', key: 'diff.highlightWords' },
  { value: 'split_changes', key: 'diff.highlightSplit' },
  { value: 'characters', key: 'diff.highlightCharacters' },
  { value: 'none', key: 'diff.highlightNone' },
];

export interface BlankMenuOptions {
  translate: (key: string) => string;
  /** The EFFECTIVE diff view of this repository (2.13.1 作用域), resolved by the caller. */
  settings: DiffSettings;
  /** Writes back through the same scope lane the ⚙ menu uses. */
  patch: (patch: Partial<DiffSettings>) => void;
  /**
   * The 「在独立窗口显示 Diff」 row (DESIGN.md 缺口二), or nothing.
   *
   * Optional for the same reason {@link FileMenuOptions.edit} is: this module decides
   * the table's shape and must stay free of store access, while whether a detach can
   * run is a fact about windows and lives in `lib/diffDetach`. Every production caller
   * supplies it; a caller that omits it renders no row, which is the honest reading of
   * "this surface does not host the detach lane" (and is what keeps the existing
   * structural tests stating one fewer fact).
   */
  detach?: DetachMenuState;
}

/**
 * Blank-area menu (2.12.5 空白区 row): a right-click on the padding around or
 * below the rows changes nothing about the repository, so the menu is the
 * display-option set — the ⚙ toolbar entries plus the two flyouts the DESIGN
 * row names. Breadcrumbs is a live toggle because the settings document
 * (2.13.1 Diff) now has the slot: `DiffSettings.showBreadcrumbs` mirrors the
 * engine's `show_breadcrumbs` (core/src/settings.rs), so the checkbox flips
 * persisted state the same way soft-wrap does and the header renders the
 * segmented path from it (DESIGN.md 2.5 / D75 缺口一).
 */
export function blankAreaMenu({ translate: t, settings, patch, detach }: BlankMenuOptions): MenuEntry[] {
  return [
    item({
      id: 'soft-wrap',
      label: t('diff.softWrap'),
      checked: settings.softWrap,
      onSelect: () => patch({ softWrap: !settings.softWrap }),
    }),
    item({
      id: 'show-whitespaces',
      label: t('diff.showWhitespaces'),
      checked: settings.showWhitespaces,
      onSelect: () => patch({ showWhitespaces: !settings.showWhitespaces }),
    }),
    item({
      id: 'show-lines',
      label: t('diff.showLineNumbers'),
      checked: settings.showLineNumbers,
      onSelect: () => patch({ showLineNumbers: !settings.showLineNumbers }),
    }),
    item({
      id: 'indent-guides',
      label: t('diff.showIndentGuides'),
      checked: settings.showIndentGuides,
      onSelect: () => patch({ showIndentGuides: !settings.showIndentGuides }),
    }),
    item({
      id: 'highlight-level',
      // `diff.highlight` is the ⚙ flyout's own label — one key, one wording.
      label: t('diff.highlight'),
      children: HIGHLIGHT_OPTIONS.map(({ value, key }) =>
        item({
          id: `highlight-${value}`,
          label: t(key),
          checked: settings.highlight === value,
          onSelect: () => patch({ highlight: value }),
        }),
      ),
    }),
    item({
      id: 'syntax-highlighting',
      label: t('diff.syntaxHighlighting'),
      checked: settings.syntaxHighlighting,
      onSelect: () => patch({ syntaxHighlighting: !settings.syntaxHighlighting }),
    }),
    item({
      id: 'breadcrumbs',
      label: t('diff.breadcrumbs'),
      checked: settings.showBreadcrumbs,
      onSelect: () => patch({ showBreadcrumbs: !settings.showBreadcrumbs }),
    }),
    item({
      id: 'collapse-unchanged',
      label: t('diff.collapseUnchanged'),
      checked: settings.collapseUnchanged,
      onSelect: () => patch({ collapseUnchanged: !settings.collapseUnchanged }),
    }),
    separator(),
    item({
      id: 'align',
      label: t('diff.alignChanges'),
      checked: settings.alignChanges,
      onSelect: () => patch({ alignChanges: !settings.alignChanges }),
    }),
    // The separator belongs to the row, not to the block: omitting the optional
    // `detach` must not leave a dangling divider as the menu's last entry.
    ...(detach ? [separator(), detachItem({ translate: t, state: detach })] : []),
  ];
}

/** What the 「在独立窗口显示 Diff」 row needs to know, as data rather than store access. */
export interface DetachMenuState {
  /** Whether this window can ask the shell for a detached pane at all. */
  enabled: boolean;
  /** The already-translated reason the row cannot run — the `threeWayItem` pattern. */
  blockedReason?: string;
  /** Ask for the window and report every answer, including the ones that change nothing. */
  onDetach: () => void;
}

/**
 * The 「在独立窗口显示 Diff」 row (DESIGN.md 缺口二), shared by every surface that can
 * host it: the tab menu, the blank-area menu, the ⚙ menu and the commit-options
 * menu. The file menu does NOT carry it — that menu's target is one file, while the
 * row's target is the comparison currently on screen (DESIGN.md 缺口二).
 * Shared for the same reason {@link threeWayItem} and {@link editFileItem} are —
 * whether the row may run is one question, and four copies of the condition is four
 * chances for two menus on one screen to disagree, which DESIGN.md 4.10 counts as a
 * lie rather than a style issue.
 *
 * The availability fact itself lives in `lib/diffDetach`; this builder only renders it,
 * so the table stays pure and unit-testable without a desktop bridge.
 */
export function detachItem({
  translate: t,
  state,
}: {
  translate: (key: string) => string;
  state: DetachMenuState;
}): MenuEntry {
  return item({
    id: 'separate',
    label: t('diff.separateWindow'),
    disabled: !state.enabled,
    // D52③ honest-disabled: visible with the reason.
    hint: state.enabled ? undefined : state.blockedReason,
    // No handler on a disabled row — the convention every other entry here follows.
    onSelect: state.enabled ? state.onDetach : undefined,
  });
}

export interface FileMenuOptions {
  translate: (key: string) => string;
  /** Capability table of the tab's scope (lib/stageScope.ts). */
  scope: StageScope;
  /** `diff.status === 'absent'`: no worktree-side file for an editor to open. */
  absent: boolean;
  /** Worktree tab of an untracked file — the .gitignore row's precondition. */
  untracked: boolean;
  /**
   * The inline-editor row (DESIGN.md 2.3 row ⑨), or nothing.
   *
   * Optional rather than required because `FileMenuOptions` is the contract five
   * existing unit-test cases already satisfy (diff-viewer-menus.test.ts), and a row
   * this file cannot answer for — the open/dirty state lives in `store/editorStore`,
   * which this module deliberately does not import — must not become a mandatory field
   * every test has to invent. A caller that omits it renders no row, which is the
   * honest reading of "this surface does not host the editor".
   */
  edit?: EditMenuState;
  onCopyPath: () => void;
  onReveal: () => void;
  onOpenEditor: () => void;
  onHistory: () => void;
  onAddToGitignore: () => void;
  onThreeWay: () => void;
}

/** What the inline-editor row needs to know, as data rather than as store access. */
export interface EditMenuState {
  /** An editor is already open on this target, so the row is a checkmark and a way out. */
  open: boolean;
  /**
   * A surface-specific reason this menu cannot open an editor, already translated —
   * the `threeWayItem` pattern. The line menu will need it for a selection inside a
   * conflict, which is a fact about the rows rather than about the tab's scope.
   */
  blockedReason?: string;
  onToggle: () => void;
}

/**
 * The inline-edit row (DESIGN.md 2.3 row ⑨ 「✎ 编辑 | 在 diff 中内联编辑」), shared by
 * the tab menu, the header bar menu and the file-level menu for the same reason
 * {@link threeWayItem} is shared: whether the row may run is one question about one
 * file, and four copies of the condition is four chances for two menus on the same
 * file to disagree — which DESIGN.md 4.10 counts as a lie, not as a style issue.
 *
 * Gated on the scope's `editable` axis (`lib/stageScope.ts`), not on the content type:
 * the engine refuses a non-worktree target with its own refusal code, and a menu row
 * that pre-declined a binary would be a weaker second copy of that answer — while the
 * row that *is* worth gating on content (`absent`, no file to open) already disables
 * the external-editor row next to it for exactly that reason.
 */
export function editFileItem({
  translate: t,
  scope,
  state,
}: {
  translate: (key: string) => string;
  scope: StageScope;
  state: EditMenuState;
}): MenuEntry {
  const disabled = state.blockedReason !== undefined || !scope.editable;
  return item({
    id: 'edit-inline',
    label: t('inlineEdit.title'),
    checked: state.open,
    disabled,
    // D52③ honest-disabled, and the sentence is the one the toolbar button uses, so
    // the ✎ and this row explain the same refusal in the same words.
    hint: disabled ? (state.blockedReason ?? t('inlineEdit.blockNotWorktree')) : undefined,
    // No handler on a disabled row — see {@link threeWayItem} for why the entry itself
    // stays empty rather than relying on the menu host to refuse it.
    onSelect: disabled ? undefined : state.onToggle,
  });
}

/**
 * The 3-way staging row (DESIGN.md 2.11.2 「Compare HEAD, Staged and Local
 * Versions」), shared by every Diff menu so the four surfaces cannot drift apart
 * on the one question that matters — when may it run.
 *
 * Availability is decided by SCOPE only, never by the content type on screen.
 * Three reasons, in order of how much they cost to get wrong:
 * - The dialog is the single authority on renderability. It re-reads the three
 *   versions and answers a shape it cannot partition with the engine's own
 *   sentence (`staging.threeway.binary` / `oversized` / …), which is written for
 *   exactly that moment and names the way out. A menu that pre-declined would be
 *   a second, weaker copy of that answer.
 * - Content type is not always known when a menu opens: the tab menu is reachable
 *   while the read is still in flight, and a row that flipped with the load state
 *   reads as a bug.
 * - The two menus that DO know (`fileMenu` runs only on non-text tabs) would then
 *   disagree with the tab menu of the very same file at the same moment — worse
 *   than either policy alone, because the user cannot tell which one to trust.
 *
 * `diff.compareThreeWay` is one key for every entry point — the three Diff menus
 * that name a file (tab, line, file-level) and the Changes-list row — and the
 * ellipsis is the app's "opens a dialog" voice (`savePatch`, `resolveConflict`).
 * The other two Diff surfaces deliberately stay without it: the tab-overflow
 * menu is copy/close only and every row there is gated on "is there an active
 * tab at all" — a second axis this row must not grow — and the header context
 * bar answers "what is this anchored to" (copy hash / open in Log / history /
 * blame) and carries no staging row at all.
 */
export function threeWayItem({
  translate: t,
  scope,
  blockedReason,
  onOpen,
}: {
  translate: (key: string) => string;
  scope: StageScope;
  /**
   * A surface-specific reason this particular menu cannot run the dialog,
   * already translated (multi-file selection, an unresolved conflict). The
   * Changes-list menu knows states the Diff tabs cannot see cheaply, and 2.12
   * wants a menu to describe the target it was opened on — but the row's id,
   * label and scope gate stay here so the two surfaces still agree on the rule
   * that matters (which scopes may write the index at all).
   */
  blockedReason?: string;
  onOpen: () => void;
}): MenuEntry {
  const disabled = blockedReason !== undefined || !scope.threeWayStagable;
  return item({
    id: 'three-way',
    label: t('diff.compareThreeWay'),
    // D52③ honest-disabled: visible with the reason. A commit or stash tab is a
    // finished historical comparison — the editor's middle column would promise an
    // index write the tab's own scope does not have (lib/stageScope.ts).
    disabled,
    // The two refusals are different claims and must not share a sentence. A
    // commit or stash tab really is a finished historical comparison, which is
    // what `threeWayUnsupportedScope` says. A worktree tab aimed at a revision or
    // the index is NOT: its right column is the working tree, only its left column
    // is not HEAD, so "historical view" would be false there — and the generic
    // sentence also hides the fix, which is to re-aim the baseline (lib/stageScope.ts
    // `offBaseline`, the axis that exists so no call site has to re-derive this).
    // Reading it off `scope` rather than taking a string from each caller is what
    // keeps the tab, line and file menus of one file from disagreeing.
    hint: disabled
      ? (blockedReason ??
        t(scope.offBaseline ? 'diff.threeWayOffBaseline' : 'diff.threeWayUnsupportedScope'))
      : undefined,
    // No handler on a disabled row, the convention every other entry in this file
    // follows. `ContextMenu.run` already refuses disabled rows, but the palette's
    // own list host and any future one would have to remember that guard; an entry
    // that cannot run carrying nothing to run is the version that cannot be misused.
    onSelect: disabled ? undefined : onOpen,
  });
}

/**
 * File-level menu for tabs WITHOUT text lines (2.12.5 行/选中文本 row applied
 * to non-text content). The line rows stay VISIBLE and disabled with the
 * reason — hiding them would make the menu length jump with content type
 * (D52③) — while the file rows (Copy Path / Reveal / Open in External Editor /
 * File History, plus .gitignore for untracked worktree files) act on the path
 * and stay live. Revert Hunk keeps the ENGINE reason (core/src/api/mod.rs:2232
 * revert is commit-level, :1915 rollback path-level — no hunk granularity),
 * which stays true even for a text diff.
 */
export function fileMenuEntries({ translate: t, scope, absent, untracked, edit, onCopyPath, onReveal, onOpenEditor, onHistory, onAddToGitignore, onThreeWay }: FileMenuOptions): MenuEntry[] {
  const lineHint = t('diff.noTextLines');
  const entries: MenuEntry[] = [
    item({ id: 'line-copy', label: t('edit.copy'), shortcut: 'Ctrl+C', disabled: true, hint: lineHint }),
    item({ id: 'line-copy-ln', label: t('context.copyLineNumber'), disabled: true, hint: lineHint }),
    item({ id: 'line-select-all', label: t('edit.selectAll'), shortcut: 'Ctrl+A', disabled: true, hint: lineHint }),
  ];
  if (scope.includable) {
    entries.push(
      separator(),
      // `checked` is omitted on purpose: a non-text diff has no change blocks,
      // so any checkmark would claim a state that does not exist.
      item({ id: 'line-include', label: t('context.includeChange'), disabled: true, hint: lineHint }),
    );
  }
  entries.push(
    separator(),
    item({
      id: 'line-stage',
      // Direction-aware label even though the row cannot run: a staged tab
      // must not be told it can "Stage Lines" it never could (2.9.1).
      label: lineActionLabel(scope, t),
      shortcut: 'Ctrl+Shift+S',
      disabled: true,
      hint: lineHint,
    }),
    item({
      id: 'line-split',
      // Same direction rule as DiffArea's text-row menu: the item funnels through
      // the line write, so on a staged tab the stage wording would name the one
      // write that tab structurally cannot perform. Disabled here for a different
      // reason (no text lines), but a disabled row still promises something, and
      // the promise must be the one this scope could keep.
      label: t(scope.direction === null ? 'context.splitChunks' : STAGE_DIRECTION_COPY[scope.direction].splitKey),
      disabled: true,
      hint: lineHint,
    }),
    // The staging block's advanced entry (2.11.2), enabled here even though the
    // neighbouring line rows cannot run on a non-text diff: the dialog answers
    // with the engine's own `staging.threeway.*` sentence instead of a weaker
    // menu-side "no text lines" (see `threeWayItem`).
    threeWayItem({ translate: t, scope, onOpen: onThreeWay }),
    separator(),
    // Stays disabled, and the hint is the reason that survives having no text
    // lines. Two engine refusals describe this content (`RevertRefusal::WorktreeMissing`
    // and `RevertRefusal::NonText`, whose sentence says "binary or too large to
    // compare line by line"), and both are states the pane is told rather than
    // sniffs. The scope is consulted first for the one arm that outranks content
    // type — a commit or stash tab has no revert at any grain and its exit (File
    // History) works on a binary — which is exactly what
    // `stageScope.revertHunkHintKeyForNonText` decides, along with why the other two
    // arms must NOT be quoted here.
    item({
      id: 'line-revert-hunk',
      label: t('context.revertHunk'),
      disabled: true,
      hint: t(revertHunkHintKeyForNonText(scope) ?? (absent ? 'revert.worktree_missing' : 'revert.binary')),
    }),
    separator(),
    item({ id: 'copy-path', label: t('diff.copyPath'), onSelect: onCopyPath }),
    item({ id: 'reveal', label: t('context.reveal'), onSelect: onReveal }),
    item({
      id: 'editor',
      label: t('context.openEditor'),
      // Same criterion as the notice buttons DiffArea renders for these diffs.
      disabled: absent,
      hint: absent ? t('diff.openFileMissing') : undefined,
      onSelect: onOpenEditor,
    }),
    item({ id: 'history', label: t('diff.fileHistory'), onSelect: onHistory }),
    // Row ⑨ sits directly after the external editor because both answer "let me change
    // this file", and on a non-text tab this is the ONLY place the row can appear — the
    // line menu never opens here. The engine still has the last word: a binary is
    // refused with `not_binary` in the panel, which is a truer sentence than anything
    // this table could guess from a diff status.
    ...(edit ? [editFileItem({ translate: t, scope, state: edit })] : []),
  );
  if (untracked) {
    entries.push(separator(), item({ id: 'gitignore', label: t('context.addToGitignore'), onSelect: onAddToGitignore }));
  }
  return entries;
}
