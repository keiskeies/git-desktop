import { useState } from 'react';
import { App, Radio } from 'antd';
import type { TFunction } from 'i18next';
import { useTranslation } from 'react-i18next';
import { PATH_LIST_CONFIRM_WIDTH } from '../../lib/dialogWidth';
import { PRESELECTED_MAINLINE, type MainlineMergeRow } from './mainlineChoice';

/**
 * The "which parent do you want to keep?" dialog for cherry-picking merge commits
 * (engine decision D87). It opens BEFORE dispatch: the engine's refusal
 * (`merge_pick.needs_choice`) is fully knowable from `parents.length` in the log row,
 * so catching the error after the fact would mean one failed command per merge series
 * and a toast where a choice belongs.
 *
 * Deliberately an imperative `modal.confirm` like `openRevertScopeConfirm`: the pane
 * reaches it from two context-menu entry points that are themselves outside the React
 * tree's props flow, and the confirmation IS the choice — a separate picker plus a
 * generic confirm would be two dialogs saying almost the same thing.
 *
 * One dialog per series, never one per merge: the answer is a single `mainline` stamped
 * on every merge in the batch (that is the wire contract), so asking per merge would
 * invite answers the dispatch cannot express.
 *
 * `MainlineField` below is exported because the revert confirm embeds the same radio
 * instead of opening this dialog on top of its own — a revert of a merge needs the same
 * answer (engine decision D87 covers both verbs) and two dialogs in a row for one intent
 * is the flow this file's own paragraph above argues against.
 */

/**
 * Scroll cap of the per-merge list, mirroring the revert checklist's `40vh` cap
 * (RevertFileDialog / `.ag-worktree-prune-list`): an octopus series must stay
 * scrollable instead of pushing the OK button off screen.
 */
const MERGE_LIST_MAX_HEIGHT = '40vh';

/** The `modal` handle from `App.useApp()` — typed off the hook exactly like RevertFileDialog does, so the signature tracks antd rather than a hand-copied subset. */
type AppModal = ReturnType<typeof App.useApp>['modal'];

export interface MainlineDialogOptions {
  /** Smallest parent count among the selected merges — the radio list stops here (see `planMainline`). */
  maxSelectable: number;
  /** One entry per selected merge; the dialog lists all of them, octopus included, so the choice is never made blind. */
  merges: readonly MainlineMergeRow[];
  /** The user confirmed; `mainline` is always within `1..=maxSelectable`. */
  confirm: (mainline: number) => void;
  /** The user cancelled (button, Esc or mask) — the series must not dispatch at all. */
  cancel: () => void;
}

/**
 * Open the mainline choice dialog. The selected index lives in this closure, seeded
 * with the preselection, and the radio field writes through on every change — same
 * closure-state pattern as `RevertScope`, because the confirm instance is imperative
 * and must not depend on a React render landing before `onOk` runs.
 */
export function openMainlineDialog(modal: AppModal, t: TFunction, options: MainlineDialogOptions): void {
  // The closure object owns the answer; the mounted field keeps only a re-render counter
  // (see `DialogMainlineField`). Seeded with the shared preselection so the highlighted row
  // and the dispatched number start identical.
  const choice = { value: PRESELECTED_MAINLINE, notify: () => {} };
  modal.confirm({
    title: t('log.mainlineTitle'),
    content: (
      <DialogMainlineField choice={choice} maxSelectable={options.maxSelectable} merges={options.merges} />
    ),
    width: PATH_LIST_CONFIRM_WIDTH,
    okText: t('log.mainlineOk'),
    cancelText: t('context.cancel'),
    onOk: () => options.confirm(choice.value),
    // antd routes the cancel button, Esc and mask clicks through this one handler —
    // every dismissal path cancels the whole series, matching "Cancel = no dispatch".
    onCancel: () => options.cancel(),
  });
}

/** The closure-owned answer plus the render signal for the field mounted through `modal.confirm`. */
interface ChoiceOwner {
  value: number;
  /** Replaced by `DialogMainlineField` with its React state setter; a no-op until then. */
  notify: () => void;
}

/**
 * Wrapper that lets a fully-controlled `MainlineField` live inside an imperative confirm.
 *
 * The value stays in `choice` — the object `onOk` reads — and this component holds only a
 * counter, which is the pattern `RevertScopeField` documents for the same reason: a confirm
 * instance is mounted outside the pane's props flow, so nothing re-renders it when a closure
 * variable changes. Reading `choice.value` on every render instead of keeping a private
 * `useState` mirror is what makes it impossible for the highlighted row and the dispatched
 * number to be different values.
 */
function DialogMainlineField({ choice, maxSelectable, merges }: { choice: ChoiceOwner } & Pick<MainlineFieldProps, 'maxSelectable' | 'merges'>) {
  const [, bump] = useState(0);
  choice.notify = () => bump((n) => n + 1);
  return (
    <MainlineField
      maxSelectable={maxSelectable}
      merges={merges}
      selected={choice.value}
      picks={(index) => {
        choice.value = index;
        choice.notify();
      }}
    />
  );
}

export interface MainlineFieldProps {
  maxSelectable: number;
  merges: readonly MainlineMergeRow[];
  /**
   * The answer the field starts on. Both callers seed it with `PRESELECTED_MAINLINE`; the
   * parameter exists because the owner of the *confirmed* value differs — this dialog keeps it
   * in its dispatch closure (the confirm instance must not wait for a render) and the revert
   * scope keeps it on the `RevertScope` instance (its radio and checkboxes are read together
   * inside one `onOk`, and `mainlineArg()` is where the mutual exclusion with `paths` lives).
   */
  selected: number;
  /** Writes the current radio value into the caller's owner, on every change. */
  picks: (mainline: number) => void;
  /**
   * Which words the field speaks. Only `lead` differs in practice: the range note, the
   * "parent 1 is only a starting point" note and the per-merge list state facts about the
   * selection, not about the verb, and a second identical string is a second one to
   * translate wrong.
   */
  copy?: MainlineFieldCopy;
}

/** Message keys the field formats, same shape of reasoning as `ScopeCopyKeys`. */
export interface MainlineFieldCopy {
  /** Above the radio: the question, named per verb. */
  lead: string;
  /** Why parent 1 is highlighted without calling it correct. */
  defaultNote: string;
  /** Names the ceiling and why the shallowest merge sets it. Interpolates `max`. */
  range: string;
  /** Above the per-merge lines. Interpolates `count`. */
  mergeLead: string;
  /** A radio row. Interpolates `index`. */
  option: string;
  /** A parent inside a merge line. Interpolates `index` and `label`. */
  parent: string;
}

/** Cherry-pick wording (engine decision D87 as first shipped). */
const MAINLINE_FIELD_KEYS: MainlineFieldCopy = {
  lead: 'log.mainlineLead',
  defaultNote: 'log.mainlineDefaultNote',
  range: 'log.mainlineRange',
  mergeLead: 'log.mainlineMergeLead',
  option: 'log.mainlineOption',
  parent: 'log.mainlineParent',
};

/**
 * The revert confirm overrides the question and the radio row. Both sentences name the
 * operation git actually performs: a revert is measured *against* a parent (the inverse of the
 * diff to that parent), while cherry-pick keeps one side of the merge — "Keep Parent 1" would
 * describe the wrong act for a revert, and the shared sentences (`defaultNote`, `range`,
 * `mergeLead`, `parent`) state facts about the selection that no verb changes.
 */
export const MAINLINE_FIELD_REVERT_COPY: MainlineFieldCopy = {
  ...MAINLINE_FIELD_KEYS,
  lead: 'log.revertMainlineLead',
  option: 'log.revertMainlineOption',
};

/**
 * Dialog body: the parent radio, the honest note about WHY parent 1 is preselected
 * without claiming it is right, the range note naming the shallowest merge, and one
 * line per affected merge. No English lives in the row data (`parentRowsOf` keeps rows
 * repository-content-only, the i18n rule that outlived the engine's deleted
 * `parent_options`): the "Parent {{index}}" prefix is supplied here, per locale.
 *
 * Rendered uncontrolled-free on purpose: `selected` comes from the caller, so the value
 * the user sees highlighted is always the value the command will carry — a radio whose
 * display state and dispatch state can disagree is the failure this whole module exists
 * to prevent (the engine would revert against a parent nobody looked at).
 */
export function MainlineField({ maxSelectable, merges, selected, picks, copy = MAINLINE_FIELD_KEYS }: MainlineFieldProps) {
  const { t } = useTranslation();
  // Positions past the range still render inside each merge row (that list is that
  // merge's own parent list, octopus included); only the shared choice stops at
  // `maxSelectable`, because one number has to be legal for every merge at once.
  const options = Array.from({ length: maxSelectable }, (_, position) => position + 1);
  return (
    <div>
      <div style={{ marginBottom: 'var(--ag-dialog-line-gap)' }}>
        {t(copy.lead, { count: merges.length })}
      </div>
      <Radio.Group
        value={selected}
        onChange={(event) => picks(event.target.value as number)}
        style={{ display: 'flex', flexDirection: 'column', gap: 'var(--ag-space-1)', marginBottom: 'var(--ag-dialog-line-gap)' }}
      >
        {options.map((index) => (
          <Radio key={index} value={index}>
            {t(copy.option, { index })}
          </Radio>
        ))}
      </Radio.Group>
      <div style={{ marginBottom: 'var(--ag-dialog-line-gap)' }}>{t(copy.defaultNote)}</div>
      <div style={{ marginBottom: 'var(--ag-dialog-line-gap)' }}>{t(copy.range, { max: maxSelectable })}</div>
      <div style={{ marginBottom: 'var(--ag-space-1-2)' }}>{t(copy.mergeLead, { count: merges.length })}</div>
      <div style={{ maxHeight: MERGE_LIST_MAX_HEIGHT, overflow: 'auto' }}>
        {merges.map((merge) => (
          // One line per merge: its subject, then every one of its parents labelled,
          // so the user can map the shared choice onto each merge's own sides. A
          // subjectless or parentless-looking entry still shows the short id — never blank.
          <div
            key={merge.id}
            title={merge.subject}
            style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', padding: 'var(--ag-space-1-2) 0' }}
          >
            {merge.subject}
            {' — '}
            {merge.parents
              .map((parent) => t(copy.parent, { index: parent.index, label: parent.label }))
              .join(', ')}
          </div>
        ))}
      </div>
    </div>
  );
}
