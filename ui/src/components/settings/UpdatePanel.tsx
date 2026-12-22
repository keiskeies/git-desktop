import { useCallback, useEffect, useState } from 'react';
import { App as AntApp, Button, Progress, Radio } from 'antd';
import { useTranslation } from 'react-i18next';
import type {
  SoftwareUpdateChannel,
  SoftwareUpdateCheck,
  SoftwareUpdateSettings,
  UpdateFailDto,
  UpdateProgressDto,
  UpdateStatusDto,
} from '../../api/types';
import { api, isTauri, toApiError } from '../../api/commands';
import {
  autoCountdownSecs,
  decidePanelProjection,
  latestUpdateStatus,
  progressOf,
  publishUpdateStatus,
  subscribeUpdateProgress,
  subscribeUpdateStatus,
} from '../../lib/appUpdate';
import { formatDateTime, formatRelativeTime } from '../../lib/format';
import { Field } from '../common/DialogForm';

/**
 * The 「更新」 settings tab (DESIGN.md 4.11 「更新与集成」).
 *
 * Windows honesty, stated where the code that acts on it lives: pressing
 * 「安装并重启」 ends this process — the updater hands off to the installer and
 * the window closes with it. 「不强制」 (DESIGN.md 4.11) therefore means *the
 * user chooses when*, never that the app keeps running afterwards; that is why
 * every install press routes through `modal.confirm` (a stray click must not
 * cost an uncommitted diff) and why `appUpdate.windowsExitNote` sits directly
 * above the button instead of hiding in a tooltip. Nothing in this panel ever
 * starts an install by itself: `downloadedVersion` gates the button
 * (`decidePanelProjection`), and only 「检查更新」 / 「下载」 / 「安装」 send
 * requests.
 *
 * All branching lives in `lib/appUpdate` (asserted there); this file only maps
 * the projection onto rows. Engine sentences (`update.hold.*`, `update.delivery.*`,
 * `update.suppressed.*`, `update.install.*`) are quoted with
 * `t(key, { defaultValue: key })` and never re-worded here; no Rust threshold —
 * throttle window included — is restated as a number in TS.
 *
 * Settings writes follow the dual-writer rule: `update_dismiss` also writes
 * settings.json engine-side, so after every dismiss call this panel re-applies
 * the same value through `onChange` before settingsStore's 600 ms debounced save
 * fires, or the stale in-memory copy would clobber the engine's write.
 */

/** Radio options for the three-state check policy; labels are this namespace's leaves. */
const CHECK_OPTIONS: ReadonlyArray<{ value: SoftwareUpdateCheck; labelKey: string }> = [
  { value: 'automatic', labelKey: 'appUpdate.checkAutomatic' },
  { value: 'manual_only', labelKey: 'appUpdate.checkManualOnly' },
  { value: 'disabled', labelKey: 'appUpdate.checkDisabled' },
];

/** Release channels, same shape as `SoftwareUpdateChannel`. */
const CHANNEL_OPTIONS: ReadonlyArray<{ value: SoftwareUpdateChannel; labelKey: string }> = [
  { value: 'stable', labelKey: 'appUpdate.channelStable' },
  { value: 'beta', labelKey: 'appUpdate.channelBeta' },
];

/**
 * Engine key per failure kind (`UpdateFailDto`). transport/verification map to
 * the install group because they arrive on a running transfer; `unavailable` is
 * the engine's own top-level "this build has no updater" sentence. No new
 * engine keys: these three already exist.
 */
const FAIL_KEYS: Record<UpdateFailDto, string> = {
  transport: 'update.install.network',
  verification: 'update.install.signature',
  unavailable: 'update.unavailable',
};

type BusyAction = 'check' | 'download' | 'install' | 'skip' | 'undo' | null;

export interface UpdatePanelProps {
  settings: SoftwareUpdateSettings;
  onChange: (patch: Partial<SoftwareUpdateSettings>) => void;
}

export function UpdatePanel({ settings, onChange }: UpdatePanelProps) {
  const { t, i18n } = useTranslation();
  const { modal } = AntApp.useApp();
  const desktop = isTauri();
  // The bus cache seeds the first render: the App-level bridge primes it at
  // startup, so opening Settings late in a session shows the truth immediately.
  const [status, setStatus] = useState<UpdateStatusDto | null>(() => latestUpdateStatus());
  const [event, setEvent] = useState<UpdateProgressDto | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<BusyAction>(null);

  useEffect(() => {
    const stopStatus = subscribeUpdateStatus((next) => {
      setStatus(next);
      // A fresh status is the authoritative answer; a progress event it did not
      // cause would render a bar attached to a superseded download.
      setEvent(null);
    });
    const stopProgress = subscribeUpdateProgress(setEvent);
    // Bridge prime failed (or predates this build): one local re-read, then the
    // bus has it for every surface. Browser preview never gets here — there is
    // no bridge to answer, and a guaranteed-failed call is noise, not priming.
    if (isTauri() && !latestUpdateStatus()) {
      void api
        .updateStatus()
        .then(publishUpdateStatus)
        .catch(() => {
          // No status at all: rows stay hidden; the button still reports on press.
        });
    }
    return () => {
      stopStatus();
      stopProgress();
    };
  }, []);

  const projection = decidePanelProjection(status, { tauri: desktop });

  const run = useCallback(
    async (action: Exclude<BusyAction, null>, task: () => Promise<unknown>): Promise<void> => {
      setBusy(action);
      setError(null);
      try {
        await task();
      } catch (cause) {
        const apiError = toApiError(cause);
        setError(t(apiError.messageKey, { defaultValue: apiError.messageKey }));
      } finally {
        setBusy(null);
      }
    },
    [t],
  );

  if (!desktop) {
    // Browser preview: no bridge, so no fiction — the one honest line, no fields.
    return (
      <div className="ag-settings-block">
        <div className="ag-field-sub">{t('appUpdate.desktopOnly')}</div>
      </div>
    );
  }

  const checkNow = () =>
    void run('check', async () => {
      setEvent(null);
      // Manual press: `manual = true` bypasses the throttle clock (engine
      // contract), which is why the button is enabled by policy, not by timer.
      publishUpdateStatus(await api.updateCheck(true));
    });

  // The engine downloads what it offered; the version only labels the button.
  const download = () =>
    void run('download', async () => {
      setEvent(null);
      publishUpdateStatus(await api.updateDownload());
    });

  const skip = (version: string) =>
    void run('skip', async () => {
      const next = await api.updateDismiss(version);
      publishUpdateStatus(next);
      // Dual-writer rule (file header): mirror the engine's settings.json write
      // into the store before its debounced save would overwrite it.
      onChange({ dismissedVersion: version });
    });

  const undoSkip = () =>
    void run('undo', async () => {
      const next = await api.updateDismiss(null);
      publishUpdateStatus(next);
      onChange({ dismissedVersion: null });
    });

  const confirmInstall = (version: string) => {
    modal.confirm({
      title: t('appUpdate.installNow'),
      content: t('appUpdate.confirmInstall', { version }),
      okText: t('appUpdate.installNow'),
      cancelText: t('context.cancel'),
      onOk: () =>
        run('install', async () => {
          // relaunch: true — the engine reopens the app after the installer is
          // done; without the confirm step above this press would never happen.
          await api.updateInstall(version, true);
          // A resolved install means this process is on its way out; nothing to
          // re-render. Errors (stale/pending) come back through `run`.
        }),
    });
  };

  const progress = event ? progressOf(status, event) : null;
  const countdown = status ? autoCountdownSecs(status) : null;
  // `update.hold.manual_only` sits beside the live button (engine key, not
  // restated): it is the difference between 「不会自动检查」 and a panel that
  // looks broken while working exactly as configured.
  const manualHint = status?.check === 'manual_only' ? 'update.hold.manual_only' : null;

  return (
    <div className="ag-settings-block">
      <Field label={t('appUpdate.checkPolicy')} hint={manualHint ? t(manualHint, { defaultValue: manualHint }) : undefined}>
        <Radio.Group
          size="small"
          optionType="button"
          value={settings.check}
          onChange={(event) => onChange({ check: event.target.value as SoftwareUpdateCheck })}
          options={CHECK_OPTIONS.map((option) => ({ value: option.value, label: t(option.labelKey) }))}
        />
      </Field>
      <Field label={t('appUpdate.channel')}>
        <Radio.Group
          size="small"
          optionType="button"
          value={settings.channel}
          onChange={(event) => onChange({ channel: event.target.value as SoftwareUpdateChannel })}
          options={CHANNEL_OPTIONS.map((option) => ({ value: option.value, label: t(option.labelKey) }))}
        />
      </Field>

      {/* The button row only exists where a press can be answered. Under
          `not_provisioned` a disabled 「检查更新」 would blame a setting that is
          not off (api/types.ts:3049), and under `system_package` /
          `platform_unsupported` the engine refuses even a manual press — those
          kinds render their held key as a sentence and no button at all. */}
      {projection && projection.kind !== 'not-provisioned' && projection.kind !== 'blocked' ? (
        <div className="ag-settings-inline">
          <Button
            size="small"
            loading={busy === 'check'}
            disabled={!projection.canCheck}
            title={projection.canCheck || !projection.heldKey ? undefined : t(projection.heldKey, { defaultValue: projection.heldKey })}
            onClick={checkNow}
          >
            {t('appUpdate.checkNow')}
          </Button>
          {projection.kind === 'offer' && projection.offerVersion ? (
            <>
              <Button size="small" type="primary" loading={busy === 'download'} disabled={busy !== null} onClick={download}>
                {t('appUpdate.downloadVersion', { version: projection.offerVersion })}
              </Button>
              <Button size="small" disabled={busy !== null} onClick={() => skip(projection.offerVersion as string)}>
                {t('appUpdate.skipVersion', { version: projection.offerVersion })}
              </Button>
            </>
          ) : null}
        </div>
      ) : null}

      {status ? (
        <div className="ag-field-sub">
          {t('appUpdate.currentVersion')}:{' '}
          <code>{status.currentVersion}</code>
        </div>
      ) : null}
      {/* `checked === false` means no request was sent: no timestamp, no spinner,
          and here no row at all — the engine's fresh status is honestly "never asked". */}
      {status?.checked && status.lastAttempt != null ? (
        <div className="ag-field-sub">{t('appUpdate.lastChecked', { time: formatDateTime(status.lastAttempt, i18n.language) })}</div>
      ) : null}
      {countdown != null ? (
        <div className="ag-field-sub">
          {t('appUpdate.autoCheckLabel')}{' '}
          {formatRelativeTime(Math.floor(Date.now() / 1000) + countdown, i18n.language)}
        </div>
      ) : null}
      {projection?.heldKey ? (
        <div className="ag-field-sub">{t(projection.heldKey, { defaultValue: projection.heldKey })}</div>
      ) : null}
      {projection?.suppressionKey ? (
        <div className="ag-field-sub">{t(projection.suppressionKey, { defaultValue: projection.suppressionKey })}</div>
      ) : null}
      {settings.dismissedVersion ? (
        <div className="ag-settings-inline">
          <span className="ag-field-sub">{t('appUpdate.skippedVersion', { version: settings.dismissedVersion })}</span>
          <Button size="small" loading={busy === 'undo'} disabled={busy !== null} onClick={undoSkip}>
            {t('appUpdate.undoSkip')}
          </Button>
        </div>
      ) : null}

      {progress && progress.type === 'downloading' ? (
        <div>
          <div className="ag-field-sub">{t('appUpdate.downloading', { version: progress.version })}</div>
          {progress.percent != null ? (
            <Progress percent={Math.round(progress.percent)} status="active" showInfo={false} size="small" />
          ) : null}
        </div>
      ) : null}
      {progress && progress.type === 'installing' ? (
        <div className="ag-field-sub">{t('appUpdate.installing', { version: progress.version })}</div>
      ) : null}
      {progress && progress.type === 'failed' ? (
        <div className="ag-settings-inline">
          <span className="ag-form-error">{t(FAIL_KEYS[progress.kind], { defaultValue: FAIL_KEYS[progress.kind] })}</span>
          {/* Retry runs the action that actually failed: a version-less failure is
              about the attempt (a check/refusal shape), so it re-checks; a failure
              naming the tracked download re-downloads it. */}
          {progress.retryable ? (
            <Button
              size="small"
              disabled={busy !== null}
              onClick={progress.version == null ? checkNow : () => download()}
            >
              {t('empty.retry')}
            </Button>
          ) : null}
        </div>
      ) : null}

      {projection?.kind === 'downloaded' && projection.installVersion ? (
        <div>
          {/* The Windows-honesty note, directly above the button it explains. */}
          <div className="ag-field-hint">{t('appUpdate.windowsExitNote')}</div>
          <div className="ag-settings-inline">
            <Button
              size="small"
              type="primary"
              loading={busy === 'install'}
              disabled={busy !== null}
              onClick={() => confirmInstall(projection.installVersion as string)}
            >
              {t('appUpdate.installNow')}
            </Button>
          </div>
        </div>
      ) : null}

      {error ? <div className="ag-form-error">{error}</div> : null}
    </div>
  );
}
