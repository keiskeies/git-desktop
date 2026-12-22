import { useEffect, useState } from 'react';
import { Modal } from 'antd';
import { useTranslation } from 'react-i18next';
import { api } from '../../api/commands';
import type { HostKeyProbeDto, OfferedKeyDto } from '../../api/types';
import { useUiStore } from '../../store/uiStore';
import {
  acceptPlanOf,
  canAccept,
  displayStateOf,
  primaryOfferedKey,
  takeHostKeyRetry,
  type AcceptTarget,
} from '../../lib/hostkeyFlow';
import { messageKeyOf } from '../../lib/repoOps';
import { DialogBody, DialogError, Field } from '../common/DialogForm';

/**
 * SSH host-key fingerprint dialog (DESIGN.md 2.10.4 / 2.11, error table row
 * "SSH host key"). The engine refuses every SSH operation that would prompt
 * interactively (`StrictHostKeyChecking` has no TTY to ask in), answers with
 * `Recovery::ReviewHostKey`, and this dialog is the surface that turns the
 * refusal into a decision.
 *
 * The exported component owns the two engine calls the decision needs
 * (`probeHostKey` on open, `recordHostKey` on accept, DESIGN.md 2.11) and keeps
 * every judgement in `lib/hostkeyFlow`; the presentational core below takes
 * them as props. The probe runs on open and its failure is shown *in the
 * dialog* (never a toast): a user who cannot see why no fingerprint appeared
 * cannot tell a dead host from an intercepted one. Accepting records exactly
 * the one offered line and then re-runs the operation that was refused —
 * known_hosts is not repository state, so there is no snapshot, no refresh,
 * and no fake undo (reversal stays the manual `ssh-keygen -R`, 2.11).
 *
 * No default-accept affordance, measured against the installed antd 5.22:
 * the declarative `Modal` focuses its container sentinel, never a button
 * (rc-dialog Panel.js; only `Modal.confirm` focuses OK by default, and this
 * is not a confirm — `autoFocusButton` does not even exist on `Modal`, the
 * TS gate says so). `DialogBody` additionally gets no `onSubmit`, so Enter
 * does not confirm here (unlike the other sync dialogs, where Enter accepts
 * a routine action — accepting a host identity is not routine). Accepting
 * *everything* the host offers is never implied.
 */

export interface HostKeyDialogProps {
  open: boolean;
  /**
   * Which door asked for this review: `{ repoId }` for a repository-scoped
   * failure, `{ url }` for a repo-less clone refusal. `acceptPlanOf` derives both
   * the probe command and the record command from it. `null` (or an object with
   * neither field) means the caller cannot own this failure — the dialog shows its
   * load state and no probe runs, which is the same shape as a repository id for a
   * since-closed repository (a race, not a bug), so there is one code path here.
   */
  target: AcceptTarget | null;
  /**
   * The remote the failure named, when it named one; `null` lets the engine use
   * its default. Ignored on the URL door, where the URL in `target` *is* the
   * remote and there is no name to resolve.
   */
  remote: string | null;
  /**
   * The address to name in the body when the probe itself named no remote — the
   * URL door, where `probe.remote` is `null` by contract (the DTO's field is a
   * remote *name*, and a repo-less clone has none). DESIGN.md 2.10.4 requires the
   * dialog to name host *and* exact remote, so the door that has only an address
   * supplies it here. Ignored whenever the probe carries a remote of its own.
   */
  address?: string | null;
  onClose: () => void;
}

/**
 * Runs one probe per dialog request. `remote` is excluded from the effect
 * dependencies on purpose: it is fixed for the lifetime of one `uiStore`
 * request (the LoginDialog precedent), and re-probing would re-run the
 * `ssh-keyscan` network call for a value that cannot change underneath.
 *
 * The door decides the command: `probeHostKey` resolves a remote *name* inside a
 * repository, `probeHostKeyUrl` takes the address a repo-less clone was refused
 * at. Both answer the same `HostKeyProbeDto`, so everything below the probe is
 * door-blind.
 */
export function HostKeyDialog({ open, target, remote, address, onClose }: HostKeyDialogProps) {
  const { t } = useTranslation();
  const [probe, setProbe] = useState<HostKeyProbeDto | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // The one identifier the effect probes with, stringified so a fresh object
  // literal from a re-render cannot re-fire the network call. `acceptPlanOf`
  // reads the same struct, so probe and accept cannot disagree about the door.
  const probeKey = target?.repoId
    ? `repo:${target.repoId}`
    : target?.url
      ? `url:${target.url}`
      : null;

  useEffect(() => {
    if (!open) return;
    setProbe(null);
    setError(null);
    setBusy(false);
    if (probeKey === null) return;
    const request = target?.repoId
      ? api.dispatch({ type: 'probeHostKey', repoId: target.repoId, remote: remote ?? null })
      : api.dispatch({ type: 'probeHostKeyUrl', url: target?.url ?? '' });
    void request
      .then(setProbe)
      .catch((failure: unknown) =>
        setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) })),
      );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, probeKey]);

  const accept = async () => {
    // One in-flight accept (decision 5): `busy` gates the button *and* this
    // closure, because a double click would otherwise append two known_hosts
    // lines — `recordHostKey` is idempotent per pattern, but the race is a
    // write the user never confirmed twice.
    const plan = acceptPlanOf(probe, target);
    if (!plan || busy) return;
    setBusy(true);
    setError(null);
    try {
      if (plan.door === 'repo') {
        await api.dispatch({ type: 'recordHostKey', repoId: plan.target, line: plan.line });
      } else {
        await api.dispatch({ type: 'recordHostKeyUrl', line: plan.line });
      }
      // The retry the failure dialog handed over with this request (see
      // `stashHostKeyRetry`); absent for a dialog opened without one, and the
      // accept still stands — the key *was* recorded.
      const retry = takeHostKeyRetry();
      if (retry) await retry();
      // A retry that failed throws into the panel below and keeps the dialog
      // open on the new verdict (the `repairThenRetry` contract). A retry that
      // opened a dialog of its own has replaced the single `uiStore` slot;
      // clearing it here would dismiss the dialog that just took over. On the URL
      // door this dialog is not in that slot at all — the Clone dialog renders it
      // locally so its URL and destination fields survive the detour — so the
      // slot says nothing here, and an accept whose retry did not throw is exactly
      // the case where closing is right.
      if (plan.door === 'url' || useUiStore.getState().dialog?.kind === 'hostKey') onClose();
    } catch (failure) {
      setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
    } finally {
      setBusy(false);
    }
  };

  const dismiss = () => {
    // A retry stashed but never taken must not outlive this request.
    takeHostKeyRetry();
    onClose();
  };

  return (
    <HostKeyDialogView
      open={open}
      probe={probe}
      error={error}
      busy={busy}
      address={address ?? null}
      onAccept={() => void accept()}
      onCancel={dismiss}
    />
  );
}

export interface HostKeyDialogViewProps {
  open: boolean;
  /** `null` while the probe is still in flight. */
  probe: HostKeyProbeDto | null;
  /** Localised probe/record failure line, if any. */
  error: string | null;
  /** True while the accept write is running. */
  busy: boolean;
  /**
   * The address to name when the probe named no remote (the URL door — see
   * `HostKeyDialogProps.address`). `null` on the repository door.
   */
  address?: string | null;
  /** Records exactly this one line; the engine validates it again. */
  onAccept: (line: string) => void;
  onCancel: () => void;
}

/** Everything the dialog shows; every judgement it renders lives in `lib/hostkeyFlow`. */
export function HostKeyDialogView({ open, probe, error, busy, address, onAccept, onCancel }: HostKeyDialogViewProps) {
  const { t } = useTranslation();
  const display = displayStateOf(probe);
  const changed = display === 'changed';
  // The dialog names the *primary* offered key (engine-sorted by the server's
  // own algorithm preference), the one key whose fingerprint the user is
  // confirming — matching the measured OpenSSH shape where acceptance records
  // exactly the single verified line (probe S5: one line plus `\n`).
  const primary = primaryOfferedKey(probe);
  const accept = () => {
    if (primary) onAccept(primary.knownHostsLine);
  };
  return (
    <Modal
      open={open}
      title={
        changed
          ? t('hostkey.titleChanged')
          : display === 'already_recorded'
            ? t('hostkey.titleRecorded')
            : t('hostkey.titleFirst')
      }
      onCancel={onCancel}
      onOk={accept}
      okText={t('hostkey.accept')}
      cancelText={t('context.cancel')}
      confirmLoading={busy}
      okButtonProps={{ danger: changed, disabled: probe !== null && !canAccept(probe) }}
      width={480}
      destroyOnHidden
      className="ag-sync-dialog"
    >
      <DialogBody>
        {!probe ? (
          <p className="ag-dialog-text">{t('common.loading')}</p>
        ) : (
          <>
            {changed ? (
              <div className="ag-form-error" role="alert">
                {t('hostkey.changedWarning', { target: probe.target })}
                <div className="ag-form-error-detail">{t('hostkey.changedAdvice')}</div>
              </div>
            ) : display === 'already_recorded' ? (
              <p className="ag-dialog-text">{t('hostkey.alreadyRecorded', { target: probe.target })}</p>
            ) : (
              <p className="ag-dialog-text">{t('hostkey.firstIntro', { target: probe.target })}</p>
            )}

            <Field label={t('hostkey.hostLabel')} hint={probe.possiblyAlias ? t('hostkey.aliasNote') : undefined}>
              <code>{probe.pattern}</code>
            </Field>

            {/* DESIGN.md 2.10.4: the dialog names host *and* the exact remote,
                so the user can see which repository asked for this identity. On
                the URL door there is no remote name, and the honest equivalent is
                the address the clone was refused at — the `label` the engine
                probes with is `null` there precisely because no name exists. */}
            {probe.remote || address ? (
              <Field label={t('hostkey.remoteLabel')}>
                <code>{probe.remote ?? address}</code>
              </Field>
            ) : null}

            {changed && probe.recordedConflicts.length > 0 ? (
              <Field label={t('hostkey.recordedTitle')}>
                {probe.recordedConflicts.map((entry) => (
                  <KeyBlock key={entry.knownHostsLine} entry={entry} />
                ))}
              </Field>
            ) : null}

            {primary ? (
              <Field label={t('hostkey.offeredTitle')}>
                <KeyBlock entry={primary} />
              </Field>
            ) : (
              <p className="ag-dialog-text">{t('hostkey.noKeys')}</p>
            )}

            {/* One sentence, both states: the fingerprint is only meaningful
                if checked somewhere the attacker does not control. */}
            <p className="ag-dialog-text">{t('hostkey.verifyHint')}</p>
          </>
        )}
        <DialogError text={error} />
      </DialogBody>
    </Modal>
  );
}

function KeyBlock({ entry }: { entry: OfferedKeyDto }) {
  const { t } = useTranslation();
  return (
    <div className="ag-field">
      <div className="ag-field-label">
        {t('hostkey.typeLabel')}: {entry.keyType} · {t('hostkey.bitsLabel')}: {entry.bits}
      </div>
      <div className="ag-field-hint" style={{ overflowWrap: 'anywhere' }}>
        <code>{entry.sha256}</code>
      </div>
      <div className="ag-field-hint" style={{ overflowWrap: 'anywhere' }}>
        <code>{entry.md5}</code>
      </div>
    </div>
  );
}
