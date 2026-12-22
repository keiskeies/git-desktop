import type { DiffBaseline } from '../api/types';
import type { DiffTab } from '../store/diffStore';

/**
 * The one place that decides what a Diff tab's scope permits (DESIGN.md 2.9.1
 * 行级暂存 / 2.9.6 视图选项). Before the staged scope existed this was a
 * `tab.kind === 'worktree'` boolean repeated at five call sites (toolbar
 * buttons, line selection, the row menu, the hover chip, blame). A second
 * writable scope turns each of those repetitions into a fork in the road, so the
 * decision moves here and the components read a fact instead of re-deriving one.
 *
 * The axes are deliberately independent rather than one enum of "tab kinds that
 * can stage": blame, include-exclusions and line writes are three unrelated
 * capabilities that merely happen to coincide today. A 3-way staged editor
 * (2.9.1 进阶, P2) is blameable-but-not-hunk-stagable, which a flat enum forces
 * into a new variant per combination.
 */

/** Which index write a line selection performs. */
export type StageDirection = 'stage' | 'unstage';

export interface StageScope {
  /**
   * The write a selection performs, or null when this scope writes nothing.
   * `null` is not "unknown": it means the tab is a viewer, and every action that
   * would write must say so rather than silently do nothing.
   */
  readonly direction: StageDirection | null;
  /**
   * A line gutter is clickable and line actions are offered. True exactly when
   * `direction` is non-null — there is no read-only scope with a usable
   * selection, and no writable scope that hides its lines.
   */
  readonly lineWritable: boolean;
  /**
   * Hunk-level writes can run on this scope's *current* comparison: `stageHunks`
   * projects worktree content against HEAD, `unstageHunks` projects the index
   * against HEAD. That is why the off-baseline arm says false while the staged arm
   * says true — neither question is "is this a worktree tab".
   *
   * This is one of the two axes `hunkStagable` is composed from; read it directly
   * only when the direction does not matter (the include column, the counter).
   */
  readonly hunkWritable: boolean;
  /**
   * The include/exclude column is rendered. Exclusions are the operand of the
   * hunk-level write — `stageHunks` on the worktree scope, `unstageHunks` on the
   * staged scope, which is why this is `hunkWritable` and not `direction`: a
   * read-only scope keeps the column as a reading aid because nothing can be
   * misled by it, and a scope whose hunk write addresses a different pair than
   * the one on screen drops it because the write would ignore the checkboxes.
   * What a column may never be is a control sitting next to an enabled write that
   * ignores it.
   */
  readonly includable: boolean;
  /**
   * Blame can annotate this content (2.9.7). Moved here from the local
   * `blameSupported` helper so the scope's capabilities are stated in one place.
   */
  readonly blameable: boolean;
  /**
   * Hunk-level staging *in this scope's direction* is offered: the worktree tab
   * stages hunks into the index, the staged tab unstages them back to HEAD. Both
   * engine commands exist (`stageHunks` / `unstageHunks`), so this axis is the
   * product decision the toolbar button and the split menu item read — where
   * `hunkWritable` alone answers only "is the pair on screen the pair a hunk write
   * projects". A read-only scope is false because `direction` is null.
   */
  readonly hunkStagable: boolean;
  /**
   * 「还原此 Hunk」 (DESIGN.md D101) can run on this scope. Derived, not authored,
   * for the reason [`withHunkWrite`] gives for `hunkStagable`: a value that is a
   * function of two other axes in every arm belongs to the composition, not to the
   * arms.
   *
   * The composition is `hunkWritable && direction === 'stage'`, and it is an
   * identity rather than a coincidence. `RepoCommand::RevertHunks` asks the session
   * to re-rediff HEAD↔worktree at the caller's context/whitespace settings, check
   * the clicked indices against *that* partition, and write the HEAD-side ranges
   * back into the worktree file (core/src/app/session.rs `revert_hunks`) — the same
   * pair `stageHunks` projects, so `hunkWritable` is the half that says "the
   * numbers on screen are this command's hunk numbering". `direction === 'stage'`
   * is the half that says the worktree is the side being changed; an unstage scope
   * has HEAD as its *target*, where "revert this hunk" and "unstage this hunk" are
   * the same write asked twice.
   *
   * The result is false on the off-baseline arm even though that tab shows the
   * working tree and is `editable`: with a tag on the left column the rendered
   * hunks are tag↔worktree, and a discard to HEAD would answer a question the pane
   * never drew. That is also why this is not folded into `editable` — the two
   * questions have different answers on exactly that arm.
   */
  readonly hunkRevertable: boolean;
  /**
   * The 3-way staging editor (2.11.2 「3-way 暂存」, 2.9.1 进阶) can be opened on
   * this scope. Worktree and staged only: the read lane diffs HEAD→index and
   * index→worktree, so both of its inputs exist exactly when one of the two
   * staging scopes is on screen. A commit or stash tab has no worktree side to
   * compare against *in the sense the editor means* — its diff is already a
   * finished historical comparison, and offering 「中间可编辑」 there would promise
   * an index write that the tab's own scope (see `direction`) does not have.
   *
   * This is an axis rather than a `kind ===` check at the menu site for the same
   * reason as the others: the conflict tool at 2.9.2 uses the reverse column
   * order, so a future unmerged-path entry point must be able to say "compare,
   * but not from here" without a new tab kind.
   */
  readonly threeWayStagable: boolean;
  /**
   * The file behind this tab can be edited in place (DESIGN.md 2.3 row ⑨
   * 「在 diff 中内联编辑」). True exactly when the tab's right column *is* the
   * working-tree file, because that is the only thing the save lane writes
   * (`ports::GitWrite::save_worktree_file_body`, addressed by path with a
   * staleness token).
   *
   * An independent axis rather than `direction !== null`, and the off-baseline
   * arm below is the proof: that tab stages nothing yet shows the worktree file,
   * so the two questions genuinely have different answers. Folding them together
   * would either lose the editing affordance on a comparison the user re-aimed on
   * purpose — 「tag 和工作区对比时顺手改掉工作区这一行」 is a real flow — or offer a
   * staging write on a tab that cannot perform one.
   *
   * False on `staged`/`commit`/`stash` because their content is not the working
   * tree: index or historical bytes. Editing them in place would either write
   * content that disagrees with the diff being shown, or silently do nothing.
   */
  readonly editable: boolean;
  /**
   * A worktree tab re-aimed at a non-HEAD baseline (DESIGN.md 2.3 header
   * baseline). Absent rather than false on every other scope: the axes above
   * cannot tell that tab apart from a commit or stash tab — all three are
   * read-only, blameable-in-two-cases viewers — so a component that must explain
   * *why* this read-only tab has no staging cannot re-derive it from them. It
   * would need the tab kind, which is the derivation this module exists to keep
   * out of components.
   *
   * The reason matters because the two explanations differ: a commit tab shows
   * historical content, whereas this tab shows the working tree with the wrong
   * left column — and the fix, 「把基线换回 HEAD」, is available on this tab alone.
   */
  readonly offBaseline?: boolean;
}

/**
 * The table's authoring shape: every axis a scope decides by hand.
 * `hunkStagable` and `hunkRevertable` are absent because no arm has an
 * arm-specific answer for either — they are the compositions declared by
 * [`withHunkWrite`], and repeating a derived value in five places is how a derived
 * value goes stale.
 */
type ScopeAuthoring = Omit<StageScope, 'hunkStagable' | 'hunkRevertable'>;

/**
 * Fill in the two derived axes and freeze the result.
 *
 * `direction !== null` is not decoration: a hunk write needs a direction to know
 * which command to dispatch and which copy to print, so a future scope that can
 * *read* a HEAD-vs-something pair whose hunks are adoptable (the obvious one is a
 * commit tab adopting hunks into the index, 2.9.5) would set `hunkWritable` and
 * must still not present 「暂存这些块」. Deriving here is what stops that arm from
 * having to remember the rule.
 *
 * `hunkRevertable` is the same command's other half and is derived next to it for
 * the same reason plus one more: the revert lane has exactly one dispatch and one
 * operand (the include column, read through `hunkWritable`), so an arm that could
 * author it separately would be a second opinion about which pair the engine
 * rediffs — and the engine's answer is fixed in Rust, not here.
 */
function withHunkWrite(authoring: ScopeAuthoring): StageScope {
  return Object.freeze({
    ...authoring,
    hunkStagable: authoring.hunkWritable && authoring.direction !== null,
    hunkRevertable: authoring.hunkWritable && authoring.direction === 'stage',
  });
}

/**
 * The re-aimed worktree scope as one frozen value, so identity survives a
 * re-render: `diffStore` keeps a scope-free `tabScope(tab) === scope`-style
 * comparison out of components only if the module can hand back the same object
 * every time. A fresh literal per render would make every memo and staleness
 * check below this function fire on each keystroke elsewhere in the app.
 */
const OFF_BASELINE_SCOPE: StageScope = withHunkWrite({
  // The engine's staging writes project a selection through its own HEAD↔worktree
  // walk (core/src/app/session.rs `diff`: "A non-default baseline renders
  // without staging affordances"). A selection made on an Index↔worktree or
  // tag↔worktree diff addresses lines that write does not see, so writing it
  // would corrupt content, not merely fail to apply — the same stale-selection
  // posture the engine enforces server-side as `stage.stale_selection`, decided
  // here so the affordance is absent rather than offered-and-refused.
  direction: null,
  lineWritable: false,
  // Exclusions stay rendered: with no write enabled there is nothing for them to
  // mislead about, and filtering noise out of a long tag↔worktree comparison is
  // exactly when the reading aid is wanted.
  includable: true,
  // True on purpose, and it must not flip when the picker grows more targets:
  // the engine answers EVERY baseline with `to = None`, i.e. the right column is
  // the worktree file whichever baseline sits on the left (core/src/app/
  // session.rs, Revspec arm), and blame annotates that side — cells are keyed by
  // worktree line number (lib/blame.ts). "Who last touched these lines" stays a
  // true question at any baseline.
  blameable: true,
  // `stageHunks` projects worktree content against HEAD and `unstageHunks`
  // projects the index against HEAD; the tag↔worktree or index↔worktree hunks on
  // screen are neither pair, and there is no baseline-aware hunk write to
  // substitute. This is the one arm whose `hunkStagable` reasoning differs from
  // the commit/stash arms — those show historical bytes, this one shows the
  // working tree against the wrong left column, and the hint says so
  // (`offBaseline` below).
  hunkWritable: false,
  // The 3-way editor reads HEAD→index and index→worktree and ends in an index
  // write; this comparison has neither of those inputs nor that output, so
  // opening it here would promise the corrupting write `direction: null` refuses.
  threeWayStagable: false,
  // The one axis this tab keeps while it loses the staging ones: the right column
  // is still the working-tree file (session.rs `diff` answers every baseline with
  // `to = None`), so an edit here writes the bytes the diff is showing. Staging
  // is what the re-aimed left column breaks — the file has not moved.
  editable: true,
  offBaseline: true,
});

/**
 * The worktree tab at HEAD (no baseline, or a baseline the engine reports back as
 * HEAD): the classic staging surface. Frozen for the same identity reason as the
 * off-baseline arm — a tab does not change scope between renders, so it should not
 * change object either.
 */
const WORKTREE_HEAD_SCOPE: StageScope = withHunkWrite({
  direction: 'stage',
  lineWritable: true,
  includable: true,
  blameable: true,
  // The worktree-vs-HEAD pair is exactly what `stageHunks` projects.
  hunkWritable: true,
  threeWayStagable: true,
  editable: true,
});

/**
 * The worktree tab's two scopes side by side, so a reader comparing them sees
 * exactly which axes flip on a re-aim — and the sentence that says why is in
 * the arm it justifies. Anything but HEAD on the left column is a viewer.
 */
function worktreeScope(baseline?: DiffBaseline): StageScope {
  if (baseline && baseline.type !== 'head') return OFF_BASELINE_SCOPE;
  return WORKTREE_HEAD_SCOPE;
}

/**
 * Per-scope capability table. Each arm states why its values differ from the
 * neighbouring arm, because the reader's real question is "why is this one false
 * here and true there".
 *
 * `baseline` is only meaningful for `kind === 'worktree'` — the worktree tab is
 * the one scope the header can re-aim (DESIGN.md 2.3). Every other kind's
 * scope is decided by its kind alone: `staged`/`commit`/`stash` name their own
 * comparison in their variant, so passing a baseline alongside one of them
 * changes nothing and no caller should think it does.
 */
export function stageScope(kind: DiffTab['kind'], baseline?: DiffBaseline): StageScope {
  switch (kind) {
    case 'worktree':
      return worktreeScope(baseline);
    case 'staged':
      return withHunkWrite({
        // The lines on screen are what the index added over HEAD, so a selection
        // can only take them back out. Offering "stage" here would be an
        // impossible write; offering both would put two opposite meanings on one
        // accelerator (DESIGN.md 2.12 键位).
        direction: 'unstage',
        lineWritable: true,
        // The column is here because this scope runs a hunk-level write, and
        // exclusions are that write's operand (`unstageHunks` stages back what is
        // *not* excluded). It was absent only while the engine had no staged-side
        // hunk command; a checkbox column beside a write that ignored it would
        // have been the lie.
        includable: true,
        // The index is not a revision: it has no per-line history. Annotating an
        // index diff with worktree blame would be a confident wrong answer, the
        // same posture as the stash arm below (2.9.7).
        blameable: false,
        // The staged diff is HEAD-vs-index, which is the pair `unstageHunks`
        // projects — the mirror of the worktree arm, in the opposite direction.
        hunkWritable: true,
        // The staged tab is one of the two scopes the editor was built for: its
        // own content is the editor's left column, so the comparison it opens is
        // the one this tab is already a half-view of.
        threeWayStagable: true,
        // The lines here are what the *index* added; the worktree copy of the same
        // path may already differ. Writing these bytes to the worktree would
        // replace newer content with older, which is the opposite of what an edit
        // means. Editing the index in place is not a thing git exposes.
        editable: false,
      });
    case 'commit':
      return withHunkWrite({
        // Historical content — a viewer. 2.9.5 offers actions on the *commit*
        // (revert, cherry-pick) from the log, never a staging write from its diff.
        direction: null,
        lineWritable: false,
        includable: true,
        blameable: true,
        // Historical bytes against their parent: not the pair either hunk write
        // projects, and `direction` is null, so there is nothing to adopt into.
        hunkWritable: false,
        threeWayStagable: false,
        // Historical bytes. Turning them into worktree content is 「还原此文件的这个
        // 版本」 (2.9.5) — a deliberate checkout with its own confirmation — not an
        // edit, and labelling it 编辑 would let one stray keystroke discard every
        // later change to the file.
        editable: false,
      });
    case 'stash':
      return withHunkWrite({
        direction: null,
        lineWritable: false,
        includable: true,
        // A stash entry's own commit carries one line per file authored by the
        // stash action, and the worktree version blame would answer for is
        // different content (2.9.7).
        blameable: false,
        // A stash tab compares the entry against its own parent commit, not against
        // HEAD or the index; adopting its hunks would need 「把这个 stash 的这个块接进
        // 工作区」 (2.14.1 部分应用), which is a worktree write with its own
        // confirmation flow, not an index write.
        hunkWritable: false,
        threeWayStagable: false,
        // Same reasoning as the commit arm, with one extra trap: a stash tab's
        // right column may be the *untracked* capture of a path, which has no
        // worktree counterpart at all for the file the tab names.
        editable: false,
      });
  }
}

/**
 * The scope of one open tab, with the baseline axis read off the tab itself.
 *
 * This exists so a call site cannot pass a tab and a baseline from different
 * tabs — the only way this table could be wrong in a way its own tests cannot
 * catch. A component that threads `tab.kind` and `tab.baseline` through ten
 * closures will eventually thread one of them stale; a component that hands over
 * the tab cannot.
 */
export function tabScope(tab: DiffTab): StageScope {
  return stageScope(tab.kind, tab.kind === 'worktree' ? tab.baseline : undefined);
}

/**
 * Copy keyed by direction, so the two writes cannot drift into sharing a label.
 *
 * The keys are spelled as literals rather than built from the direction string:
 * `scripts/check-i18n.mjs` resolves key literals it can see, and a template like
 * `diff.${direction}Lines` would let a missing translation ship. Adding a third
 * direction is a compile error here, which is the point — the locales are then
 * checked by the gate rather than by a runtime miss.
 */
export const STAGE_DIRECTION_COPY = {
  stage: {
    toolbarKey: 'diff.stageLines',
    hintKey: 'diff.stageLinesHint',
    doneKey: 'diff.stageLinesDone',
    // Not `context.lineMenu*`: the row menu already labels this item with
    // `diff.stageLines` (DiffArea's `line-stage` entry), so the stage direction
    // has one key for both surfaces. The unstage direction predates this module
    // with its own `context.lineMenuUnstageLines`; unifying the namespaces would
    // mean moving copy that other menus may reference, for no user-visible gain.
    menuKey: 'diff.stageLines',
    // Hunk tier (2.9.1: `stageHunks` / `unstageHunks`). These are separate from
    // `toolbarKey`/`menuKey` because the two tiers take different operands — a
    // hunk write reads the include column, a line write reads the selection — and
    // IDEA words them differently (「按块」 vs 「选中行」). Sharing one key would make
    // the toolbar button lie about which column it is about to act on.
    hunkToolbarKey: 'diff.stageHunks',
    hunkDoneKey: 'diff.stageHunksDone',
    // The two "why is the hunk button disabled" sentences that are about the
    // *operand* rather than the scope; `HUNK_WRITE_UNSUPPORTED_SCOPE` covers the
    // case where there is no hunk write for this tab at all, which is not a
    // direction fact and so cannot live here.
    hunkNoneKey: 'diff.stageHunksNone',
    hunkPartialKey: 'diff.stageHunksPartial',
    // Split Chunks is a line write (it dispatches `stageLines`/`unstageLines`), so
    // its label follows the direction too — 「拆分变更块并暂存所选行」 on a staged tab
    // would promise the one write that tab structurally cannot perform.
    splitKey: 'context.splitChunks',
    splitHintKey: 'context.lineMenuSplitHint',
  },
  unstage: {
    toolbarKey: 'diff.unstageLines',
    hintKey: 'diff.unstageLinesHint',
    doneKey: 'diff.unstageLinesDone',
    menuKey: 'context.lineMenuUnstageLines',
    hunkToolbarKey: 'diff.unstageHunks',
    hunkDoneKey: 'diff.unstageHunksDone',
    hunkNoneKey: 'diff.unstageHunksNone',
    hunkPartialKey: 'diff.unstageHunksPartial',
    splitKey: 'context.unstageSplitChunks',
    splitHintKey: 'context.lineMenuUnstageSplitHint',
  },
} as const satisfies Record<StageDirection, Record<string, string>>;

/**
 * Copy for a hunk write that the tab's scope cannot perform at all.
 *
 * Deliberately one key outside [`STAGE_DIRECTION_COPY`]: the sentence has no
 * direction to vary by, because the reason is that this tab has no direction.
 * It names both views that DO write hunks (working tree and staged), since a
 * commit tab's user needs to know which tab to open, not merely that this one
 * cannot.
 */
export const HUNK_WRITE_UNSUPPORTED_SCOPE = 'diff.hunkWriteUnsupportedScope';

/** Copy shown when a line action is opened on a scope that writes nothing. */
export const LINE_ACTION_UNAVAILABLE_KEY = 'context.lineMenuWorktreeOnly';

/**
 * Why 「还原此 Hunk」 is unavailable on this scope, or `undefined` when it is not.
 *
 * The row is live wherever the table says `hunkRevertable` (DESIGN.md D101: the
 * engine rediffs HEAD↔worktree and writes HEAD-side ranges back into the working
 * file), so the only remaining returns are the three different reasons a tab is not
 * that scope. They stay separate keys because round-34 ③ names the worse failure —
 * a hint that implies a capability the app does not have — and "whole files only"
 * is now exactly that kind of lie. What the user can do instead genuinely differs:
 *
 * - **stage / unstage at HEAD is not this arm's problem**: the worktree tab at HEAD
 *   returns `undefined`, and the staged tab is the interesting refusal. Its hunks
 *   are HEAD↔*index* numbering, so the row would write worktree bytes at index-side
 *   line ranges — wrong file, plausible numbers. Its real exits are the two writes
 *   this tab DOES have (「取消暂存这些块」 for the staging area, and the 改动 view for
 *   the working file), and the sentence names both because users arrive wanting
 *   either;
 * - **off-baseline**: the right column is the working tree, so a discard *would*
 *   work — but the hunks on screen are tag↔worktree, so the numbers the user
 *   pointed at are not the engine's. The fix is one click on this tab's own header
 *   (「把基线换回 HEAD」), which no other arm can offer;
 * - **no direction and not off-baseline**: a commit or stash tab shows finished
 *   historical bytes. There is no working-tree change here to discard at all, so the
 *   honest answer points at the surface that can put a historical *file* version
 *   back (File History 「取得此版本」, 2.9.5).
 *
 * `revertOutcome.ts` composes the dialog's own labels; this function only answers
 * the disabled-row question, which is why it returns a key rather than a sentence.
 */
export function revertHunkHintKey(scope: StageScope): string | undefined {
  if (scope.hunkRevertable) return undefined;
  if (scope.direction === 'unstage') return 'context.revertHunkExitUnstage';
  if (scope.offBaseline) return 'context.revertHunkExitBaseline';
  return 'context.revertHunkHint';
}

/**
 * Which of those three arms a target WITHOUT text lines should be told about, or
 * `undefined` when the arm does not apply and the content type is the whole story
 * (the caller then quotes the engine's own `revert.binary` /
 * `revert.worktree_missing`).
 *
 * The asymmetry is about which advice survives the content type. A commit or stash
 * tab's exit is File History 「取得此版本」, which restores a whole file and works on a
 * binary exactly as well as on a text file — so it stays the useful sentence no
 * matter what the diff holds. The other two arms both end in "…and revert this
 * change block", and a non-text diff has no change blocks to revert, so repeating
 * them would send the user into a dead end after one click: on an off-baseline tab
 * re-aiming at HEAD still leaves a binary, and on a staged tab the whole-file
 * rollback is the real exit. Dropping those two here is therefore not a loss of
 * information — the content reason IS the reason.
 */
export function revertHunkHintKeyForNonText(scope: StageScope): string | undefined {
  if (scope.direction === null && !scope.offBaseline) return 'context.revertHunkHint';
  return undefined;
}

/**
 * The label a scope's line actions carry in a menu or tooltip: the direction when
 * there is one, otherwise the reason there is not. Keeping the fallback here is
 * what stops a new scope from defaulting to "Stage Lines" on a read-only tab.
 */
export function lineActionLabel(
  scope: StageScope,
  translate: (key: string) => string,
): string {
  if (scope.direction === null) return translate(LINE_ACTION_UNAVAILABLE_KEY);
  return translate(STAGE_DIRECTION_COPY[scope.direction].menuKey);
}
