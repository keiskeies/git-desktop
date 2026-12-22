import { useEffect, useState } from 'react';
import { App as AntApp, Button, Modal } from 'antd';
import { useTranslation } from 'react-i18next';
import type {
  BlockReasonDto,
  CheckoutBlockedDto,
  CheckoutRenamedDto,
} from '../../api/types';
import { useAppStore } from '../../store/appStore';
import { useSettingsStore } from '../../store/settingsStore';
import {
  checkoutLaneFor,
  checkoutRenameConfirmCopy,
  fetchCheckoutRenameBlockers,
  runCheckoutRenameAndSwitch,
  runCheckoutResolving,
  type CheckoutStrategy,
} from '../../lib/checkoutOps';
import { messageDetailOf, messageKeyOf } from '../../lib/repoOps';
import { offerUndo } from '../../lib/undo';
import { DialogBody, DialogError } from '../common/DialogForm';

export interface CheckoutBlockedDialogProps {
  open: boolean;
  /** Branch the user asked to switch to. */
  name: string;
  plan: CheckoutBlockedDto | null;
  onClose: () => void;
}

/**
 * Two labels per reason, because they answer different questions. The engine owns
 * the per-path explanation (2.10.4 forbids handing git's raw output to the user,
 * so the engine names the reason and the catalogue words it); the chip is screen
 * copy that has to fit a narrow column. Every key is written as a literal so the
 * i18n gate can prove it exists.
 */
function reasonNote(reason: BlockReasonDto): string {
  switch (reason) {
    case 'local_changes':
      return 'checkout.block.local_changes';
    case 'untracked':
      return 'checkout.block.untracked';
    case 'staged_removal':
      return 'checkout.block.staged_removal';
  }
}

function reasonChip(reason: BlockReasonDto): string {
  switch (reason) {
    case 'local_changes':
      return 'checkout.blocked.reasonLocal';
    case 'untracked':
      return 'checkout.blocked.reasonUntracked';
    case 'staged_removal':
      return 'checkout.blocked.reasonStagedRemoval';
  }
}

/**
 * Smart Checkout (DESIGN.md 2.10.4): say what is in the way in the engine's own
 * words, then offer the way round it that fits those words. Cancel is the safe
 * default; the destructive footer additionally asks, honouring 2.13.1
 * confirmDangerousActions.
 *
 * The four verbs are not four buttons on every refusal — the rule lives in
 * `checkoutLaneFor` (lib/checkoutOps.ts) next to the engine guards it is read off.
 * 「改名」 is DESIGN.md 2.10.4's non-destructive exit for the untracked row (D123) and
 * the reason this dialog's shape matches `StashBlockedDialog`: the two lanes refuse
 * the same collision, and a user who hits it from the stash list and from the branch
 * switch should meet one answer. In particular this dialog offers **no deletion of
 * untracked files** — 2.10.4 的未跟踪行「不提供"删除"」 — so an untracked-only refusal is no
 * longer a choice between a verb that cannot work and a delete.
 */
export function CheckoutBlockedDialog({ open, name, plan, onClose }: CheckoutBlockedDialogProps) {
  const { t } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const confirmDangerous = useSettingsStore((state) => state.settings.behavior.confirmDangerousActions);
  // Which request is in flight, not merely "something is", so each action spins on
  // its own button and the others merely go dead. `confirm` covers the blocker
  // re-read *and* the write it hands over: while the count the confirmation would
  // quote is unknown, nothing else may mutate the tree.
  const [busy, setBusy] = useState<CheckoutStrategy | 'confirm' | 'rename' | null>(null);
  // One object, not two states: a failure's detail is the engine's `context` — the
  // blocker list of `checkout.rename_no_room`, the resisting paths of
  // `stash.rename_failed` (the shared write lane mints it) — which are paths, so
  // untranslated and not re-derivable here, and meaningless without the sentence above.
  const [error, setError] = useState<{ text: string; detail: string | null } | null>(null);
  // A discard that freed nothing makes the engine refuse again with a fresh list;
  // the dialog shows that list instead of the one it was opened with.
  const [current, setCurrent] = useState<CheckoutBlockedDto | null>(plan);
  // What 「改名」 actually moved, kept for the rest of this dialog's life. Not a toast:
  // the new name is the evidence that nothing was deleted, and the user needs it after
  // the dialog's other news has been read — which is the moment a toast dismisses
  // itself (D123 ⑦).
  const [renamed, setRenamed] = useState<CheckoutRenamedDto[] | null>(null);
  // 「改名」 pressed and found nothing left to move: the tree cleared itself between the
  // refusal and this click, so a plain switch is now the whole answer.
  const [cleared, setCleared] = useState(false);
  // 「改名」 pressed while every blocker is out of names: the paths the engine would have
  // renamed to but cannot. A list rather than a flag because these are the exact files
  // the user has to free a name for, and they are not readable from anywhere else on
  // screen — the refusal's list names everything in the way, which is a different and
  // usually longer set. Cleared when the tree clears and when a rename moves something
  // (the partition is then recomputed by whatever the write reports), not by a switch
  // that is refused again: a refused switch frees no name.
  const [noRoom, setNoRoom] = useState<string[] | null>(null);
  // The switch *did* run after files were moved. The dialog then stops being a refusal
  // and becomes the report of what happened, so it stays open on its own terms: the
  // moved names are the one piece of information the user cannot get anywhere else — no
  // panel lists a file that is no longer at its own path. Kept as the switch copy's
  // conflict count rather than a rendered sentence, so the line repaints with the live
  // language for as long as this dialog is open.
  const [done, setDone] = useState<{ conflicts: number } | null>(null);

  useEffect(() => {
    if (!open) return;
    setCurrent(plan);
    setRenamed(null);
    setCleared(false);
    setNoRoom(null);
    setDone(null);
    setBusy(null);
    setError(null);
  }, [open, plan, name]);

  const resolve = async (strategy: CheckoutStrategy) => {
    if (!repoId || busy) return;
    setBusy(strategy);
    setError(null);
    // Anchor for the undo offer's freshness gate: read before the mutation,
    // never after (offerUndo refuses records stamped before this instant).
    const startedAtMs = Date.now();
    try {
      const result = await runCheckoutResolving(repoId, name, strategy);
      if (result.kind === 'switched') {
        // A conflicted restore is a switch with a qualifier (2.10.4): the branch
        // did change, so the copy says both, and the conflict banner takes over
        // the resolution from here.
        const conflicts = result.restoreConflicts.length;
        message.success(
          conflicts > 0
            ? t('checkout.blocked.restoredConflicts', { name, count: conflicts })
            : strategy === 'stash'
              ? t('checkout.blocked.stashedSwitched', { name })
              : strategy === 'unstage'
                ? t('checkout.blocked.unstagedSwitched', { name })
                : t('checkout.blocked.switched', { name }),
        );
        void offerUndo(repoId, ['checkout'], startedAtMs);
        onClose();
        return;
      }
      setCurrent(result.plan);
      setError({ text: t('checkout.blocked.stillBlocked'), detail: null });
    } catch (failure) {
      const key = messageKeyOf(failure);
      setError({ text: t(key, { defaultValue: key }), detail: messageDetailOf(failure) });
    } finally {
      setBusy(null);
    }
  };

  /**
   * The 「改名」 write and the switch it was confirmed for (2.10.4 / D123).
   *
   * Reached only from the confirmation, so the count the user agreed to is the count
   * the engine re-derives at that instant — `checkout_rename_and_switch` picks the
   * destination names then rather than replaying a plan, which is why nothing here can
   * quote a destination before it exists.
   */
  const renameAndSwitch = async () => {
    if (!repoId) return;
    setBusy('rename');
    setError(null);
    // Read before the mutation for the same reason {@link resolve} does: the engine
    // records the undo entry for the ref move inside this one command
    // (`router.rs` `checkout_rename_and_switch` → `with_undo`), so the record can
    // legitimately carry a stamp from within the call but never an earlier one.
    const startedAtMs = Date.now();
    try {
      const result = await runCheckoutRenameAndSwitch(repoId, name);
      // Reported on both arms: the moves happened even when the switch was refused
      // again, and a dialog that showed only the new refusal would hide files the user
      // now has under different names.
      setRenamed(result.renamed);
      // A rename that got this far moved at least one file, so the "nothing has a free
      // name" report above is stale; on the blocked arm the fresh blockers carry a
      // fresh partition the next 「改名」 will read.
      setNoRoom(null);
      if (result.kind === 'switched') {
        // Two endings. When nothing needed moving (the tree cleared itself after the
        // re-read) the write did nothing and the switch is an ordinary success — same
        // ending as the plain footer, so the same toast and close. When files *were*
        // moved, their new names are news the user has to be told before this dialog
        // goes away, so the dialog stays and reports.
        if (result.renamed.length === 0) {
          message.success(t('checkout.blocked.switched', { name }));
          void offerUndo(repoId, ['checkout'], startedAtMs);
          onClose();
          return;
        }
        setCleared(false);
        // The refusal list is gone under the report: those rows describe files that are
        // now at other paths, and the switch already happened, so every one of the
        // four verbs below would act on a refusal that no longer exists.
        setCurrent(null);
        setDone({ conflicts: result.restoreConflicts.length });
        void offerUndo(repoId, ['checkout'], startedAtMs);
        return;
      }
      // 「the tree cleared itself」 is disproved by a fresh refusal, so that notice goes
      // away rather than sitting above a list of files that are plainly there.
      setCleared(false);
      setCurrent(result.plan);
      setError({ text: t('checkout.blocked.stillBlocked'), detail: null });
    } catch (failure) {
      const key = messageKeyOf(failure);
      // The detail is the load-bearing half here: `checkout.rename_no_room` and
      // `stash.rename_failed` both put paths in `ApiError.context`.
      setError({ text: t(key, { defaultValue: key }), detail: messageDetailOf(failure) });
    } finally {
      setBusy(null);
    }
  };

  /**
   * 「改名」 pressed: re-read the blockers, then ask about *those*.
   *
   * The re-read is not redundant with the refusal on screen — the engine's pre-check
   * and this command probe at different instants, and a confirmation that counts files
   * it no longer needs to move is a confirmation of something else. A zero count is
   * good news, not an error: someone cleared the tree, so a plain switch is now the
   * whole answer and the button that would rename nothing is not offered.
   *
   * The third answer is the one the engine's partition exists for: blockers in the way
   * and not one of them with a free destination name. That is not a confirmation — the
   * user would press 「改名」 and the engine would refuse, correctly, having touched
   * nothing. So the dialog names the files that are out of names and the one fix that
   * is theirs to make, and leaves the other footers in place for whatever changed
   * meanwhile. Per D123 ⑪ the 「改名」 button is *not* greyed out in this state: a
   * refusal that names files beats a dead control.
   */
  const askBeforeRenaming = async () => {
    if (!repoId || busy) return;
    setBusy('confirm');
    setError(null);
    try {
      const blockers = await fetchCheckoutRenameBlockers(repoId, name);
      if (blockers.pathCount === 0) {
        setCleared(true);
        setNoRoom(null);
        return;
      }
      if (blockers.movablePaths.length === 0) {
        setNoRoom(blockers.stuckPaths);
        return;
      }
      setNoRoom(null);
      const copy = checkoutRenameConfirmCopy(t, blockers, name);
      modal.confirm({
        title: copy.title,
        // One block per line: the confirmation carries the lead sentence plus a line
        // for each set this rename excludes, and a single string joined at the producer
        // would have to invent a sentence separator for the other locale.
        content: <div>{copy.lines.map((line) => <div key={line}>{line}</div>)}</div>,
        okText: copy.okText,
        cancelText: copy.cancelText,
        // Awaited, so the shared busy flag stays on this lane for the whole write
        // instead of being released by this function's finally the instant the
        // confirmation hands the work over. No `okButtonProps: { danger: true }`:
        // a rename deletes nothing, and crying wolf in the one dialog the user is
        // actually reading is the costliest styling mistake available (D123 ⑧).
        onOk: () => renameAndSwitch(),
      });
    } catch (failure) {
      const key = messageKeyOf(failure);
      setError({ text: t(key, { defaultValue: key }), detail: messageDetailOf(failure) });
    } finally {
      setBusy(null);
    }
  };

  const askBeforeDiscarding = () => {
    if (!confirmDangerous) {
      void resolve('discard');
      return;
    }
    modal.confirm({
      title: t('checkout.blocked.discardConfirmTitle'),
      content: t('checkout.blocked.discardConfirmBody'),
      okText: t('checkout.blocked.discardOk'),
      cancelText: t('context.cancel'),
      okButtonProps: { danger: true },
      onOk: () => resolve('discard'),
    });
  };

  const rows = current?.blocked ?? [];
  const remaining = Math.max(0, (current?.blockedCount ?? 0) - rows.length);
  // Read off the engine's per-reason totals, never off `rows`: the window is sorted
  // across the mixed reasons and cut at the engine's cap, so a plan whose untracked rows
  // were crowded out of it would be offered 「丢弃并切换」 — the one verb D123 forbids for
  // those files — and withheld 「改名」. `checkoutLaneFor` carries the rest of the argument.
  const lane = current === null ? null : checkoutLaneFor(current.byReason);
  const moves = renamed ?? [];
  const moved = moves.length > 0;
  // Once files have been moved and the switch was *still* refused, the fresh blockers
  // are exactly what 「改名」 clears, so it takes the primary slot. Emphasis moves and
  // the labels do not: swapping words under a button the user has already read is how
  // a dialog teaches them to re-read the footer instead of trusting it.
  const emphasis = moved ? 'rename' : lane;
  // After a switch that moved files the other verbs are gone rather than disabled: the
  // branch changed, so a second press of any of them would act on a refusal that no
  // longer exists. One way out only, and it is not 「取消」 — nothing is being cancelled.
  const buttons = done
    ? [
        <Button key="done" type="primary" onClick={onClose} disabled={busy !== null}>
          {t('checkout.blocked.done')}
        </Button>,
      ]
    : [
        <Button key="cancel" onClick={onClose} disabled={busy !== null}>
          {t(moved ? 'checkout.blocked.done' : 'context.cancel')}
        </Button>,
        // Destructive, therefore always danger-styled and never primary. Hidden for any
        // plan that holds an untracked row: for that row D123 keeps deletion in the
        // changed list, where each file is its own confirmed decision, and the
        // 2.10.4 untracked row spells 「不提供"删除"」 for this dialog. `lane` is 'rename' exactly when the
        // engine counted an untracked row, which is why this test is on the lane and not
        // on the rows the window happened to keep.
        lane === 'stash' || lane === 'unstage' ? (
          <Button
            key="discard"
            danger
            onClick={askBeforeDiscarding}
            disabled={busy !== null && busy !== 'discard'}
          >
            {t('checkout.blocked.discard')}
          </Button>
        ) : null,
        // 「改名」 appears whenever there is an untracked row to move. It stays enabled in
        // the out-of-names state on purpose — see {@link askBeforeRenaming}.
        lane === 'rename' || moved ? (
          <Button
            key="rename"
            type={emphasis === 'rename' ? 'primary' : 'default'}
            onClick={() => void askBeforeRenaming()}
            loading={busy === 'confirm' || busy === 'rename'}
            disabled={busy === 'stash' || busy === 'unstage' || busy === 'discard'}
          >
            {t('checkout.blocked.renameAction')}
          </Button>
        ) : null,
        lane === 'stash' || lane === 'unstage' ? (
          <Button
            key={lane}
            type={emphasis === lane ? 'primary' : 'default'}
            onClick={() => void resolve(lane)}
            loading={busy === lane}
            disabled={busy === 'confirm' || busy === 'rename' || busy === 'discard'}
          >
            {t(lane === 'stash' ? 'checkout.blocked.stash' : 'checkout.blocked.unstage')}
          </Button>
        ) : null,
      ].filter((button) => button !== null);

  return (
    <Modal
      open={open}
      title={t(done ? 'checkout.blocked.renamedDoneTitle' : 'checkout.blocked.title', { name })}
      onCancel={onClose}
      maskClosable={false}
      width={520}
      destroyOnHidden
      footer={buttons}
    >
      <DialogBody>
        {/* A clean switch is not repeated under a title that already says it; the
            conflicted line is, because the title cannot carry the count and the
            conflict banner needs the user to have read why it is there. */}
        {/* Says the one thing the user cannot infer from a list of blocked paths: this
            dialog is a proposal, not an aftermath. Suppressed under the report, where the
            opposite is now true — files *were* moved and the branch did change — and
            suppressed once the list is gone, since there is nothing left to be reassured
            about. */}
        {done || rows.length === 0 ? null : (
          <p className="ag-dialog-text">{t('checkout.blocked.intro')}</p>
        )}
        {done && done.conflicts > 0 ? (
          <p className="ag-dialog-text">
            {t('checkout.blocked.restoredConflicts', { name, count: done.conflicts })}
          </p>
        ) : null}
        {moved ? (
          <div className="ag-field">
            <div className="ag-field-label">
              {t('checkout.blocked.renamedLabel', { count: moves.length })}
            </div>
            {/* The refusal's frame on purpose: before and after one click this dialog
                lists the same paths, and a row that changes box or font between the two
                reads as two different facts rather than one event. The cells are the
                shared rename cells, not `.ag-checkout-blocked-path` — that cell
                ellipsizes, and the clipped tail is exactly the suffix the user has to
                read and type. Old name first, new name second: the user scans for the
                file they remember. */}
            <div className="ag-checkout-blocked-list">
              {moves.map((move) => (
                <div key={move.from} className="ag-renamed-row">
                  <span className="ag-renamed-path" title={move.from}>
                    {move.from}
                  </span>
                  <span className="ag-renamed-arrow">{t('checkout.blocked.renamedArrow')}</span>
                  <span className="ag-renamed-path" title={move.to}>
                    {move.to}
                  </span>
                </div>
              ))}
            </div>
            <p className="ag-dialog-hint">{t('checkout.blocked.renamedNote')}</p>
          </div>
        ) : null}
        {cleared ? (
          <p className="ag-dialog-text">{t('checkout.blocked.renameTreeCleared')}</p>
        ) : null}
        {noRoom ? (
          <div className="ag-field">
            <div className="ag-field-label">
              {t('checkout.blocked.renameNoRoom', { count: noRoom.length })}
            </div>
            <div className="ag-checkout-blocked-list">
              {noRoom.map((path) => (
                // The refusal's own row, minus the reason chip: these are paths from the
                // list the user was just reading, and a second visual for the same kind
                // of row would ask "which list am I looking at?". The reason is the same
                // for every row here, which is why it is said once above instead.
                <div key={path} className="ag-checkout-blocked-row" title={path}>
                  <span className="ag-checkout-blocked-path">{path}</span>
                </div>
              ))}
            </div>
            <p className="ag-dialog-hint">{t('checkout.blocked.renameNoRoomNote')}</p>
          </div>
        ) : null}
        {rows.length > 0 ? (
          <div className="ag-field">
            <div className="ag-field-label">
              {t('checkout.blocked.pathsLabel', { count: current?.blockedCount ?? 0 })}
            </div>
            <div className="ag-checkout-blocked-list">
              {rows.map((row) => (
                <div
                  key={`${row.reason}:${row.path}`}
                  className="ag-checkout-blocked-row"
                  title={row.path + ' - ' + t(reasonNote(row.reason))}
                >
                  <span className="ag-checkout-blocked-path">{row.path}</span>
                  <span className="ag-checkout-blocked-reason">{t(reasonChip(row.reason))}</span>
                </div>
              ))}
            </div>
            {remaining > 0 ? (
              <div className="ag-checkout-blocked-more">
                {t('checkout.blocked.morePaths', { count: remaining })}
              </div>
            ) : null}
          </div>
        ) : null}
        {/* The "go fix it yourself" line and the verb explanations belong to a refusal.
            Under the report they would instruct the user about files that were just
            renamed, and about a switch that already happened. */}
        {done ? null : (
          <>
            {lane === 'rename' ? (
              <>
                <p className="ag-dialog-hint">{t('checkout.blocked.renameHint')}</p>
                <p className="ag-dialog-hint">{t('checkout.blocked.stashUnavailableUntracked')}</p>
              </>
            ) : null}
            {lane === 'unstage' ? (
              <>
                <p className="ag-dialog-hint">{t('checkout.blocked.unstageHint')}</p>
                <p className="ag-dialog-hint">{t('checkout.blocked.stashUnavailable')}</p>
              </>
            ) : null}
            {lane === 'stash' ? <p className="ag-dialog-hint">{t('checkout.blocked.stashHint')}</p> : null}
            {lane === 'rename' ? null : (
              <p className="ag-dialog-hint ag-dialog-hint-danger">{t('checkout.blocked.discardHint')}</p>
            )}
          </>
        )}
        <DialogError text={error?.text ?? null} detail={error?.detail ?? null} />
      </DialogBody>
    </Modal>
  );
}
