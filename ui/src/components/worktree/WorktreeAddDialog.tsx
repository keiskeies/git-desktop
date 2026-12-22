import { useEffect, useState } from 'react';
import { App as AntApp, Button, Input, Modal, Radio } from 'antd';
import { FolderOpenOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { isTauri, pickDirectory, toApiError } from '../../api/commands';
import type { WorktreeAddTarget, WorktreeDto } from '../../api/types';
import { useAppStore } from '../../store/appStore';
import { useWorktreeStore } from '../../store/worktreeStore';
import { messageKeyOf, validateRefName } from '../../lib/repoOps';
import {
  requestWorktreeRowOpen,
  worktreeBranchInUse,
  type BranchInUseDecision,
} from '../../lib/worktreeBranchInUse';
import { DialogBody, DialogError, Field } from '../common/DialogForm';

export interface WorktreeAddDialogProps {
  open: boolean;
  onClose: () => void;
}

/**
 * The three shapes are keyed off `target.type` rather than inferred from which input is
 * filled, because plain `git worktree add <path>` invents a branch named after the
 * directory when it is not told otherwise. A dialog that lets a blank field decide the
 * operation would hand that guess to git.
 */
type TargetKind = WorktreeAddTarget['type'];

/** Suffix separator for a suggested branch name; `-` is valid in a ref name at this position. */
const SUGGESTION_SEPARATOR = '-';

/**
 * Suggests the first branch name in the `<current>-2`, `<current>-3`, … sequence that no
 * registered worktree has checked out.
 *
 * Basis for the sequence: the unsuffixed name is taken by construction — it is the branch the
 * user is standing on, and git refuses to check one branch out in two working copies — so the
 * first *possible* name is the suffixed one, which is why the count starts at 2 and not 1. The
 * shape follows the "Copy 2 / Copy 3" convention people already know from duplicated files.
 *
 * The walk cannot spin: `taken` is finite, so at most `taken.size` ordinals collide and the
 * first free one is reached — no artificial cap is needed to guarantee termination.
 */
function suggestBranchName(branch: string, taken: ReadonlySet<string>): string {
  let ordinal = 2;
  while (taken.has(`${branch}${SUGGESTION_SEPARATOR}${ordinal}`)) ordinal += 1;
  return `${branch}${SUGGESTION_SEPARATOR}${ordinal}`;
}

/**
 * Every branch name git would refuse to check out again, from the data already in memory.
 *
 * The worktree listing is loaded by the pane, so opening the dialog through the command
 * palette can reach this before it exists; then the current branch is the only name known to
 * be taken, which still yields `-2`. If that name happens to exist as an unused branch, git
 * answers with its own `worktree.branch_exists` sentence and the field is editable. A prefetch
 * here would add a request and a loading state to a field that is only a starting point.
 */
function takenBranches(): ReadonlySet<string> {
  const { activeRepoId } = useAppStore.getState();
  const branches = new Set<string>();
  const listing = useWorktreeStore.getState();
  if (activeRepoId && listing.loadedFor === activeRepoId) {
    for (const row of listing.list?.worktrees ?? []) {
      if (row.branch) branches.add(row.branch);
    }
  }
  const head = useAppStore
    .getState()
    .activeTab()?.snapshot?.headBranch;
  if (head) branches.add(head);
  return branches;
}

/**
 * The worktree rows at the moment of a failed submission, read the same snapshot way as
 * {@link takenBranches} for the same reason: a background refresh landing between the
 * refusal and the decision must not make the action row talk about rows the user never
 * saw. An absent listing (a palette-opened dialog before the pane loaded) is the honest
 * "no holder found" case, not a second fetch — the refresh button exists for exactly
 * that gap.
 */
function listedRows(): readonly WorktreeDto[] {
  const { activeRepoId } = useAppStore.getState();
  const listing = useWorktreeStore.getState();
  if (!activeRepoId || listing.loadedFor !== activeRepoId) return [];
  return listing.list?.worktrees ?? [];
}

export function WorktreeAddDialog({ open, onClose }: WorktreeAddDialogProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const mutate = useWorktreeStore((state) => state.mutate);
  const load = useWorktreeStore((state) => state.load);

  const [kind, setKind] = useState<TargetKind>('new_branch');
  const [path, setPath] = useState('');
  const [name, setName] = useState('');
  const [startPoint, setStartPoint] = useState('');
  const [revision, setRevision] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Set alongside `error` only when the refusal is the branch-in-use code: the engine's
  // sentence stays the headline, this adds what can be done about it (DESIGN.md 2.11.3
  // 「Open Worktree」). `null` everywhere else keeps every other failure rendering exactly as
  // it did before — including the `not-applicable` decision, so no arm of this union has
  // to defend a render path with no buttons and no sentence of its own.
  const [offer, setOffer] = useState<Exclude<BranchInUseDecision, { kind: 'not-applicable' }> | null>(null);

  useEffect(() => {
    if (!open) return;
    // `new_branch` is the default because it is the operation the panel exists for, and the
    // suggested name follows the branch the user is on — the common case being "take this
    // work in another directory while I stay here".
    //
    // The branch is read imperatively for the one moment the dialog opens instead of being a
    // reactive dependency: snapshots refresh while the dialog is open, and a background
    // refresh would otherwise wipe a name the user is still typing.
    const headBranch =
      useAppStore
        .getState()
        .activeTab()?.snapshot?.headBranch ??
      null;
    setKind('new_branch');
    setPath('');
    setName(headBranch ? suggestBranchName(headBranch, takenBranches()) : '');
    setStartPoint('');
    setRevision('');
    setBusy(false);
    setError(null);
    setOffer(null);
  }, [open]);

  const copy = (key: string) => t(key, { defaultValue: key });
  const copyWith = (key: string, values: Record<string, string>) => t(key, { ...values, defaultValue: key });

  /**
   * Error text and action row always move together: the offer exists only as the answer
   * to the sentence above it, so every path that changes the error — including clearing
   * it — must restate the offer in the same tick or a stale button would outlive the
   * refusal it fixes.
   */
  const showFailure = (
    text: string | null,
    decision: Exclude<BranchInUseDecision, { kind: 'not-applicable' }> | null = null,
  ) => {
    setError(text);
    setOffer(decision);
  };

  const browse = async () => {
    const directory = await pickDirectory(copy('worktree.pickTitle'));
    if (directory) setPath(directory);
  };

  const submit = async () => {
    if (busy || !repoId) return;
    const trimmedPath = path.trim();
    if (!trimmedPath) {
      showFailure(copy('worktree.path_empty'));
      return;
    }
    let target: WorktreeAddTarget;
    if (kind === 'new_branch') {
      const trimmedName = name.trim();
      if (!trimmedName) {
        showFailure(copy('worktree.branch_name_required'));
        return;
      }
      const invalid = validateRefName(trimmedName);
      if (invalid) {
        showFailure(copy(invalid));
        return;
      }
      const start = startPoint.trim();
      target = { type: 'new_branch', name: trimmedName, ...(start ? { startPoint: start } : {}) };
    } else if (kind === 'checkout') {
      const trimmed = revision.trim();
      if (!trimmed) {
        showFailure(copy('worktree.origin_required'));
        return;
      }
      target = { type: 'checkout', revision: trimmed };
    } else {
      const trimmed = revision.trim();
      // An empty revision here is the request "detach at HEAD", which is why this branch
      // does not reject it the way `checkout` does.
      target = { type: 'detached', ...(trimmed ? { revision: trimmed } : {}) };
    }
    await runAdd(trimmedPath, target);
  };

  /**
   * One engine call, one error contract — shared by the form submission and the
   * detached retry below, so a retry cannot drift into handling the refusal differently
   * from the first attempt (which is the only way the retry earns its button).
   */
  const runAdd = async (destination: string, target: WorktreeAddTarget) => {
    if (busy || !repoId) return;
    setBusy(true);
    showFailure(null);
    try {
      // `runHooks` is left absent on purpose: absent means "follow the global
      // `git.runHooks` setting". Sending `true` here would silently override a user who
      // turned hooks off, and sending `false` would skip a hook the user expects to run.
      const result = await mutate({ type: 'worktreeAdd', repoId, request: { path: destination, target } });
      if (!result) return;
      message.success(copy('worktree.added'));
      onClose();
    } catch (failure) {
      const apiError = toApiError(failure);
      // The decision is made against the rows the user was looking at, not a re-read
      // list — see `listedRows`. `not-applicable` keeps the state `null` so the render
      // rule for every other failure stays "no offer, nothing to clean up".
      const decision = worktreeBranchInUse(apiError.code, target, listedRows());
      showFailure(copy(messageKeyOf(failure)), decision.kind === 'not-applicable' ? null : decision);
    } finally {
      setBusy(false);
    }
  };

  /**
   * "打开该工作区": hand the holder to the pane's own opener, which owns the bare-row
   * guard and the `worktree.openFailed` toast. The pane may not be mounted (the palette
   * can open this dialog directly), and then the fallback runs the same primitive the
   * pane's `open` runs — `openRepository` plus the same toast — rather than a second
   * idea of what "open a row" means.
   */
  const openHolder = async (row: WorktreeDto) => {
    if (requestWorktreeRowOpen(row)) return;
    // Same primitive as the pane's `open`, including its bare-row guard: a bare repository
    // has no working copy to show, and opening its git directory as a tab would be the bug
    // the pane already refuses. The toast fires only when a real open was attempted.
    if (row.bare) return;
    const opened = await useAppStore.getState().openRepository(row.path);
    if (!opened) message.error(copy('worktree.openFailed'));
  };

  /**
   * Secondary offer: create the folder detached at the revision the refusal named, which
   * checks no branch out and therefore cannot collide with the holder. It re-submits the
   * decision's own `candidate` — the string git refused — not whatever is in the inputs
   * now, so what the user previews is what failed. `path` stays as typed: the refusal was
   * never about the location.
   */
  const retryDetached = () => {
    if (!offer) return;
    void runAdd(path.trim(), { type: 'detached', revision: offer.candidate });
  };

  // Hoisted so the open button's handler captures a row the compiler has already
  // narrowed: `offer.row` is only null in the stale arm, and a property narrowing
  // does not survive into an `onClick` closure.
  const holderRow = offer?.row ?? null;

  return (
    <Modal
      open={open}
      title={copy('worktree.addTitle')}
      onCancel={onClose}
      onOk={() => void submit()}
      okText={copy('worktree.add')}
      cancelText={copy('context.cancel')}
      confirmLoading={busy}
      width={520}
      destroyOnHidden
    >
      <DialogBody onSubmit={() => void submit()}>
        <Radio.Group
          className="ag-worktree-modes"
          value={kind}
          // `revision` means a different thing in two of the three modes, so switching mode
          // clears it rather than letting a value the user typed for one operation be
          // submitted as the other.
          onChange={(event) => {
            setKind(event.target.value as TargetKind);
            setRevision('');
            // The error and its action row clear together: the offer was computed from
            // the *previous* mode's submission, and keeping its buttons under a form
            // that now describes another operation is how stale actions outlive the
            // refusal they answered.
            showFailure(null);
          }}
        >
          <Radio value="new_branch">{copy('worktree.modeNewBranch')}</Radio>
          <Radio value="checkout">{copy('worktree.modeCheckout')}</Radio>
          <Radio value="detached">{copy('worktree.modeDetached')}</Radio>
        </Radio.Group>
        <Field label={copy('worktree.pathLabel')} hint={copy('worktree.pathHint')}>
          <div className="ag-open-path">
            <Input
              autoFocus
              value={path}
              onChange={(event) => setPath(event.target.value)}
              placeholder={copy('worktree.pathPlaceholder')}
              spellCheck={false}
            />
            <Button icon={<FolderOpenOutlined />} onClick={() => void browse()} disabled={!isTauri()}>
              {copy('worktree.browse')}
            </Button>
          </div>
        </Field>
        {kind === 'new_branch' ? (
          <>
            <Field label={copy('worktree.branchNameLabel')}>
              <Input
                value={name}
                onChange={(event) => setName(event.target.value)}
                spellCheck={false}
                autoComplete="off"
              />
            </Field>
            <Field label={copy('worktree.startPointLabel')} hint={copy('worktree.startPointHint')}>
              <Input
                value={startPoint}
                onChange={(event) => setStartPoint(event.target.value)}
                spellCheck={false}
                autoComplete="off"
              />
            </Field>
          </>
        ) : null}
        {kind !== 'new_branch' ? (
          <Field
            label={kind === 'checkout' ? copy('worktree.revisionLabel') : copy('worktree.detachAtLabel')}
            hint={kind === 'checkout' ? copy('worktree.revisionHint') : copy('worktree.detachAtHint')}
          >
            <Input
              value={revision}
              onChange={(event) => setRevision(event.target.value)}
              spellCheck={false}
              autoComplete="off"
            />
          </Field>
        ) : null}
        <DialogError text={error} />
        {offer ? (
          // Additive to the engine's sentence above it, never a replacement: 2.9.2 asked
          // for the actionable half of a refusal that was true but useless on its own.
          // Every button here comes from the decision module, which only offers what the
          // rows actually prove — an arm with no exit renders its sentence alone, with no
          // dead control to discover that.
          <div className="ag-worktree-add-actions">
            <span>
              {/* `path` is passed to every note; i18next ignores the value when the
                  string does not name it, which is why the two path-free sentences
                  (current holder, stale list) do not need a second call shape. */}
              {holderRow ? copyWith(offer.noteKey, { path: holderRow.path }) : copy(offer.noteKey)}
            </span>
            {offer.openKey && holderRow ? (
              <Button autoFocus type="primary" onClick={() => void openHolder(holderRow)}>
                {copy(offer.openKey)}
              </Button>
            ) : null}
            {offer.detachKey ? <Button onClick={retryDetached}>{copy(offer.detachKey)}</Button> : null}
            {offer.refreshKey ? (
              <Button onClick={() => repoId && void load(repoId)}>{copy(offer.refreshKey)}</Button>
            ) : null}
          </div>
        ) : null}
      </DialogBody>
    </Modal>
  );
}
