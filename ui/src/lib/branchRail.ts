/**
 * The branch pane's left action rail (DESIGN.md 2.4.1 「左侧竖排操作栏」), as data.
 *
 * The rail is the pane's *target-free* verb strip. That qualifier is the whole
 * design: a 24px icon on the pane edge has no row context to act on, so it may
 * only hold actions that are meaningful without one. Everything else — checkout,
 * merge, rebase-onto, delete, rename, favorite — needs a target row and therefore
 * stays in the row context menus (DESIGN.md 2.12.6), where the target is the row
 * the pointer is on. `BRANCH_RAIL_EXCLUDED` below pins that split so a later pass
 * cannot quietly move a row verb onto the rail (or the rail's verbs into the
 * menus) without editing this file and its test.
 *
 * The disabled/hint ladders are mirrors of the established ones, not new rulings:
 * - compare mirrors the TitleBar branch dropdown (`TitleBar.tsx` compare section)
 *   and `branchMenu.ts`'s compare entry: the dialog's left side is the current
 *   branch (three-dot runs merge-base(left,right)…right), a detached HEAD has
 *   none (`currentHead === null` is the pane's detached signal, see the comment
 *   above `rebaseCurrentOntoEntry`'s callers), and with only HEAD left there is
 *   nothing to compare *against*.
 * - reveal mirrors `RepoTabStrip.tsx`: reveal goes through the session because
 *   the engine resolves the working-tree root, so it needs both a desktop shell
 *   (`repo_reveal` is a Tauri command) and a repository whose root is known.
 * - create-branch / create-tag / collapse-all / options mirror the TitleBar
 *   dropdown and this pane's blank-area menu, which all enable them ungated;
 *   the options icon opens the pane's own options menu (spec 4.4 · DESIGN.md
 *   D187), which replaced the gear's direct route to the settings dialog.
 *
 * There is deliberately no ordering knob here: the strip order below is the
 * product order (create verbs first because they are constructive, compare next
 * because it is read-only, then the pane utilities), and the test pins it so
 * muscle memory survives refactors.
 */

/** The published strip order. The rail renders exactly this list, in this order. */
export const BRANCH_RAIL_ITEM_IDS = ['newBranch', 'newTag', 'compare', 'reveal', 'collapse', 'options'] as const;

export type BranchRailItemId = (typeof BRANCH_RAIL_ITEM_IDS)[number];

/**
 * The strip's bottom-pinned group: the pane utilities (fold the tree, open the
 * pane's options menu) sit at the far edge, away from the work verbs above.
 * Product reason: the create/compare cluster is where the pointer arrives to
 * *do* something to refs, while a mis-pressed collapse costs a re-expand and a
 * mis-pressed options costs a menu — neither belongs under the thumb. The
 * component renders the tail inside its own flex child so `margin-top: auto`
 * can pin it; this table is the single source for that split, pinned by test.
 */
export const BRANCH_RAIL_TAIL_IDS: ReadonlyArray<BranchRailItemId> = ['collapse', 'options'];

/** What the rail is asked about; all fields are pane state the host already has. */
export interface BranchRailState {
  /** HEAD's branch name; `null` while detached or with no branch checked out. */
  headBranch: string | null;
  /**
   * Local branches a compare could pick besides HEAD. Counted from the
   * unfiltered tree, not the search-filtered view: the picker opens its own
   * second-level menu and a filter in the tree does not change what exists.
   */
  otherLocalCount: number;
  /** A working tree the OS file manager could open (`repo.root` is known). */
  hasWorkingTree: boolean;
  /** Running inside the Tauri desktop shell; `repo_reveal` does not exist in dev mode. */
  isDesktop: boolean;
}

/** One rendered icon. Copy stays as i18n keys; the host resolves them. */
export interface BranchRailItem {
  id: BranchRailItemId;
  /** Tooltip and accessible name (i18n key). */
  labelKey: string;
  disabled: boolean;
  /**
   * Why a disabled icon refuses (i18n key), per the 「灰显并提示原因」 rule
   * (DESIGN.md 2.12.6): a greyed affordance without a reason reads as a bug.
   * Only set when `disabled`.
   */
  hintKey?: string;
}

/** Which verb the collapse icon performs right now. */
export type CollapseMode = 'collapse' | 'expand';

/**
 * The collapse icon is one button, not two: what it *does* depends on the
 * sections, exactly like the blank-area menu's 「Collapse all」 row — with any
 * section open the press has work to do (collapse); with all already folded the
 * same press would be a no-op, so it flips to its inverse instead of dead-clicking.
 */
export function collapseAction(open: { local: boolean; remotes: boolean; tags: boolean }): CollapseMode {
  return open.local || open.remotes || open.tags ? 'collapse' : 'expand';
}

/**
 * Build the strip for the current pane state.
 *
 * Gate precedence on `reveal` is deliberate: the desktop check comes first
 * because it is the environment refusal (the command itself does not exist),
 * which outranks the repository refusal (the command has no root to resolve).
 * A user in the web dev build must not be told "open a repository" when the
 * real reason is the build they are in.
 */
export function buildBranchRail(state: BranchRailState, collapse: CollapseMode): BranchRailItem[] {
  const noCompareTarget = state.headBranch === null;
  return [
    { id: 'newBranch', labelKey: 'branch.newMenu', disabled: false },
    { id: 'newTag', labelKey: 'branch.newTagMenu', disabled: false },
    {
      id: 'compare',
      labelKey: 'compare.menuRemote',
      disabled: noCompareTarget || state.otherLocalCount === 0,
      ...(noCompareTarget
        ? { hintKey: 'compare.menuDetachedHint' }
        : state.otherLocalCount === 0
          ? { hintKey: 'compare.menuNoOtherHint' }
          : {}),
    },
    {
      id: 'reveal',
      labelKey: 'shell.revealRepo',
      disabled: !state.isDesktop || !state.hasWorkingTree,
      ...(state.isDesktop
        ? state.hasWorkingTree
          ? {}
          : { hintKey: 'branch.railRevealNoRepo' }
        : { hintKey: 'app.tauriOnlyAction' }),
    },
    {
      id: 'collapse',
      labelKey: collapse === 'collapse' ? 'log.collapseAll' : 'log.expandAll',
      disabled: false,
    },
    { id: 'options', labelKey: 'branch.optionsMenu', disabled: false },
  ];
}

/**
 * Rail verbs this design *rejects*, with the reason — the 「标 ? 的语义待实测」
 * list from DESIGN.md 2.4.1, settled: a rail button acts on the pane, never on a
 * row, and duplicates nothing the pane already exposes. This table exists so the
 * decision survives: moving one of these onto the rail (or the rail's verbs into
 * row menus) requires editing it, and `branchRail.test.ts` fails on drift.
 *
 * The reasons are developer-facing documentation, not shipped copy, which is why
 * they are plain strings rather than i18n keys.
 */
export const BRANCH_RAIL_EXCLUDED: ReadonlyArray<{ verb: string; reason: string }> = [
  { verb: 'checkout', reason: 'needs a target row: HEAD-onto-HEAD is a no-op, so the menu rows carry it' },
  { verb: 'delete', reason: 'destructive and row-targeted; a target-free delete would have to guess which ref' },
  { verb: 'merge/rebase', reason: 'needs a target row; the pane deliberately never infers a merge target from HEAD' },
  { verb: 'favorite', reason: 'star is a row annotation; without a row it has nothing to mark' },
  { verb: 'checkout-target', reason: 'same as checkout: the `?` in the spec resolved to row-scoped' },
  { verb: 'search', reason: 'the pane toolbar already owns the filter input' },
  { verb: 'refresh', reason: 'the pane toolbar already owns the reload button' },
  { verb: 'scroll', reason: 'not a verb; wheel/scrollbar and the Page keys in the list dialect cover it' },
];
