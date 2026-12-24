import { useEffect, useRef, useState } from 'react';
import { App as AntApp, Button, Input, InputNumber, Modal } from 'antd';
import { FolderOpenOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { api, isTauri, pickDirectory } from '../../api/commands';
import { useAppStore } from '../../store/appStore';
import { credentialHasNewline } from '../../lib/authOps';
import { CLONE_PROBLEM_NOTICE_SECONDS, cloneReportLines } from '../../lib/cloneOps';
import { cloneHostKeyRefusalWith, stashHostKeyRetry, takeHostKeyRetry } from '../../lib/hostkeyFlow';
import { takeRecloneNotice, type RecloneNotice } from '../../lib/recoveryOps';
import { guardedRepoClose } from '../../lib/editClose';
import { messageKeyOf } from '../../lib/repoOps';
import { HostKeyDialog } from '../sync/HostKeyDialog';
import { DialogBody, DialogError, Field, OptionRow } from '../common/DialogForm';

export interface CloneDialogProps {
  open: boolean;
  /**
   * Pre-fills the remote field. `git-desktop clone <url>` sets it (2.13.4), and the
   * re-clone lane of the failure dialog sets it from the damaged repository's
   * `origin` — or to null when the remote could not be resolved, which is the
   * signal for the 「未能确定远程地址」 line rather than an invitation to guess.
   */
  initialUrl?: string | null;
  onClose: () => void;
}

export function CloneDialog({ open, initialUrl, onClose }: CloneDialogProps) {
  const { t } = useTranslation();
  const { message, notification } = AntApp.useApp();
  const adoptSnapshot = useAppStore((state) => state.adoptSnapshot);

  const [url, setUrl] = useState('');
  const [destination, setDestination] = useState('');
  const [shallow, setShallow] = useState(false);
  const [depth, setDepth] = useState(1);
  // Recursion is off by default: it adds network work and a failure surface the plain clone does
  // not have (an unreachable child is what makes the partial report necessary at all), so the
  // conservative choice is the default and the user opts in.
  const [submodules, setSubmodules] = useState(false);
  const [useCredential, setUseCredential] = useState(false);
  const [username, setUsername] = useState('');
  const [token, setToken] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // The address a host-key refusal sent the fingerprint dialog to, or null when
  // no dialog is open. Local state rather than the `uiStore` slot on purpose:
  // opening the slot would replace `{ kind: 'clone' }` and this dialog with it,
  // discarding the URL, destination and credential fields the user has to keep
  // for the retry. The two dialogs stack, which is what a "confirm this identity,
  // then carry on with what you were doing" flow needs.
  const [hostKeyUrl, setHostKeyUrl] = useState<string | null>(null);
  // Set only when this open session came from the re-clone lane: the damaged
  // folder to name in the notice, and whether the URL field is honestly empty.
  const [reclone, setReclone] = useState<RecloneNotice | null>(null);
  // The explicit opt-in to close the damaged tab once — and only once — the new
  // copy is on disk (the product rule: 「克隆成功后提示关闭原标签」 is an offer,
  // never an action the app takes by itself). Default false, reset with every
  // other field, and acted on in `submit` only after `adoptSnapshot` succeeded.
  const [closeDamagedTab, setCloseDamagedTab] = useState(false);
  // The drained notice beside its session key. The reset effect is keyed on
  // `[open, initialUrl]` and StrictMode runs it twice per commit in dev, so
  // draining inside the effect unconditionally would show the notice on the first
  // pass and retract it on the second. One drain per session, exactly — and the
  // destination default below reads the notice from this ref rather than from
  // the `reclone` state, so a mid-session re-run recomputes the same values
  // instead of seeing a stale closure snapshot of the state.
  const noticeRef = useRef<{ session: string; notice: RecloneNotice | null } | null>(null);
  const hasInitialUrl = Boolean(initialUrl && initialUrl.trim());

  // Keyed on `initialUrl` as well as `open`: a second `git-desktop clone <other-url>`
  // while the dialog is already open is a deliberate new request, and a dialog that
  // kept the previous URL would clone the wrong repository. The notice follows the
  // same rule: a *changed* URL while open is a new request, so the old re-clone
  // notice goes with the old request (drain returns null for a plain open, which
  // also clears a stale notice; a re-render with the same key re-runs the field
  // resets but never re-drains or re-clears).
  useEffect(() => {
    if (!open) {
      noticeRef.current = null;
      setReclone(null);
      // A fingerprint dialog that never resolved must not outlive its request, and
      // neither may the clone retry handed to it — otherwise the next clone's
      // accept would re-run the *previous* attempt's dispatch, with the previous
      // URL and destination still in the engine's job. `takeHostKeyRetry` is the
      // read-on-drain the module documents; calling it here is the disposal.
      setHostKeyUrl(null);
      takeHostKeyRetry();
      return;
    }
    const session = initialUrl?.trim() ?? '';
    if (noticeRef.current?.session !== session) {
      const drained = takeRecloneNotice();
      noticeRef.current = { session, notice: drained };
      setReclone(drained);
    }
    const notice = noticeRef.current?.notice ?? null;
    setUrl(initialUrl?.trim() ?? '');
    // Re-clone lands the copy in the suggested sibling by default (see
    // `suggestedDestination`); a plain clone keeps the field empty. Either way
    // the field stays fully editable — the suggestion is a starting point, and
    // the damaged directory is never written to regardless of what is typed.
    setDestination(notice?.suggestedDestination ?? '');
    setShallow(false);
    setDepth(1);
    setSubmodules(false);
    setUseCredential(false);
    setUsername('');
    setToken('');
    setBusy(false);
    setError(null);
    setCloseDamagedTab(false);
  }, [open, initialUrl]);

  const browse = async () => {
    const directory = await pickDirectory(t('clone.pickTitle'));
    if (directory) setDestination(directory);
  };

  const submit = async () => {
    if (busy) return;
    if (!url.trim() || !destination.trim()) {
      setError(t('clone.required'));
      return;
    }
    if (useCredential) {
      if (!username.trim() || !token) {
        setError(t('clone.credentialRequired'));
        return;
      }
      if (credentialHasNewline(username, token)) {
        setError(t('login.newlineRejected'));
        return;
      }
    }
    setBusy(true);
    await runCloneLane();
  };

  // The clone attempt and its verdict, apart from the field validation, so the
  // fingerprint dialog can re-run exactly this after a successful accept. It owns
  // `busy` rather than `submit` doing so because it is the function the accept
  // calls: a retry that ran without the spinner would look like a hung dialog.
  //
  // The lane swallows its own failure. That is deliberate and it is the reason
  // this is a separate function rather than `submit` handed to the dialog:
  // `HostKeyDialog`'s accept treats a *throwing* retry as "stay open and show the
  // new verdict here" (the `repairThenRetry` contract, right for a config repair
  // that leads to the same dialog). A clone retry is a whole operation with its
  // own verdicts — an auth refusal after accepting a key belongs on this form,
  // where the credential fields the fix needs are editable, not stranded inside
  // a fingerprint panel. So the lane reports and returns; the dialog closes.
  const runCloneLane = async () => {
    setBusy(true);
    setError(null);
    try {
      const result = await api.dispatch({
        type: 'clone',
        url: url.trim(),
        destination: destination.trim(),
        ...(shallow ? { depth: Math.max(1, Math.round(depth)) } : {}),
        // Only ever sent as `true`: the field is `#[serde(default)]` and absent means "no", so an
        // omitted field and `false` stay the same answer on the wire and a newer engine cannot read
        // a recursion the user did not ask for.
        ...(submodules ? { submodules: true } : {}),
        ...(useCredential ? { credential: { username: username.trim(), password: token } } : {}),
      });
      // A recursive clone whose child is unreachable still left a complete, openable parent
      // (D53②), so the repository is adopted whatever the report says — the shortfall is about
      // folders inside it, not about whether it exists.
      adoptSnapshot(result.open);
      const repoRoot = result.open.snapshot.repoRoot;
      // One decision, from lib/cloneOps: the details list is empty exactly when nothing is missing,
      // which is the only case allowed to be green (D44③). The headline is always the engine's
      // `summaryKey`, so no translation can upgrade a partial clone into an unqualified success.
      const { headline, details } = cloneReportLines(result, t, repoRoot);
      if (details.length === 0) {
        message.success(headline);
      } else {
        // Same posture as `reportFetch`: an actionable notice goes in the corner and stays until
        // dismissed, because it names folders the user has to go and fetch.
        notification.warning({
          message: headline,
          description: details.length > 1 ? details.map((line, index) => <div key={index}>{line}</div>) : details[0],
          duration: CLONE_PROBLEM_NOTICE_SECONDS,
        });
      }
      // The user asked for this by ticking the checkbox, the copy is verifiably
      // on disk (adoptSnapshot ran without throwing), and the engine has already
      // closed the clone path's stale-session claim. The repoId guard is not
      // paranoia: tab identity IS the repoId, so in the degenerate case where the
      // clone adopted the *same* session the damaged tab shows, closing it would
      // close the brand-new tab — the opposite of what was offered.
      //
      // Guarded, because a repository close destroys an engine session and every
      // diff tab inside it (`REPOSITORY_REQUESTS` in `lib/editGuard`), and a damaged
      // repository is still an openable one: its worktree files exist, so an inline
      // editor opened from it can hold text the disk does not have. `guardedRepoClose`
      // refuses that close and says why, which is the honest minimum here — the clone
      // itself is *not* held hostage, because recovering the repository is the more
      // valuable half and the refusal costs the user nothing but one open tab they
      // now knows to finish in. Checked after the clone rather than before for the
      // same reason: pre-flight refusal would trade a recovery for a dirty buffer.
      // The damaged tab's id is its repoId (the guard above relies on it), which is
      // what makes it a valid `scopeRepo`.
      if (closeDamagedTab && reclone?.damagedTabId && result.open.snapshot.repoId !== reclone.damagedTabId) {
        if (
          guardedRepoClose({
            request: 'repo-close',
            scopeRepo: reclone.damagedTabId,
            notify: message,
            translate: t,
          })
        ) {
          await useAppStore.getState().closeTab(reclone.damagedTabId);
        }
      }
      onClose();
    } catch (failure) {
      const key = messageKeyOf(failure);
      // There is no repository yet, so the credential dialog (which works
      // through a repoId) cannot own this failure — the clone dialog retries
      // it itself. On a refusal, expand the credential section so the fix is
      // the next thing the user touches, and keep the dialog open so the
      // URL and destination survive the retry.
      if (key === 'clone.auth_failed' || key === 'E_CLONE_AUTH') {
        setUseCredential(true);
      }
      // A host-key refusal is the other failure this dialog can answer without
      // leaving itself (DESIGN.md 2.10.4 「SSH host key」 → 指纹对话框). The engine
      // already says so on `recovery.action`; what was missing was a door, because
      // the failure dialog's `review_host_key` arm needs a repository to dispatch
      // against. This one has the address instead, which is all the URL-mode probe
      // asks for. The retry is handed over stashed rather than as a prop so the
      // accept-and-retry contract is the same one the repository door uses.
      const hostKeyUrl = cloneHostKeyRefusalWith(failure, url.trim());
      if (hostKeyUrl !== null) {
        stashHostKeyRetry(runCloneLane);
        setHostKeyUrl(hostKeyUrl);
        // The refusal stays on the form underneath the fingerprint dialog. If the
        // user dismisses that dialog the key was *not* accepted, so the sentence
        // explaining why the clone stopped is still the true state — dropping it
        // would leave a form that looks ready to retry against the same refusal.
        setError(t(key, { defaultValue: key }));
        return;
      }
      setError(t(key, { defaultValue: key }));
    } finally {
      // Every exit clears the spinner, including the two `return`s above. The
      // host-key path is the one that proves the point: the fingerprint dialog
      // stacks on this form, and a `busy` left true would keep the OK button
      // spinning while `submit`'s own guard refused the retry the user came back
      // to press. The success path needs it too — `onClose` unmounts nothing here
      // (`destroyOnHidden` only destroys on the way out), so a later reopen would
      // otherwise inherit a stuck spinner from a clone that finished.
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      title={t('clone.title')}
      onCancel={onClose}
      onOk={() => void submit()}
      okText={t('clone.action')}
      cancelText={t('context.cancel')}
      confirmLoading={busy}
      width={520}
      destroyOnHidden
    >
      <DialogBody onSubmit={() => void submit()}>
        {reclone ? (
          // The re-clone context, above the fields it explains. Two separate lines
          // because they answer two different questions — "which repository is this
          // about, and is the old folder safe?" and "why is the URL field empty?" —
          // and merging them would bury whichever one the user needs. The first is
          // the guarantee the re-clone lane is built on: this dialog clones a fresh
          // copy and touches zero bytes of the damaged folder, and naming the
          // folder's absolute path is what makes 「原目录不动」 checkable rather than
          // a reassurance to take on faith. Deliberately not 「修复」 anywhere: this
          // dialog repairs nothing, and a copy is not a repair.
          //
          // Spacing via token inline styles: the clone dialog has no stylesheet of
          // its own in this lane's file list, and these are the only rules needed.
          <div style={{ marginBottom: 'var(--ag-space-3)' }}>
            {reclone.damagedPath ? (
              <p className="ag-dialog-hint" style={{ overflowWrap: 'anywhere', userSelect: 'text' }}>
                {t('clone.recloneNotice', { path: reclone.damagedPath })}
              </p>
            ) : null}
            {reclone.urlUndetermined ? (
              // Warning tone, matching `.ag-settings-probe-note`'s posture: an empty
              // field with an explanation is "act before you continue", and the
              // engine resolved nothing here — no guess was folded in, and the copy
              // says so in the user's terms instead.
              <p className="ag-dialog-warning" style={{ marginTop: 'var(--ag-space-1)' }}>
                {t('clone.recloneUrlUnknown')}
              </p>
            ) : null}
            {reclone.damagedTabId ? (
              // The explicit opt-in, offered only while the damaged repository is
              // actually open as a tab. Unticked by default: the damaged folder and
              // its tab outlive this dialog unless the user says otherwise, because
              // the copy may fail and the tab is then the only way back to fsck's
              // report. `closeTab` runs in `submit` only after a successful clone.
              <div style={{ marginTop: 'var(--ag-space-2)' }}>
                <OptionRow
                  checked={closeDamagedTab}
                  label={t('clone.closeDamagedTab')}
                  description={t('clone.closeDamagedTabDesc')}
                  onToggle={setCloseDamagedTab}
                />
              </div>
            ) : null}
          </div>
        ) : null}
        <Field label={t('clone.urlLabel')} hint={t('clone.urlFormatHint')}>
          <Input
            // When the URL arrives from `git-desktop clone <url>` the field the user has
            // nothing left to type is the destination, so focus moves there — the
            // keyboard lands on the next decision instead of on text already chosen.
            autoFocus={!hasInitialUrl}
            value={url}
            onChange={(event) => setUrl(event.target.value)}
            placeholder={t('clone.urlPlaceholder')}
            spellCheck={false}
          />
        </Field>
        <Field label={t('clone.destinationLabel')}>
          <div className="ag-open-path">
            <Input
              autoFocus={hasInitialUrl}
              value={destination}
              onChange={(event) => setDestination(event.target.value)}
              placeholder={t('clone.destinationPlaceholder')}
              spellCheck={false}
            />
            <Button icon={<FolderOpenOutlined />} onClick={() => void browse()} disabled={!isTauri()}>
              {t('clone.browse')}
            </Button>
          </div>
        </Field>
        <OptionRow
          checked={shallow}
          label={t('clone.shallow')}
          description={t('clone.shallowDesc')}
          onToggle={setShallow}
        />
        {shallow ? (
          <Field label={t('clone.depthLabel')}>
            <InputNumber
              min={1}
              max={100000}
              value={depth}
              onChange={(value) => setDepth(typeof value === 'number' ? value : 1)}
              size="small"
            />
          </Field>
        ) : null}
        <OptionRow
          checked={submodules}
          label={t('clone.submodules')}
          description={t('clone.submodulesDesc')}
          onToggle={setSubmodules}
        />
        <OptionRow
          checked={useCredential}
          label={t('clone.useCredential')}
          description={t('clone.useCredentialDesc')}
          onToggle={setUseCredential}
        />
        {useCredential ? (
          <>
            <Field label={t('clone.username')} hint={t('clone.credentialOnceHint')}>
              <Input
                value={username}
                onChange={(event) => setUsername(event.target.value)}
                autoComplete="off"
                spellCheck={false}
              />
            </Field>
            <Field label={t('clone.token')}>
              <Input.Password
                value={token}
                onChange={(event) => setToken(event.target.value)}
                autoComplete="off"
              />
            </Field>
          </>
        ) : null}
        <DialogError text={error} />
      </DialogBody>
      {/* Stacked rather than swapped in (see `hostKeyUrl`). `remote` is `null`
          because there is no remote name to resolve — the engine resolves none on
          this door either, it probes the address itself. */}
      <HostKeyDialog
        open={hostKeyUrl !== null}
        target={{ url: hostKeyUrl }}
        remote={null}
        address={hostKeyUrl}
        onClose={() => setHostKeyUrl(null)}
      />
    </Modal>
  );
}
