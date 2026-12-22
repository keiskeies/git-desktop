import { useEffect, useState } from 'react';
import { App as AntApp, Button, Modal } from 'antd';
import { useTranslation } from 'react-i18next';
import type { StashDto, StashRenamedDto } from '../../api/types';
import { useAppStore } from '../../store/appStore';
import {
  blockedOverflow,
  fetchStashRenameBlockers,
  runStashApply,
  runStashRenameAndApply,
  stashRenameConfirmCopy,
  type StashApplyBlocked,
  type StashToast,
} from '../../lib/stashOps';
import { messageDetailOf, messageKeyOf } from '../../lib/repoOps';
import { DialogBody, DialogError } from '../common/DialogForm';

export interface StashBlockedDialogProps {
  open: boolean;
  /** The entry the refusal is about; the retry re-runs the verb on this entry. */
  entry: StashDto | null;
  /** Which verb was asked for — the title answers it, the retry honours it. */
  pop: boolean;
  blocked: StashApplyBlocked | null;
  onClose: () => void;
}

/**
 * An apply/pop the engine refused before spawning git, because applying the
 * entry would overwrite untracked files that are not in it (DESIGN.md 2.14.1,
 * same failure class 2.10.4 settled for a checkout dialog).
 *
 * A modal, not a toast, for three reasons. The user has to *act* on the path
 * list — rename or remove the named files — and a toast dismisses itself at
 * precisely the moment the list becomes actionable. "Nothing happened and your
 * entry is still here" is more sentence than a toast holds. And the checkout
 * lane already answers the identical problem with a dialog; two lanes refusing
 * the same kind of collision in two different surfaces is how a shell starts
 * feeling like three.
 *
 * 取消 / 「改名」 / 重试. The middle button is DESIGN.md 2.10.4's 「改名」 exit
 * (D123): it moves the occupying *untracked* files aside under a suffixed name
 * and re-runs the refused verb, in one engine command. There is still no
 * delete/discard button, for the reason below.
 *
 * No delete button, deliberately: deleting the occupier means guessing which copy
 * of the file the user wants, and the refusal cannot know that — while a rename
 * destroys nothing, which is exactly why it can be offered here and deletion
 * still belongs in the Files panel, where each deletion is its own confirmed
 * decision. 「改名」 is therefore not routed through `confirmDangerousActions`
 * (2.13.1): that setting guards *irreversible* actions, and the rename's own
 * confirmation is what this action does need — a file in the user's folder is
 * about to carry a different name, so the file list and its count are shown
 * before the write rather than reported after it.
 */
export function StashBlockedDialog({ open, entry, pop, blocked, onClose }: StashBlockedDialogProps) {
  const { t } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  // Which request is in flight, not merely "something is". 重试 runs the refused
  // verb; 「改名」 first reads blockers (so 重试 must stay quiet while the count the
  // confirmation would quote is unknown) and then runs the rename write. Each
  // action spins on its own button and the other one merely goes dead — a spinner
  // on the wrong button would report an action the user did not press.
  const [busy, setBusy] = useState<false | 'apply' | 'confirm' | 'rename'>(false);
  // One object, not two states: a failure's detail is the engine's `context`
  // (the stranded names of `stash.rename_failed`, the blocker list of
  // `stash.rename_conflict`) and is meaningless without the sentence above it.
  const [error, setError] = useState<{ text: string; detail: string | null } | null>(null);
  // A retry that is refused again shows the *fresh* refusal, not the one this
  // dialog was opened with (the checkout dialog keeps the current plan for the
  // same reason): the tree may have changed between the two requests.
  const [current, setCurrent] = useState<StashApplyBlocked | null>(blocked);
  // What 「改名」 actually moved, kept for the rest of this dialog's life. Not a
  // toast: the new name is the evidence that nothing was deleted, and the user
  // needs it after the dialog's other news has been read — which is also the
  // moment a toast would have dismissed itself.
  const [renamed, setRenamed] = useState<StashRenamedDto[] | null>(null);
  // 「改名」 pressed and found nothing left to move: the tree cleared itself between
  // the refusal and this click, so 重试 is now the whole answer.
  const [cleared, setCleared] = useState(false);
  // 「改名」 pressed while every blocker is out of names: the paths the engine would
  // have renamed to but cannot. A list rather than a flag because these are the exact
  // files the user has to free a name for, and they are not readable from anywhere
  // else on screen — the refusal's list names the files in the way, which is a
  // different (and usually longer) set. It survives a 重试 that is refused again,
  // because pressing 重试 does not free a name; it is cleared when the tree clears,
  // when a rename moves something (the partition is then recomputed by whatever the
  // write reports), and on reopen.
  const [noRoom, setNoRoom] = useState<string[] | null>(null);
  // The verb *did* run after files were moved. The dialog then stops being a
  // refusal and becomes the report of what happened, so it stays open on its own
  // terms: the moved names are the one piece of information the user cannot get
  // anywhere else — no panel lists a file that is no longer at its own path.
  const [done, setDone] = useState<StashToast | null>(null);

  // The engine's request-time label, not the live list position: it is the
  // selector the user pressed, and the refusal is about *that* request. A fresh
  // refusal carries its own label, so it wins over the one this dialog opened with.
  const selector = current?.selector ?? blocked?.selector ?? entry?.selector ?? '';

  useEffect(() => {
    if (!open) return;
    setCurrent(blocked);
    setRenamed(null);
    setCleared(false);
    setNoRoom(null);
    setDone(null);
    setBusy(false);
    setError(null);
  }, [open, blocked, pop]);

  /**
   * Translate an engine-supplied key+params record at render time.
   *
   * One helper because the same record is shown two ways: flashed as a toast when
   * the dialog has nothing else left to say, and printed inline when the dialog
   * stays open to report the renames. Two call sites spelling the plural by hand
   * is how the two wordings drift apart.
   */
  const renderToast = (value: StashToast): string =>
    t(
      value.key,
      value.count === null
        ? { ...value.args, defaultValue: value.key }
        : { count: value.count, ...value.args, defaultValue: value.key },
    );

  const showToast = (value: StashToast) => {
    const text = renderToast(value);
    if (value.count === null) message.success(text);
    else message.warning(text);
  };

  const retry = async () => {
    if (!repoId || !entry || busy) return;
    setBusy('apply');
    setError(null);
    try {
      const result = await runStashApply(repoId, entry, pop);
      if (result.kind === 'applied') {
        // Same copy and same warning level the pane itself uses — a conflicted
        // apply is still a qualified success, and the entry-survival sentence
        // is the producer's, not a second rendering written here.
        showToast(result.toast);
        onClose();
        return;
      }
      // A fresh refusal disproves 「the tree cleared itself」, so that notice goes
      // away rather than sitting above a list of files that are plainly there.
      setCleared(false);
      setCurrent(result.blocked);
      // 「改名」 may have run between the refusal this dialog opened with and this
      // retry, so the report has to stay visible: those files carry new names the
      // user still needs, and the new refusal is about files that appeared since.
      setError({ text: t('stash.blockedStillBlocked'), detail: null });
    } catch (failure) {
      const key = messageKeyOf(failure);
      setError({ text: t(key, { defaultValue: key }), detail: messageDetailOf(failure) });
    } finally {
      setBusy(false);
    }
  };

  /**
   * The 「改名」 write and the retry it was confirmed for (2.10.4 / D123).
   *
   * Reached only from the confirmation, so the count the user agreed to is the
   * count this call re-derives inside the engine — `stash_rename_and_apply` picks
   * the destination names at that instant rather than replaying a plan, which is
   * why nothing here can quote a destination before it exists.
   */
  const renameAndApply = async () => {
    if (!repoId || !entry) return;
    setBusy('rename');
    setError(null);
    try {
      const result = await runStashRenameAndApply(repoId, entry, pop);
      // Reported either way: the moves happened even when the retry was refused
      // again, and a dialog that shows only the new refusal would hide files the
      // user now has under different names.
      setRenamed(result.renamed);
      // A rename that got this far moved at least one file, so the "nothing has a
      // free name" report above is stale — and if this arm refused again, the fresh
      // blockers carry a fresh partition the next 改名 will read.
      setNoRoom(null);
      if (result.kind === 'applied') {
        // Two different endings. When nothing needed moving (someone cleared the
        // tree between the refusal and this click) the write did nothing and the
        // verb is an ordinary success — same ending as 重试, so the same toast and
        // close. When files *were* moved, the moved names are news the user has to
        // be told before this dialog goes away: a toast would dismiss at the exact
        // moment they need to read it, so the dialog stays and reports.
        if (result.renamed.length === 0) {
          showToast(result.toast);
          onClose();
          return;
        }
        setCleared(false);
        setCurrent(null);
        // The key+params record, not a rendered sentence: the line repaints with
        // the live language for as long as this dialog stays open to show the
        // names (the contract keycapture.test.ts pins for every queued string).
        setDone(result.toast);
        return;
      }
      setCleared(false);
      setCurrent(result.blocked);
      setError({ text: t('stash.blockedStillBlocked'), detail: null });
    } catch (failure) {
      const key = messageKeyOf(failure);
      // The detail is the load-bearing half here: `stash.rename_failed` names the
      // files it could not move and `stash.rename_conflict` the blockers that
      // changed under it — paths, so untranslated and not re-derivable here.
      setError({ text: t(key, { defaultValue: key }), detail: messageDetailOf(failure) });
    } finally {
      setBusy(false);
    }
  };

  /**
   * 「改名」 pressed: re-read the blockers, then ask about *those*.
   *
   * The re-read is not redundant with the refusal on screen — the engine's
   * pre-check and this command probe at different instants, and a confirmation
   * that counts files it no longer needs to move is a confirmation of something
   * else (the checkout dialog re-reads its plan for the same reason). A zero
   * count is good news, not an error: someone cleared the tree, so 重试 alone now
   * works and the button that would rename nothing is not offered.
   *
   * The third answer is the one the partition exists for: blockers in the way and
   * not one of them with a free destination name. That is not a confirmation — the
   * user would press 改名 and the engine would refuse, correctly, having touched
   * nothing. So the dialog shows which files are out of names and the one fix that
   * is theirs to make, and leaves 重试 in place for whatever changed meanwhile.
   */
  const askBeforeRenaming = async () => {
    if (!repoId || !entry || busy) return;
    setBusy('confirm');
    setError(null);
    try {
      const blockers = await fetchStashRenameBlockers(repoId, entry);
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
      const copy = stashRenameConfirmCopy(t, blockers, selector);
      modal.confirm({
        ...copy,
        // One block per line: the confirmation carries the lead sentence plus a line
        // for each set this rename excludes, and a single string joined at the
        // producer would have to invent a sentence separator for the other locale.
        content: <div>{copy.lines.map((line) => <div key={line}>{line}</div>)}</div>,
        // Awaited, so the shared busy flag stays 'confirm' for the whole write
        // instead of being released by this function's finally the instant the
        // confirmation hands the work over.
        onOk: () => renameAndApply(),
      });
    } catch (failure) {
      const key = messageKeyOf(failure);
      setError({ text: t(key, { defaultValue: key }), detail: messageDetailOf(failure) });
    } finally {
      setBusy(false);
    }
  };

  const rows = current?.paths ?? [];
  const remaining = current ? blockedOverflow(current) : 0;
  const moves = renamed ?? [];
  // Emphasis follows what can actually succeed, without renaming anything: once a
  // rename has run and the verb was *still* refused, the fresh blockers are
  // exactly what the rename clears, so it takes the primary slot. Swapping the
  // labels instead would put different words under the button the user has
  // already read — the checkout lane keeps its labels fixed for the same reason.
  const moved = moves.length > 0;
  // After a qualified success the two action buttons are gone, not disabled: the
  // entry has been applied (or popped), so a second 重试 would apply it *again* and
  // a 改名 would move files for a refusal that no longer exists. One way out only.
  const buttons = done
    ? [
        <Button key="done" type="primary" onClick={onClose} disabled={busy !== false}>
          {t('stash.done')}
        </Button>,
      ]
    : [
        <Button key="cancel" onClick={onClose} disabled={busy !== false}>
          {t(moved ? 'stash.done' : 'context.cancel')}
        </Button>,
        <Button
          key="rename"
          type={moved ? 'primary' : 'default'}
          onClick={() => void askBeforeRenaming()}
          loading={busy === 'confirm' || busy === 'rename'}
          disabled={busy === 'apply'}
        >
          {t('stash.renameAction')}
        </Button>,
        <Button
          key="retry"
          type={moved ? 'default' : 'primary'}
          onClick={() => void retry()}
          loading={busy === 'apply'}
          disabled={busy === 'confirm' || busy === 'rename'}
        >
          {t('stash.retry')}
        </Button>,
      ];

  return (
    <Modal
      open={open}
      title={t(
        done
          ? pop
            ? 'stash.renamedDonePopTitle'
            : 'stash.renamedDoneTitle'
          : pop
            ? 'stash.blockedPopTitle'
            : 'stash.blockedApplyTitle',
        { selector },
      )}
      onCancel={onClose}
      maskClosable={false}
      width={520}
      destroyOnHidden
      footer={buttons}
    >
      <DialogBody>
        {/* A clean success is not repeated under a title that already says it; the
            conflicted line is, because the title cannot carry the count, the
            surviving entry or the fact that markers now block a commit. */}
        {done && done.count !== null ? (
          <p className="ag-dialog-text">{renderToast(done)}</p>
        ) : null}
        {moved ? (
          <div className="ag-field">
            <div className="ag-field-label">
              {t('stash.renamedLabel', { count: moves.length })}
            </div>
            <div className="ag-stash-blocked-list">
              {moves.map((move) => (
                // Old name first, new name second: the user scans for the file they
                // remember, and the right-hand name is what they type to get it
                // back. Both halves stay selectable — the new name is the only place
                // it is written down, and a path you cannot copy is a path you
                // cannot open.
                <div key={move.from} className="ag-renamed-row">
                  <span className="ag-renamed-path" title={move.from}>
                    {move.from}
                  </span>
                  <span className="ag-renamed-arrow">{t('stash.renamedArrow')}</span>
                  <span className="ag-renamed-path" title={move.to}>
                    {move.to}
                  </span>
                </div>
              ))}
            </div>
            {/* One line for both endings: it states only what the right-hand names
                are, which is true whether the verb then ran or was refused again —
                and naming the suffix is what makes the row legible, because the
                right-hand name is the app's, not a file the user lost. */}
            <p className="ag-dialog-hint">{t('stash.renamedNote')}</p>
          </div>
        ) : null}
        {cleared ? (
          <p className="ag-dialog-text">{t('stash.renameTreeCleared', { selector })}</p>
        ) : null}
        {noRoom ? (
          <div className="ag-field">
            <div className="ag-field-label">
              {t('stash.renameNoRoom', { count: noRoom.length })}
            </div>
            <div className="ag-stash-blocked-list">
              {noRoom.map((path) => (
                // Same row as the refusal's list on purpose: these are the same kind
                // of path, and a different visual for them would invite the question
                // "which list am I looking at?".
                <div key={path} className="ag-stash-blocked-row" title={path}>
                  <span className="ag-stash-blocked-path">{path}</span>
                </div>
              ))}
            </div>
            <p className="ag-dialog-hint">{t('stash.renameNoRoomNote')}</p>
          </div>
        ) : null}
        {rows.length > 0 ? (
          <div className="ag-field">
            <div className="ag-field-label">
              {t('stash.blockedPaths', { count: current?.pathCount ?? 0 })}
            </div>
            <div className="ag-stash-blocked-list">
              {rows.map((path) => (
                // The engine sends bare paths — no per-path reason — because
                // for this refusal there is only one: the file is untracked
                // work the entry does not contain.
                <div key={path} className="ag-stash-blocked-row" title={path}>
                  <span className="ag-stash-blocked-path">{path}</span>
                </div>
              ))}
            </div>
            {remaining > 0 ? (
              <div className="ag-stash-blocked-more">
                {t('stash.blockedMorePaths', { count: remaining })}
              </div>
            ) : null}
          </div>
        ) : null}
        {/* The "go fix it yourself" line belongs to a refusal. Under the report it
            would instruct the user to rename files that were just renamed. */}
        {done ? null : <p className="ag-dialog-hint">{t('stash.blockedHint')}</p>}
        <DialogError text={error?.text ?? null} detail={error?.detail ?? null} />
      </DialogBody>
    </Modal>
  );
}
