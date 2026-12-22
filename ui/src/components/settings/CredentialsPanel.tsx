import { useCallback, useEffect, useState } from 'react';
import { App as AntApp, Button, Tag } from 'antd';
import { useTranslation } from 'react-i18next';
import { api } from '../../api/commands';
import type { CredentialTargetsDto } from '../../api/types';
import { useAppStore } from '../../store/appStore';
import { messageKeyOf } from '../../lib/repoOps';
import { useListNav } from '../../lib/useListNav';
import { DialogError } from '../common/DialogForm';

export interface CredentialsPanelProps {
  open: boolean;
  /** The configured policy; changing it re-reads so the list reflects the new mode. */
  credentialMode: string;
}

/**
 * Per-remote credential situation (DESIGN.md 2.10.4 / 4.10), mounted next to the
 * credential policy it obeys.
 *
 * Every fact on screen comes from the engine's `credentialTargets` read. Three
 * states of `stored` are rendered as three different labels — "a helper holds
 * one", "none does", "we could not check" — because only the first two justify
 * the offer the row makes; collapsing "unknown" into "no" would push the user
 * into overwriting a credential that is actually there.
 */
export function CredentialsPanel({ open, credentialMode }: CredentialsPanelProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);

  const [targets, setTargets] = useState<CredentialTargetsDto | null>(null);
  const [loading, setLoading] = useState(false);
  const [busyRemote, setBusyRemote] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    if (!repoId) return;
    setLoading(true);
    try {
      const result = await api.dispatch({ type: 'credentialTargets', repoId });
      setTargets(result);
      setError(null);
    } catch (failure) {
      setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
    } finally {
      setLoading(false);
    }
  }, [repoId, t]);

  useEffect(() => {
    if (!open) return;
    setError(null);
    setBusyRemote(null);
    void load();
  }, [open, credentialMode, load]);

  const forget = async (remote: string) => {
    if (!repoId || busyRemote) return;
    setBusyRemote(remote);
    setError(null);
    try {
      const result = await api.dispatch({ type: 'credentialForget', repoId, remote });
      // `erase_done` is the only clean outcome. `erase_incomplete` and
      // `erase_unverified` describe a removal that may not have taken — a
      // warning level, not an error, because the request itself succeeded and
      // the honest statement is "something may still be there".
      const text = t(result.messageKey, { defaultValue: result.messageKey });
      if (result.messageKey === 'credential.erase_done') message.success(text);
      else message.warning(text);
      await load();
    } catch (failure) {
      setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
    } finally {
      setBusyRemote(null);
    }
  };

  /**
   * Row navigation for the remote-credential list (DESIGN.md 2.12.8). The index
   * is the `remotes` index directly: the grid below renders nothing but these
   * rows (hints, the session block and the error line live outside it), so the
   * hook's positional access — `children[active]` for `scrollIntoView`, the
   * measured page — and this list's data stay the same list.
   *
   * No `onActivate`: the only verb a credential row has is Forget, which erases
   * a stored credential with no confirmation dialog. A row the keyboard user
   * only stepped onto must never fire it, so Enter stays silent — the hook
   * leaves the keystroke to bubble, and nothing above the grid submits on it.
   * The button itself remains reachable by Tab and works as always; that is the
   * user pressing a button, not the list acting on a highlight.
   */
  const nav = useListNav({
    count: (targets?.remotes ?? []).length,
    // While the read is in flight there are no rows to stop on; the container
    // stays focusable so the settings dialog's Tab order does not shift.
    disabled: loading,
  });

  return (
    <div className="ag-remote-list ag-remote-panel" aria-busy={loading}>
      <div className="ag-dialog-hint">{t('credentials.intro')}</div>
      {!targets?.helperAvailable && !loading ? (
        // The engine cannot persist anything without a helper, so every "keep"
        // would be a lie. The fix lives in git's own configuration, which is
        // what this explains rather than what a button here could paper over.
        <p className="ag-dialog-warning">{t('settings.capCredentialHint')}</p>
      ) : null}
      {/* The policy line follows the *setting*, not the engine's last read: the
          settings document reaches the engine through the debounced save, and a
          read fired the moment the select changes would freeze the old answer
          on screen longer than the 600 ms it is stale. `settings_save` applies
          the policy to every open repository the moment it lands. */}
      {credentialMode === 'session' ? (
        <p className="ag-dialog-hint">{t('credentials.sessionPolicy')}</p>
      ) : null}
      {targets && targets.remotes.length === 0 ? (
        <div className="ag-dialog-hint">{t('remotes.empty')}</div>
      ) : null}
      {(targets?.remotes.length ?? 0) > 0 ? (
        <div className="ag-remote-grid" role="grid" aria-label={t('settings.credentialList')} {...nav.containerProps}>
          {(targets?.remotes ?? []).map((remote, index) => (
            <div
              key={remote.name}
              role="row"
              className={`ag-remote-manage-item${nav.isActive(index) ? ' is-active' : ''}`}
              {...nav.rowProps(index)}
            >
              <div className="ag-remote-manage-cell" role="gridcell">
                <div className="ag-remote-manage-row">
                  <span className="ag-remote-manage-name">{remote.name}</span>
                  {/* Engine-masked (DESIGN.md 4.10): display data only — this form is
                      never sent back into any command. */}
                  <span className="ag-remote-manage-url" title={remote.url}>
                    {remote.url}
                  </span>
                  <span className="ag-remote-manage-url" title={remote.target ?? ''}>
                    {remote.target ?? t('credentials.noTarget')}
                  </span>
                  {remote.stored === true ? <Tag>{t('credentials.storedYes')}</Tag> : null}
                  {remote.stored === false ? <Tag>{t('credentials.storedNo')}</Tag> : null}
                  {remote.stored === null || remote.stored === undefined ? (
                    <Tag>{t('credentials.storedUnknown')}</Tag>
                  ) : null}
                  {remote.session ? <Tag color="blue">{t('credentials.sessionBadge')}</Tag> : null}
                  <Button
                    size="small"
                    danger
                    disabled={!repoId || !remote.target || busyRemote !== null}
                    title={remote.target ? t('credentials.forget') : t('credential.protocol_unsupported')}
                    loading={busyRemote === remote.name}
                    onClick={() => void forget(remote.name)}
                  >
                    {t('credentials.forget')}
                  </Button>
                </div>
                {remote.credentialsEmbedded ? (
                  <p className="ag-dialog-warning ag-remote-manage-warn">{t('remotes.credentialsWarning')}</p>
                ) : null}
              </div>
            </div>
          ))}
        </div>
      ) : null}
      {(targets?.sessionTargets.length ?? 0) > 0 ? (
        <div className="ag-remote-manage-item">
          <div className="ag-dialog-hint">{t('credentials.sessionTitle')}</div>
          {targets!.sessionTargets.map((key) => {
            // The engine's forget protocol starts from a remote name (it reads the
            // remote's URL to build the record), so a key whose remote was renamed
            // or deleted cannot be dropped from here. Saying so beats a button
            // that would fail with `remote.not_found`.
            const owner = targets!.remotes.find((entry) => entry.target === key);
            return (
              <div key={key} className="ag-remote-manage-row">
                <span className="ag-remote-manage-url" title={key}>
                  {key}
                </span>
                <Button
                  size="small"
                  danger
                  disabled={!repoId || !owner || busyRemote !== null}
                  title={owner ? t('credentials.dropSession') : t('credentials.dropOrphaned')}
                  loading={owner ? busyRemote === owner.name : false}
                  onClick={() => owner && void forget(owner.name)}
                >
                  {t('credentials.dropSession')}
                </Button>
              </div>
            );
          })}
        </div>
      ) : null}
      <DialogError text={error} />
    </div>
  );
}
