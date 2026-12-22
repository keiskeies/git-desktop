import { useCallback, useEffect, useRef, useState } from 'react';
import { Button, Input, Tag } from 'antd';
import { FolderOpenOutlined, ReloadOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { api, isTauri, pickFile, toApiError } from '../../api/commands';
import type { GitCapabilitiesDto, GitProbeDto, GitSupport } from '../../api/types';
import { hostPlatform } from '../../lib/platform';
import { Field } from '../common/DialogForm';

export interface GitEnvironmentProps {
  /** settings.git.gitPath; null/empty means git from PATH. */
  gitPath: string | null;
  onChange: (gitPath: string | null) => void;
}

/**
 * The settings autosave flushes 600ms after the last keystroke
 * (settingsStore.scheduleSave), and the shell re-points the git handle when the
 * save lands, so the probe waits for that window plus a 300ms margin: the version
 * it shows then belongs to the executable the engine actually switched to
 * (DESIGN.md 4.10 "启动探测 ... 缓存路径与版本"). Same debounce idea as
 * CHECK_AFTER_EDIT_MS in settings/ToolsPanel.tsx; the two files share no module today.
 */
const PROBE_AFTER_EDIT_MS = 900;

/** AntD tone per engine verdict; the version math itself stays in the engine. */
const VERDICT_TONE: Record<GitSupport, 'green' | 'blue' | 'red'> = {
  recommended: 'green',
  supported: 'blue',
  unsupported: 'red',
};

const VERDICT_LABEL: Record<GitSupport, string> = {
  recommended: 'settings.gitPathVerdictRecommended',
  supported: 'settings.gitPathVerdictSupported',
  unsupported: 'settings.gitPathVerdictUnsupported',
};

/**
 * Path equality for the "not applied yet" notice only: separators and case are
 * not meaningful on Windows, and a trailing separator is not meaningful anywhere.
 */
function samePath(left: string, right: string): boolean {
  const windows = hostPlatform() === 'windows';
  const normalize = (value: string) => {
    const trimmed = value.trim().replace(/[\\/]+$/, '');
    const unified = trimmed.replace(/[\\/]/g, windows ? '\\' : '/');
    return windows ? unified.toLowerCase() : unified;
  };
  return normalize(left) === normalize(right);
}

interface CapabilityRowProps {
  label: string;
  value: string | null;
  absent: string;
}

/** One label/value pair of the capability panel; missing values stay visible. */
function CapabilityRow({ label, value, absent }: CapabilityRowProps) {
  return (
    <div className="ag-settings-cap">
      <span className="ag-settings-cap-label">{label}</span>
      <span className={value ? 'ag-settings-cap-value' : 'ag-settings-cap-absent'}>{value ?? absent}</span>
    </div>
  );
}

/**
 * Git environment panel (DESIGN.md 4.10): executable path, cached probe (version,
 * verdict against the engine's minimum and recommendation) and the capability
 * report (lfs / ssh / gpg / credential helper / WSL). Deliberately no numeric
 * comparison in the UI - the engine sends a verdict, so there is one definition
 * of "supported" between the settings page and the command lane that enforces it.
 */
export function GitEnvironment({ gitPath, onChange }: GitEnvironmentProps) {
  const { t } = useTranslation();
  const [probe, setProbe] = useState<GitProbeDto | null>(null);
  const [capabilities, setCapabilities] = useState<GitCapabilitiesDto | null>(null);
  const [failureKey, setFailureKey] = useState<string | null>(null);
  const [probing, setProbing] = useState(false);
  const generation = useRef(0);
  const first = useRef(true);

  const refresh = useCallback(async () => {
    const ticket = (generation.current += 1);
    setProbing(true);
    try {
      const probed = await api.gitProbe();
      if (ticket !== generation.current) return;
      setProbe(probed);
      setFailureKey(null);
      if (probed.errorKey) {
        // No working git: a capability probe would only spawn more failures.
        setCapabilities(null);
        return;
      }
      const caps = await api.gitCapabilities();
      if (ticket !== generation.current) return;
      setCapabilities(caps);
    } catch (error) {
      if (ticket !== generation.current) return;
      setProbe(null);
      setCapabilities(null);
      setFailureKey(toApiError(error).messageKey);
    } finally {
      if (ticket === generation.current) setProbing(false);
    }
  }, []);

  const target = gitPath?.trim() ?? '';
  useEffect(() => {
    if (!isTauri()) return;
    const delay = first.current ? 0 : PROBE_AFTER_EDIT_MS;
    first.current = false;
    const timer = window.setTimeout(() => void refresh(), delay);
    return () => window.clearTimeout(timer);
  }, [target, refresh]);

  const browse = async () => {
    const selected = await pickFile({
      title: t('settings.gitPathBrowseTitle'),
      filterName: t('settings.gitPathFilter'),
      // A POSIX dev host has no .exe; no filter there rather than a wrong one.
      extensions: hostPlatform() === 'windows' ? ['exe', 'cmd'] : [],
    });
    if (selected) onChange(selected);
  };

  const inUse = probe?.program ?? '';
  const pending = target.length > 0 && inUse.length > 0 && !samePath(target, inUse);
  const errorKey = probe?.errorKey ?? failureKey;
  const gpg = capabilities
    ? [capabilities.gpgFormat, capabilities.gpgProgram].filter((part): part is string => Boolean(part)).join(' + ')
    : null;

  return (
    <div className="ag-settings-block">
      <Field label={t('settings.gitPath')} hint={t('settings.gitPathHint')}>
        <div className="ag-settings-inline">
          <Input
            size="small"
            className="ag-settings-gitpath"
            value={gitPath ?? ''}
            placeholder={t('settings.gitPathPlaceholder')}
            spellCheck={false}
            onChange={(event) => {
              const next = event.target.value.trim();
              onChange(next.length > 0 ? next : null);
            }}
          />
          <Button size="small" icon={<FolderOpenOutlined />} disabled={!isTauri()} onClick={() => void browse()}>
            {t('settings.gitPathBrowse')}
          </Button>
          <Button
            size="small"
            icon={<ReloadOutlined />}
            loading={probing}
            disabled={!isTauri()}
            onClick={() => void refresh()}
          >
            {t('settings.gitPathReprobe')}
          </Button>
        </div>
        <div className="ag-settings-probe">
          {!isTauri() ? <div className="ag-field-sub ag-form-hint">{t('app.tauriOnlyAction')}</div> : null}
          {errorKey ? (
            <div className="ag-form-error">
              {t(errorKey, { defaultValue: errorKey, minimum: probe?.minimum ?? '', version: probe?.version ?? '' })}
            </div>
          ) : null}
          {probe ? (
            <>
              <div className="ag-settings-probe-line">
                <Tag color={VERDICT_TONE[probe.verdict]}>{t(VERDICT_LABEL[probe.verdict])}</Tag>
                <span className="ag-settings-cap-value">
                  {probe.version
                    ? t('settings.gitPathVersionLine', { version: probe.version })
                    : t('settings.gitPathUnknownVersion')}
                </span>
              </div>
              <div className="ag-settings-cap">
                <span className="ag-settings-cap-label">{t('settings.gitPathInUse')}</span>
                <span className="ag-settings-cap-value">{inUse}</span>
              </div>
              {probe.verdict === 'unsupported' && !probe.errorKey ? (
                <div className="ag-settings-probe-note">
                  {t('settings.gitPathTooOld', {
                    version: probe.version ?? '',
                    minimum: probe.minimum,
                  })}
                </div>
              ) : null}
              {probe.verdict === 'supported' ? (
                <div className="ag-settings-probe-note">
                  {t('settings.gitPathUpgrade', {
                    version: probe.version ?? '',
                    recommended: probe.recommended,
                  })}
                </div>
              ) : null}
              {pending ? (
                <div className="ag-settings-probe-note">
                  {t('settings.gitPathPending', { program: inUse })}
                </div>
              ) : null}
            </>
          ) : null}
        </div>
      </Field>
      <Field label={t('settings.gitCapabilities')} hint={t('settings.gitCapabilitiesHint')}>
        <div className="ag-settings-caps">
          <CapabilityRow
            label={t('settings.capLfs')}
            value={capabilities?.lfsVersion ?? null}
            absent={t('settings.capAbsent')}
          />
          <CapabilityRow
            label={t('settings.capSsh')}
            value={capabilities ? capabilities.sshCommand ?? t('settings.capSshDefault') : null}
            absent={t('settings.capAbsent')}
          />
          <CapabilityRow label={t('settings.capGpg')} value={gpg} absent={t('settings.capGpgAbsent')} />
          <CapabilityRow
            label={t('settings.capSigningKey')}
            value={capabilities?.signingKey ?? null}
            absent={t('settings.capAbsent')}
          />
          <CapabilityRow
            label={t('settings.capCredentialHelper')}
            value={capabilities && capabilities.credentialHelpers.length > 0 ? capabilities.credentialHelpers.join(', ') : null}
            absent={t('settings.capNone')}
          />
          <CapabilityRow
            label={t('settings.capWsl')}
            value={capabilities?.wslDistro ?? null}
            absent={t('settings.capAbsent')}
          />
        </div>
        {capabilities && capabilities.credentialHelpers.length === 0 ? (
          <div className="ag-settings-probe-note">{t('settings.capCredentialHint')}</div>
        ) : null}
        {capabilities && !capabilities.signingKey ? (
          <div className="ag-field-sub ag-form-hint">{t('settings.capSigningHint')}</div>
        ) : null}
        {capabilities?.wslDistro ? (
          <div className="ag-field-sub ag-form-hint">{t('settings.capWslHint')}</div>
        ) : null}
      </Field>
    </div>
  );
}
