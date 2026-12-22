import { useState } from 'react';
import { App, Checkbox } from 'antd';
import type { TFunction } from 'i18next';
import { useTranslation } from 'react-i18next';
import { api } from '../../api/commands';
import { PATH_LIST_CONFIRM_WIDTH } from '../../lib/dialogWidth';
import { CHANGE_BADGE, badgeClass } from '../../lib/format';
import { StatusBadge } from '../common/Ui';
import { MAINLINE_FIELD_REVERT_COPY, MainlineField } from './MainlineDialog';
import { RevertScope, buildRevertScopeData, type RevertScopeAnswer } from './revertScope';

/**
 * File checklist embedded in the revert `modal.confirm` (DESIGN.md 2.11.4
 * 「可取消勾选文件」/「只回滚某提交中选中的文件」).
 *
 * Deliberately NOT a standalone dialog: the confirmation IS the scope selection, and a
 * separate picker would let the range the user confirms and the range the picker holds
 * end up disagreeing — a commercial product must not ship a flow that can contradict
 * itself (brief §2.1). Both revert entry points (commit menu / revert-selected in
 * `CommitListPane`, toolbar in `CommitDetailsPane`) go through `openRevertScopeConfirm`
 * so the OK-button gating exists exactly once.
 *
 * Styling is inline for the same reason `FileHistoryDialog.askConfirmation` styles its
 * risk list inline: this content is mounted through the imperative `modal.confirm` API,
 * not the styled pane tree.
 */

/**
 * Scroll cap of the checklist, mirroring `.ag-worktree-prune-list`'s `max-height: 40vh`
 * (styles/app.css): viewport-relative, so a large commit never pushes the OK button off
 * screen. No row-count cap is defined on purpose — no design source in this repo grounds
 * one, and a scrollable list needs none (brief §2.3).
 */
const SCOPE_LIST_MAX_HEIGHT = '40vh';

/**
 * The `modal` handle from `App.useApp()` (antd's context-aware confirm API). Typed off
 * the hook's return so the signature tracks antd's own type instead of a hand-copied
 * structural subset; `confirm` there returns `{ destroy, update }` and `update` merges
 * config shallowly (antd's useModal/HookModal), which is what the OK gating below relies on.
 */
type AppModal = ReturnType<typeof App.useApp>['modal'];

export interface RevertScopeConfirmOptions {
  /** Dialog title, formatted by the calling pane (single vs multi wording differs). */
  title: string;
  repoId: string;
  /** Commit ids in revert order (oldest first) — the order the engine applies them. */
  ids: string[];
  /**
   * Executes the confirmed scope. Takes the whole answer rather than positional arguments:
   * the caller needs the run split to build its command(s), and an extensible object keeps a
   * future answer field (a `noCommit` checkbox, say) from rewriting every call site — and from
   * the specific bug of two same-typed `string[] | undefined` parameters swapping places.
   */
  run: (answer: RevertScopeAnswer) => void | Promise<void>;
  /**
   * Which copy table the dialog speaks. Only the *words* vary: the gating — OK disabled
   * until the scope is known, read-only checkboxes for a merge, no command on an empty
   * selection — is a property of the flow, not of the operation, and the drop flow needs
   * all of it. A second dialog would be a second place to get that gating wrong.
   */
  copy?: ScopeCopyKeys;
  /**
   * Render OK as destructive. Revert adds a commit (recoverable, and the undo offer is the
   * real remedy), while a drop rewrites history and discards content, so its confirm button
   * has to look like the one thing in the dialog the user cannot casually press.
   */
  danger?: boolean;
  /**
   * Refuse a merge outright instead of offering it as a whole-commit operation. Revert keeps
   * OK live for a merge (a whole-commit revert is exactly the request); the file-scoped drop
   * has no whole-commit answer to fall back to — the engine refuses with
   * `drop.merge_in_history`, so OK stays disabled and `copy.merge` says why.
   */
  mergeRefuses?: boolean;
}

/**
 * Message keys one scope dialog speaks, so the drop flow can reuse the checklist with its
 * own verbs. Keys rather than strings because the dialog formats them with `t()` and
 * counts (`{{count}}` / `{{total}}`), and the i18n gate only audits keys.
 */
export interface ScopeCopyKeys {
  /** Above the list: what the checkboxes decide. */
  heading: string;
  /** Confirm button. */
  ok: string;
  /** All files checked — names the consequence, which differs per operation. */
  all: string;
  /** A subset checked. Interpolates `count` and `total`. */
  partial: string;
  /** Nothing checked (OK disabled). */
  empty: string;
  loading: string;
  loadFailed: string;
  noFiles: string;
  /** A merge is in scope: the checklist cannot narrow it. */
  merge: string;
  /**
   * Multi-commit caveat, shown only when a file appears in fewer commits than were
   * selected. Absent for a single-commit flow, where it is unreachable by construction.
   */
  partialNote?: string;
}

/** Default: the revert flow (DESIGN.md 2.11.4). */
const REVERT_SCOPE_KEYS: ScopeCopyKeys = {
  heading: 'log.revertScopeTitle',
  ok: 'log.revertConfirm',
  all: 'log.revertScopeAll',
  partial: 'log.revertScopePartial',
  empty: 'log.revertScopeEmpty',
  loading: 'log.revertScopeLoading',
  loadFailed: 'log.revertScopeLoadFailed',
  noFiles: 'log.revertScopeNoFiles',
  merge: 'log.revertScopeMerge',
  partialNote: 'log.revertScopePartialNote',
};

/**
 * The drop flow (DESIGN.md 2.11.4 「Drop Selected Changes」). `loading` and
 * `noFiles` deliberately point at the revert keys: both sentences state a fact about the
 * repository ("the list is still arriving", "this commit changes no files") with no verb
 * of the operation in them, and a second identical string is a second one to translate wrong.
 */
const DROP_SCOPE_KEYS: ScopeCopyKeys = {
  heading: 'log.dropScopeTitle',
  ok: 'log.dropScopeConfirm',
  all: 'log.dropScopeAll',
  partial: 'log.dropScopePartial',
  empty: 'log.dropScopeEmpty',
  loading: 'log.revertScopeLoading',
  loadFailed: 'log.dropScopeLoadFailed',
  noFiles: 'log.revertScopeNoFiles',
  merge: 'log.dropScopeMerge',
};

/** Re-exported for the drop entry point in the log panes. */
export const DROP_SCOPE_COPY = DROP_SCOPE_KEYS;

/**
 * Open the revert confirmation with its file checklist.
 *
 * One `RevertScope` instance per open dialog lives in this closure: the checklist mutates
 * it, `onOk` reads it once, and neither endpoint depends on a React render happening in
 * between (the confirm instance is imperative and outlives renders). OK starts disabled
 * because the scope is unknown until every target commit's detail has loaded — an unknown
 * scope must never execute as a full revert; falling back to "revert everything" would
 * disguise "scope unknown" as "scope is everything" (brief §2.1-6).
 */
export function openRevertScopeConfirm(
  modal: AppModal,
  t: TFunction,
  options: RevertScopeConfirmOptions,
): void {
  const copy = options.copy ?? REVERT_SCOPE_KEYS;
  // `mergeRefuses` is fixed at construction because it is a fact about the operation, not
  // about the data that arrives later — a scope that changed its mind about whether a merge
  // is executable when the details landed would flicker the OK button.
  const scope = new RevertScope({ mergeRefuses: options.mergeRefuses === true });
  const instance = modal.confirm({
    title: options.title,
    content: <RevertScopeField scope={scope} copy={copy} />,
    width: PATH_LIST_CONFIRM_WIDTH,
    okText: t(copy.ok),
    cancelText: t('context.cancel'),
    okButtonProps: { disabled: true, danger: options.danger === true },
    // The answer is read once, here, from the one instance that produced it; `answer()`
    // guarantees `paths` and `mainline` are never both set (RevertScope.mainlineArg).
    onOk: () => options.run(scope.answer()),
  });
  // `update` shallow-merges the config (antd HookModal), so replacing `okButtonProps`
  // wholesale is exactly what we want — the disabled flag is its only *changing* field here,
  // and `danger` is carried through every update so a re-enable cannot lose it.
  scope.onAvailabilityChange = (canOk) =>
    instance.update({ okButtonProps: { disabled: !canOk, danger: options.danger === true } });
  void Promise.all(options.ids.map((id) => api.repoLogDetail(options.repoId, id)))
    .then((details) => scope.loaded(buildRevertScopeData(details)))
    // A failed load also lands in the engine-error lane elsewhere; here the honest UI
    // answer is a disabled OK plus the reason (see the initial `disabled: true` above).
    .catch(() => scope.failed(copy.loadFailed));
}

/**
 * One honest sentence about the current scope. The OK button is disabled exactly when
 * this returns the copy's `empty`, `loading` or `loadFailed` string, so the note beside
 * the button can never contradict it.
 */
export function revertScopeNote(
  t: TFunction,
  scope: RevertScope,
  copy: ScopeCopyKeys = REVERT_SCOPE_KEYS,
): string {
  if (scope.loading) return t(copy.loading);
  if (scope.errorKey) return t(scope.errorKey);
  if (scope.hasMerge) return t(copy.merge);
  if (scope.files.length === 0) return t(copy.noFiles);
  if (scope.selectedCount === 0) return t(copy.empty);
  if (scope.selectedCount === scope.files.length) return t(copy.all, { count: scope.files.length });
  return t(copy.partial, { count: scope.selectedCount, total: scope.files.length });
}

export interface RevertScopeFieldProps {
  scope: RevertScope;
  copy?: ScopeCopyKeys;
}

export function RevertScopeField({ scope, copy = REVERT_SCOPE_KEYS }: RevertScopeFieldProps) {
  const { t } = useTranslation();
  // The scope object holds the state (it must survive outside React — see
  // `openRevertScopeConfirm`); this counter only re-renders the subtree on change.
  const [, bump] = useState(0);
  scope.onChange = () => bump((n) => n + 1);

  // The list shows whenever there is something to scope; even a one-file commit gets its
  // checkbox, so "default all-selected" is visible rather than implied.
  const showList = !scope.loading && !scope.errorKey && scope.files.length > 0;
  return (
    <div>
      <div style={{ marginBottom: 'var(--ag-dialog-line-gap)' }}>{t(copy.heading)}</div>
      {/* The parent choice, in the same confirm as the checklist (never a second dialog: one
          intent should need one answer, and a dialog stacked on a dialog makes "Cancel"
          ambiguous). Renders only when a merge is in scope and the flow can act on the answer,
          so the drop flow — whose merge answer is a refusal — never grows a control that leads
          to a rejected command. */}
      {scope.choosesMainline && scope.maxSelectable !== null ? (
        <MainlineField
          maxSelectable={scope.maxSelectable}
          merges={scope.merges}
          selected={scope.mainline}
          picks={(index) => scope.setMainline(index)}
          copy={MAINLINE_FIELD_REVERT_COPY}
        />
      ) : null}
      {showList ? (
        <div style={{ maxHeight: SCOPE_LIST_MAX_HEIGHT, overflow: 'auto' }}>
          {scope.files.map((file) => (
            <label
              key={file.path}
              title={file.path}
              /* `--ag-space-2` (8px), where this row used to write `gap: 6`. Two
                 reasons it moved rather than stayed: the reference IDE spaces a
                 checkbox from what follows it by 8px (measured off its change-tree
                 rows: a 20px box, then 8px, then the next mark), and 8 is on the
                 spacing scale while 6 is not, so this row now tightens to 4px under
                 compact density like every other gap in the dialog. Verified against
                 a rendered AntD `Checkbox` that the gap does not stack with AntD's
                 own `.ant-checkbox + span` label padding: with no label child the
                 wrapper holds one `<span>`, so the 8px is the whole distance. */
              style={{ display: 'flex', alignItems: 'center', gap: 'var(--ag-space-2)', padding: 'var(--ag-space-1-2) 0' }}
            >
              <Checkbox
                // A merge scope renders its checkboxes read-only: the checklist cannot
                // narrow a merge (the engine diffs the first parent), and a checkbox that
                // looks operable but is inert is the fake control D32 forbids. The row is
                // kept so the user sees exactly what the whole-commit revert covers.
                disabled={scope.hasMerge}
                checked={scope.isChecked(file.path)}
                onChange={() => scope.toggle(file.path)}
              />
              <StatusBadge badge={CHANGE_BADGE[file.kind]} className={badgeClass(file.kind)} />
              <span style={{ flex: 1, minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                {file.path}
              </span>
              {file.commitCount > 1 ? (
                <span>{t('log.revertScopeInCommits', { count: file.commitCount })}</span>
              ) : null}
            </label>
          ))}
        </div>
      ) : null}
      <div style={{ marginTop: 'var(--ag-dialog-line-gap)' }}>{revertScopeNote(t, scope, copy)}</div>
      {copy.partialNote && scope.partialMembership ? <div>{t(copy.partialNote)}</div> : null}
    </div>
  );
}
