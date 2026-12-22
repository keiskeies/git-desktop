import { useEffect, useMemo, useState } from 'react';
import { App as AntApp, Button, Modal } from 'antd';
import { useTranslation } from 'react-i18next';
import type { TFunction } from 'i18next';
import type { ApiError, ConfigRepairResult, ConfigScope, FetchResultDto, FsckResult } from '../../api/types';
import { failureRequestId } from '../../api/commands';
import { useSettingsStore } from '../../store/settingsStore';
import { descriptorFor, recloneOfferFor, type FailureContext, rerun, type RecoveryResult } from '../../lib/recoveryOps';
import { fetchIsComplete, fetchReportLines } from '../../lib/fetchOps';
import { copyTextSafe } from '../../lib/format';
import { messageKeyOf } from '../../lib/repoOps';
import { DialogBody } from '../common/DialogForm';
import '../../styles/failure.css';

export interface FailureDialogProps {
  error: ApiError;
  /** The facts the recovery lanes were opened with; see {@link FailureContext}. */
  context?: FailureContext;
  /**
   * The 「诊断编号」 of DESIGN.md 4.12.4 — the request id this UI minted for the
   * failed call and the shell logged as `request_id=`. The engine never echoes the
   * id back (see `uiStore`'s failure variant), so the caller is its only source and
   * this prop seeds the dialog's own state; after a recovery retry the state holds
   * the retry's id instead (see `current`). Absent for failures that never crossed
   * the instrumented funnel, and then the line is simply not rendered — an empty
   * 诊断编号 would teach the user the field is noise.
   */
  requestId?: string;
  onClose: () => void;
}

/**
 * The failure dialog (DESIGN.md 2.10.4 「人话标题 + 原因 + 可执行动作 + 显示详情」).
 *
 * Four zones, in the order a person reads them:
 * - **title** — what they were doing (the caller's own wording) or the generic line;
 * - **reason** — the engine's localized sentence, never git's raw stderr;
 * - **action** — the one thing the engine says can fix it, as a button when this
 *   interface can actually perform it, as an instruction when it cannot;
 * - **details** — collapsed, expandable, selectable, copyable.
 *
 * A fifth zone appears *between* action and details once a click has produced
 * something worth reading: the config write that did not help, or an integrity
 * verdict. It is separate from 详情 on purpose — that block is the *original*
 * failure's raw text, and a fresh scan report labelled as if it were part of the
 * old error would be a lie about where the text came from.
 *
 * Deliberately no `open` prop: `uiStore.dialog` is a single slot, so "mounted" and
 * "open" are the same fact here, and a second boolean would be a second source of
 * truth that can disagree with the slot.
 */
export function FailureDialog({ error, context, requestId, onClose }: FailureDialogProps) {
  const { t } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const confirmDangerous = useSettingsStore((state) => state.settings.behavior.confirmDangerousActions);

  // A recovery attempt can fail with a *new* verdict (pull, then rejected again).
  // The dialog swaps onto it in place rather than closing: the second verdict is
  // the one the user needs, and a toast after a modal they just dismissed is where
  // error information goes to be missed. Local state, following the
  // CheckoutBlockedDialog precedent of re-rendering with the engine's freshest list.
  // The id belongs to the *answer on screen*, not to the slot, so it travels inside
  // this state rather than being read straight through from the prop: a separate
  // `useState` would be a second source of truth that can disagree with the error it
  // is supposed to describe. A recovery retry mints a new id and writes a new log
  // line, so rendering the prop after that would quote the id of the attempt that led
  // here — the one case where this field is worse than useless, because support greps
  // a real id, finds a real record, and it is the wrong one. `undefined` on a swap
  // means "this answer has no id", never "keep the old one".
  const [current, setCurrent] = useState<{ error: ApiError; context: FailureContext; requestId?: string }>({
    error,
    context: context ?? {},
    requestId,
  });
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [copied, setCopied] = useState<'idle' | 'copied' | 'failed'>('idle');
  // The 诊断编号's own copy feedback, deliberately separate from `copied`: `copied`
  // is reset by `toggleDetails` and speaks about the raw text, while the id can be
  // copied the instant the details open — folding the two together would erase the
  // "copied" tick on the id whenever the user toggles the disclosure.
  const [idCopied, setIdCopied] = useState<'idle' | 'copied' | 'failed'>('idle');
  const [busy, setBusy] = useState(false);
  // The scan verdict and the config write that did not help, both produced by a
  // click inside this dialog rather than by the failure itself. Cleared whenever the
  // slot moves to another failure (the effect below) because a verdict about the
  // previous repository would be the most misleading kind of stale state.
  const [scan, setScan] = useState<FsckResult | null>(null);
  const [download, setDownload] = useState<FetchResultDto | null>(null);
  const [repair, setRepair] = useState<ConfigRepairResult | null>(null);
  const [reportOpen, setReportOpen] = useState(false);
  // The escape hatch beside the primary verb (DESIGN.md 2.10.4's 「本次不签名」). Its own
  // flag rather than a shared `busy`, because both buttons are on screen at once: one
  // flag would grey out 打开签名设置 for the whole duration of a commit, which is exactly
  // when the user might change their mind and fix signing instead. Deliberately *not*
  // cleared when the slot is re-pointed at another failure: a commit this button issued
  // is still in flight whichever verdict is now on screen, and a spinner that lies about
  // that is how a second click becomes a second commit.
  const [secondaryBusy, setSecondaryBusy] = useState(false);

  // The single dialog slot can be re-pointed at another failure while this is
  // mounted (a second operation fails behind the open dialog). Follow it, because
  // showing the first failure after the slot moved on would be a lie — including its
  // id, which is why `requestId` is a dependency: the slot carries one per failure,
  // and a re-point that kept the previous id would pair two unrelated records. The
  // details disclosure deliberately survives: someone reading a stack trace does not
  // want it folded away under their cursor.
  useEffect(() => {
    setCurrent({ error, context: context ?? {}, requestId });
    setBusy(false);
    setCopied('idle');
    setIdCopied('idle');
    setScan(null);
    setDownload(null);
    setRepair(null);
  }, [error, context, requestId]);

  const descriptor = useMemo(
    () => descriptorFor(current.error, current.context),
    [current.error, current.context],
  );

  const detail = current.error.context ?? '';
  // The engine already scrubbed credentials out of `context` before it crossed the
  // boundary, so this displays it verbatim. Nothing here re-derives git's output:
  // a second path from stderr to screen is a second place to forget the scrubbing.
  const reason = translate(current.error.messageKey, t);
  const actionLabel = descriptor ? translate(descriptor.actionKey, t) : '';

  const finish = (result: RecoveryResult) => {
    switch (result.kind) {
      case 'done':
        onClose();
        return;
      case 'handoff':
        // The slot now holds the surface that took over, so this component is
        // already unmounting (DialogHost mounts it only for `kind === 'failure'`).
        // Explicitly *not* onClose(): that would clear the other dialog's slot.
        return;
      case 'notice':
        message.info(translateWith(result.messageKey, result.params, t));
        onClose();
        return;
      case 'success':
        // The recovery finished the job, so the caller's own success sentence is
        // owed to the user — the dialog replaced the code path that normally
        // prints it. Kept separate from `notice` because a green check and a blue
        // info say different things about what just happened.
        message.success(translateWith(result.messageKey, result.params, t));
        onClose();
        return;
      case 'failed':
        setCurrent({ error: result.error, context: result.context, requestId: result.requestId });
        setBusy(false);
        // A repair-then-retry that still fails has to keep saying the repair
        // happened; a plain lane failure (the pull was rejected again) must not
        // inherit an older verdict, so each swap takes exactly what produced it.
        setRepair(result.repair ?? null);
        setScan(null);
        setDownload(null);
        return;
      case 'scan':
        setScan(result.scan);
        setRepair(null);
        setDownload(null);
        setReportOpen(result.scan.report.trim().length > 0);
        setBusy(false);
        return;
      case 'fetch':
        // The download's own answer stays on screen *with* the failure it was meant
        // to fix: the user has to be able to compare 「历史已完整」 against the push
        // refusal they are still looking at. Closing on a toast would hide the one
        // fact that decides whether to retry.
        setDownload(result.fetch);
        setScan(null);
        setRepair(null);
        setBusy(false);
        return;
    }
  };

  // What the footer offers once a history download has produced an answer, which is
  // the one recovery whose click does not end the dialog. Two mutually exclusive
  // shapes, never both:
  // * the download is still incomplete (stopped, or the remote refused) — the
  //   repository is still shallow, so the push would be refused for the very reason
  //   already on screen. The only honest primary is the download again;
  // * the download completed — the button that made it is now the wrong button,
  //   because git refuses a second `--unshallow` on a complete repository outright.
  //   It is replaced by the operation the dialog was opened for, which the engine
  //   deliberately does not chain on the user's behalf.
  const downloadDone = download !== null && fetchIsComplete(download);
  const canRetryOriginal = Boolean(current.context.retry);

  // Belt-and-braces verdict for a recovery lane that threw instead of returning
  // `{ kind: 'failed' }`. A lane bug must surface as a readable failure rather than as
  // a button that silently stops responding. The id comes from the thrower when the
  // thrower is one of our carriers: an unconverted command rejection has a real
  // `request_id=` line behind it, and dropping it here would withhold a number support
  // can act on. `undefined` for every other throw, which hides the line rather than
  // inventing one.
  const laneBug = (failure: unknown): RecoveryResult => ({
    kind: 'failed',
    error: { code: 'E_UNKNOWN', messageKey: messageKeyOf(failure) },
    context: current.context,
    requestId: failureRequestId(failure),
  });

  const retryOriginal = async () => {
    if (busy) return;
    setBusy(true);
    try {
      finish(await rerun(current.context));
    } catch (failure) {
      finish(laneBug(failure));
    }
  };

  const run = async () => {
    const perform = descriptor?.run;
    if (!perform || busy) return;
    setBusy(true);
    try {
      finish(await perform());
    } catch (failure) {
      finish(laneBug(failure));
    }
  };

  const runSecondary = async () => {
    const perform = descriptor?.secondary?.run;
    if (!perform || busy || secondaryBusy) return;
    setSecondaryBusy(true);
    try {
      finish(await perform());
    } catch (failure) {
      finish(laneBug(failure));
    } finally {
      setSecondaryBusy(false);
    }
  };

  const askBeforeRunning = () => {
    if (!descriptor?.destructive || !confirmDangerous) {
      void run();
      return;
    }
    // The engine marks the arm destructive (`Recovery::is_destructive`), and 2.12.5
    // asks the same of every irreversible row action: name the loss, then confirm.
    modal.confirm({
      title: actionLabel,
      content: t('failure.destructiveConfirm'),
      okText: actionLabel,
      cancelText: t('context.cancel'),
      okButtonProps: { danger: true },
      onOk: () => run(),
    });
  };

  const toggleDetails = () => {
    setDetailsOpen((open) => !open);
    setCopied('idle');
  };

  const copyDetails = async () => {
    setCopied((await copyTextSafe(detail)) ? 'copied' : 'failed');
  };

  const copyDiagnosticId = async () => {
    // The id guard is the button's own precondition, not a duplicate of the render
    // condition, so the helper stays safe if a future caller wires it elsewhere. It
    // reads the state and not the prop because that is what is on screen: after a retry
    // the two differ, and copying the prop would put a different number on the clipboard
    // than the one the user is reading.
    if (!current.requestId) return;
    setIdCopied((await copyTextSafe(current.requestId)) ? 'copied' : 'failed');
  };

  const footer = [
    <Button key="close" onClick={onClose} disabled={busy || secondaryBusy}>
      {t('failure.close')}
    </Button>,
  ];
  if (descriptor?.secondary && !downloadDone) {
    // Pushed before the primary so the primary stays on the right edge, where every
    // other dialog in the app puts it. An escape hatch is not a destructive action —
    // the commit it re-issues is the one already on screen, minus the signature — so it
    // gets no `danger` and no `confirmDangerousActions` gate: this dialog *is* the
    // confirmation (DESIGN.md's 「对话框本身即最终确认」 precedent), and gating an
    // irreversible-looking-but-ordinary commit behind the destructive setting would
    // train the user to click through confirmations.
    footer.push(
      <Button
        key="secondary"
        loading={secondaryBusy}
        disabled={busy}
        onClick={() => void runSecondary()}
      >
        {translate(descriptor.secondary.actionKey, t)}
      </Button>,
    );
  }
  if (descriptor?.run && !downloadDone) {
    // Once the history download has completed, the button that produced it is the
    // wrong primary: git refuses a second `--unshallow` on a complete repository
    // outright, so re-offering it would only earn a 「已经是完整历史」 line. The panel
    // above says what arrived; the primary becomes the operation the dialog was
    // opened for, which the engine deliberately declines to chain on the user's behalf.
    footer.push(
      <Button
        key="action"
        type="primary"
        danger={descriptor.destructive}
        loading={busy}
        disabled={secondaryBusy}
        onClick={askBeforeRunning}
      >
        {actionLabel}
      </Button>,
    );
  }
  if (downloadDone && canRetryOriginal) {
    footer.push(
      <Button
        key="retry-original"
        type="primary"
        loading={busy}
        disabled={secondaryBusy}
        onClick={() => void retryOriginal()}
      >
        {current.context.operation
          ? t('failure.retryOriginalNamed', { operation: translate(current.context.operation, t) })
          : t('failure.retryOriginal')}
      </Button>,
    );
  }

  return (
    <Modal
      open
      title={
        current.context.operation
          ? t('failure.titleNamed', { operation: translate(current.context.operation, t) })
          : t('failure.title')
      }
      onCancel={busy || secondaryBusy ? undefined : onClose}
      maskClosable={false}
      width={560}
      footer={footer}
      className="ag-failure-modal"
    >
      <DialogBody>
        <p className="ag-failure-reason">{reason}</p>

        {descriptor?.run ? (
          // The guidance line describes what the *click* will do, so it stops being
          // true the moment the download has answered; the panel below replaced it.
          descriptor.guidanceKey && !downloadDone ? (
            <p className="ag-dialog-hint">{translate(descriptor.guidanceKey, t)}</p>
          ) : null
        ) : descriptor?.stepsKey ? (
          // Actionable, but not by this build: the engine's label heads the
          // instruction so the user sees the intended action even where the button
          // would be, then the exact command below it.
          <>
            <div className="ag-failure-fix-label">{actionLabel}</div>
            {descriptor.guidanceKey ? <p className="ag-dialog-hint">{translate(descriptor.guidanceKey, t)}</p> : null}
            <p className="ag-failure-steps">{translateWith(descriptor.stepsKey, descriptor.stepsParams, t)}</p>
          </>
        ) : (
          <p className="ag-dialog-hint">{t('failure.noActionHint')}</p>
        )}

        {repair ? <RepairOutcome repair={repair} /> : null}
        {scan ? (
          <ScanOutcome
            scan={scan}
            open={reportOpen}
            onToggle={setReportOpen}
            reclone={scan.damaged ? recloneOfferFor(current.context) : null}
          />
        ) : null}
        {download ? <DownloadOutcome result={download} /> : null}

        <div className="ag-failure-details">
          <Button type="link" size="small" className="ag-failure-details-toggle" onClick={toggleDetails}>
            {detailsOpen ? t('failure.detailsHide') : t('failure.details')}
          </Button>
          {detailsOpen ? (
            <div className="ag-failure-details-body">
              {current.requestId ? (
                // 诊断编号 first: support asks for exactly this line, and burying it
                // under a wall of stderr is how the one grep-able fact gets missed.
                // Own row above the raw text because the text is git's (scrubbed)
                // output and this is the app's own tracking number — mixing them in
                // one copyable blob would make a copied id carry stderr with it.
                <div className="ag-failure-details-actions">
                  <span className="ag-failure-details-state">{t('failure.diagnosticId')}</span>
                  <span className="ag-failure-details-state">{current.requestId}</span>
                  <Button type="link" size="small" onClick={() => void copyDiagnosticId()}>
                    {t('failure.diagnosticIdCopy')}
                  </Button>
                  {idCopied === 'copied' ? (
                    <span className="ag-failure-details-state" role="status">
                      {t('failure.diagnosticIdCopied')}
                    </span>
                  ) : null}
                  {idCopied === 'failed' ? (
                    <span className="ag-failure-details-state ag-failure-details-state-warn" role="status">
                      {t('failure.diagnosticIdNotCopied')}
                    </span>
                  ) : null}
                </div>
              ) : null}
              <pre className="ag-failure-details-text">{detail || t('failure.detailsEmpty')}</pre>
              {detail ? (
                <div className="ag-failure-details-actions">
                  <Button type="link" size="small" onClick={() => void copyDetails()}>
                    {t('failure.detailsCopy')}
                  </Button>
                  {copied === 'copied' ? (
                    <span className="ag-failure-details-state" role="status">
                      {t('failure.detailsCopied')}
                    </span>
                  ) : null}
                  {copied === 'failed' ? (
                    <span
                      className="ag-failure-details-state ag-failure-details-state-warn"
                      role="status"
                    >
                      {t('failure.detailsNotCopied')}
                    </span>
                  ) : null}
                </div>
              ) : null}
            </div>
          ) : null}
        </div>
      </DialogBody>
    </Modal>
  );
}

/**
 * The config write this dialog performed, restated after the retry failed.
 *
 * Two lines because they answer two different questions. The engine's
 * `recovery.applied.*` sentence says *what git now does*; the value line says *where
 * it was written*, which is the part a user cannot infer and the part with a blast
 * radius: a repository value affects one folder, a global value affects every
 * repository on the machine and is worth seeing in words. `alreadyEffective` gets
 * its own line because claiming 「已启用」 for a setting that was already on teaches
 * people not to trust the panel.
 */
function RepairOutcome({ repair }: { repair: ConfigRepairResult }) {
  const { t } = useTranslation();
  return (
    <div className="ag-failure-outcome">
      <p className="ag-failure-reason">{translate(repair.messageKey, t)}</p>
      <p className="ag-failure-steps">
        {t('failure.repairValue', { setting: repair.setting, value: repair.value })}
        {'\n'}
        {t(scopeKeyOf(repair.scope))}
      </p>
      {repair.alreadyEffective ? <p className="ag-dialog-hint">{t('failure.repairAlreadyEffective')}</p> : null}
    </div>
  );
}

/**
 * The verdict of one integrity scan, plus its report.
 *
 * The headline is the engine's own `recovery.fsck.*` sentence — the classification
 * lives in `domain/repair.rs`, and a UI paraphrase of "damaged" versus "unreachable
 * objects are normal" is exactly the nuance a paraphrase loses. The report is a
 * disclosure with its own copy action rather than the dialog's 详情 block, because
 * that block holds the *original* failure's text: mixing a fresh scan into it would
 * mislabel where the lines came from.
 *
 * `damaged` is read rather than inferred from the key so styling follows the engine's
 * boolean, and the second exit appears only then: for every other answer the scan is
 * finished information and there is nothing to hand off.
 *
 * `reclone` is the second half of the engine's 「运行 fsck · 重新克隆」 pair — supplied
 * by the parent only for a damaged verdict and only when there is a repository to
 * clone *away from*. It is a button rather than the plain-text pointer this panel
 * used to print, because the lane can now perform the handoff itself: resolve the
 * remote by name, open the clone dialog prefilled, touch zero bytes of the damaged
 * folder (the three reasons live on `startReclone` and `Recovery::CloneFromOrigin`).
 * The text line stays beside it because the button only makes the *copy*; moving
 * uncommitted work from the old folder is still manual and the user must hear that
 * before, not after, they click.
 */
function ScanOutcome({
  scan,
  open,
  onToggle,
  reclone,
}: {
  scan: FsckResult;
  open: boolean;
  onToggle: (open: boolean) => void;
  reclone: { actionKey: string; run: () => Promise<RecoveryResult> } | null;
}) {
  const { t } = useTranslation();
  const [copied, setCopied] = useState<'idle' | 'copied' | 'failed'>('idle');
  // The follow-up runs an async remotes read before the clone dialog opens, so it
  // gets its own busy flag rather than borrowing the parent's `busy`: this click
  // does not go through the parent's `run`, and a press that renders no feedback
  // reads as a dead button on a slow disk. A second press while one is in flight
  // would open nothing new (the store slot is a single one) but would still race
  // two remotes reads for the notice slot, so it is refused outright.
  const [recloneBusy, setRecloneBusy] = useState(false);
  const report = scan.report;
  const runReclone = async () => {
    const offer = reclone;
    if (!offer || recloneBusy) return;
    setRecloneBusy(true);
    try {
      // A handoff never throws (`startReclone` swallows the remotes failure by
      // design), and the dialog must not close afterwards either way: the slot now
      // holds the clone dialog, and clearing it here would dismiss that one. If the
      // promise ever rejects anyway, the button simply re-enables — re-clone is
      // idempotent and the scan verdict stays on screen.
      await offer.run();
    } finally {
      setRecloneBusy(false);
    }
  };
  return (
    <div className="ag-failure-outcome">
      <div className={scan.damaged ? 'ag-failure-fix-label ag-failure-fix-label-warn' : 'ag-failure-fix-label'}>
        {t('failure.scanTitle')}
      </div>
      <p className="ag-failure-reason">{translate(scan.messageKey, t)}</p>
      {scan.partialClone ? <p className="ag-dialog-hint">{t('failure.scanPartialClone')}</p> : null}
      {scan.damaged ? <p className="ag-dialog-hint">{t(reclone ? 'failure.scanDamagedCanReclone' : 'failure.scanDamagedHint')}</p> : null}
      {reclone ? (
        // Spacing via a token inline style rather than a new class: the stylesheet
        // for this dialog is not in this lane's file list, and `var(--ag-space-2)`
        // keeps the rule token-resolved like every class in that file — the same
        // shape GitConsoleDialog uses for one-off spacing.
        <div style={{ marginTop: 'var(--ag-space-2)' }}>
          <Button size="small" loading={recloneBusy} onClick={() => void runReclone()}>
            {translate(reclone.actionKey, t)}
          </Button>
        </div>
      ) : null}
      {report.trim().length > 0 ? (
        <div className="ag-failure-details">
          <Button type="link" size="small" className="ag-failure-details-toggle" onClick={() => onToggle(!open)}>
            {open ? t('failure.scanReportHide') : t('failure.scanReport')}
          </Button>
          {open ? (
            <div className="ag-failure-details-body">
              <pre className="ag-failure-details-text">{report}</pre>
              <div className="ag-failure-details-actions">
                <Button
                  type="link"
                  size="small"
                  onClick={async () => setCopied((await copyTextSafe(report)) ? 'copied' : 'failed')}
                >
                  {t('failure.detailsCopy')}
                </Button>
                {copied === 'copied' ? (
                  <span className="ag-failure-details-state">{t('failure.scanReportCopied')}</span>
                ) : null}
                {copied === 'failed' ? (
                  <span className="ag-failure-details-state ag-failure-details-state-warn">
                    {t('failure.detailsNotCopied')}
                  </span>
                ) : null}
              </div>
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

/**
 * What one history download actually fetched, restated inside the failure that
 * caused it.
 *
 * The headline is the engine's `fetch.*` sentence, reached through the same helper the
 * toast path uses: a completed download, a stopped one and a refused remote say three
 * different things, and only the engine knows which happened — a UI that inferred
 * "the download finished, so the repository is complete" would call a fetch stopped
 * mid-transfer by pressing Stop a complete history, which is the one claim that makes
 * the next push refusal incomprehensible.
 *
 * Deliberately no verdict of its own about the failed push. A complete history removes
 * the shallow cause and nothing else; whether the push now succeeds is what the retry
 * button answers, not this panel.
 */
function DownloadOutcome({ result }: { result: FetchResultDto }) {
  const { t } = useTranslation();
  const { headline, details } = fetchReportLines(result, t);
  return (
    <div className="ag-failure-outcome">
      <div className={fetchIsComplete(result) ? 'ag-failure-fix-label' : 'ag-failure-fix-label ag-failure-fix-label-warn'}>
        {t('failure.downloadTitle')}
      </div>
      <p className="ag-failure-reason">{headline}</p>
      {details.map((line, index) => (
        <p key={index} className="ag-failure-steps">
          {line}
        </p>
      ))}
      <p className="ag-dialog-hint">
        {fetchIsComplete(result) ? t('failure.downloadCompleteHint') : t('failure.downloadIncompleteHint')}
      </p>
    </div>
  );
}

/**
 * The wording for one config scope, keyed off the engine's own two-value enum.
 *
 * A map rather than `t(\`failure.scope.${scope}\`)` so a third scope added in Rust —
 * e.g. a worktree-local write — makes this stop compiling instead of rendering a raw
 * key in a security-relevant sentence.
 */
function scopeKeyOf(scope: ConfigScope): string {
  return scope === 'global_append' ? 'failure.scope.global' : 'failure.scope.repository';
}

/**
 * Translates one dotted key with the app's convention: the key is its own fallback.
 *
 * Every other call site does this (`t(key, { defaultValue: key })`) because
 * i18next otherwise renders nothing for a missing entry — which is *worse* than a
 * raw key, since a raw key at least names the missing namespace in a screenshot.
 * The engine's `recovery.*` labels go through here too, from the merged catalog in
 * ui/src/i18n/index.ts, so a label the engine added without copy shows as
 * `recovery.<new_arm>` rather than as an empty button.
 */
function translate(key: string, t: TFunction): string {
  return t(key, { defaultValue: key });
}

/** {@link translate} with interpolation values (a setting name, a repository path). */
function translateWith(
  key: string,
  params: Record<string, string | number> | undefined,
  t: TFunction,
): string {
  return t(key, { defaultValue: key, ...params });
}
