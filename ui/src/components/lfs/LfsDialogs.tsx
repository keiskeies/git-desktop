import { useEffect, useState } from 'react';
import { App as AntApp, Button, Input, Modal, Spin } from 'antd';
import { useTranslation } from 'react-i18next';
import type { LfsInstallPreviewDto, LfsPlanDecisionDto, LfsScopeDto } from '../../api/types';
import type { LfsVerb } from '../../lib/lfsPanel';
import { api, toApiError } from '../../api/commands';
import { useLfsStore } from '../../store/lfsStore';
import { messageKeyOf } from '../../lib/repoOps';
import { formatBytes, shortHash } from '../../lib/format';
import { installControlView, planEntriesToShow } from '../../lib/lfsPanel';
import { DialogBody, DialogError, Field, OptionRow } from '../common/DialogForm';

/**
 * The two modals the LFS pane opens, in one file because they are the pane's
 * consent machinery and share nothing with any other screen: the plan dialog
 * quotes an engine plan back before a transfer may run, the install dialog
 * quotes an engine hook-scan back before config is written. Both follow the
 * worktree dialog's Modal shape (520px, destroyOnHidden, DialogBody's
 * Enter-submits).
 */
export type LfsDialog = { kind: 'plan'; verb: LfsVerb } | { kind: 'install' };

const PLAN_TITLES: Record<LfsVerb, string> = {
  fetch: 'lfs.planTitleFetch',
  pull: 'lfs.planTitlePull',
  push: 'lfs.planTitlePush',
};

interface PlanDialogProps {
  repoId: string;
  verb: LfsVerb;
  /** Selection-scoped when rows are checked; whole-repo otherwise (all: true). */
  scope: LfsScopeDto;
  selectedCount: number;
  onClose: () => void;
}

/**
 * Plan → consent → run.
 *
 * The dialog LOADS the plan by calling the engine's plan command and shows
 * exactly what came back — the reason sentence (engine key), the entry table
 * (per-row engine keys), the engine's truncation flag, and `bytesAtStake`
 * through `formatBytes`. Run then executes THAT plan object, unmodified:
 * `lfsRun` receives the `plan` the engine sent, never a re-derivation, so the
 * confirmation cannot describe an action different from the one taken (the
 * LfsPlanDto comment's "a re-interpreted plan makes the confirmation a lie").
 *
 * Dry run is offered for fetch and push only — the engine gives no
 * working-tree-safe dry-run plan for pull, and offering a checkbox for a mode
 * the lane does not define would promise a preview that cannot exist.
 */
export function LfsPlanDialog({ repoId, verb, scope, selectedCount, onClose }: PlanDialogProps) {
  const { t, i18n } = useTranslation();
  const { message } = AntApp.useApp();
  const copy = (key: string) => t(key, { defaultValue: key });
  const busy = useLfsStore((state) => state.byRepo[repoId]?.busy === true);
  const setBusy = useLfsStore((state) => state.setBusy);
  const setReport = useLfsStore((state) => state.setReport);

  const [decision, setDecision] = useState<LfsPlanDecisionDto | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [remote, setRemote] = useState('');
  const [dryRun, setDryRun] = useState(false);
  // Bumped by the remote field's "re-plan" so a push edited after the first
  // read re-asks the engine instead of running the old answer.
  const [planNonce, setPlanNonce] = useState(0);
  // Value-identity for the scope (see the effect's dep list).
  const scopeKey = `${scope.all ? 'all' : (scope.paths ?? []).join('\u0000')}`;

  useEffect(() => {
    let cancelled = false;
    setDecision(null);
    setLoadError(null);
    void (async () => {
      try {
        const result =
          verb === 'fetch'
            ? await api.lfsPlanFetch(repoId, scope)
            : verb === 'pull'
              ? await api.lfsPlanPull(repoId, scope)
              : await api.lfsPlanPush(repoId, scope, remote.trim() === '' ? null : remote.trim());
        if (!cancelled) setDecision(result);
      } catch (failure) {
        if (!cancelled) setLoadError(messageKeyOf(failure));
      }
    })();
    return () => {
      cancelled = true;
    };
    // `scope` enters by VALUE (`scopeKey`), not identity: the pane rebuilds the
    // object on every render and an identity dep would re-plan on every parent
    // re-render. `remote` is only re-read through planNonce: an input keystroke
    // must not fire a plan command per character.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [repoId, verb, scopeKey, planNonce]);

  const run = async () => {
    if (!decision?.allowed || !decision.plan || busy) return;
    setBusy(repoId, true);
    try {
      const report = await api.lfsRun(repoId, decision.plan, dryRun);
      // The engine adopted its own snapshot through the event stream; the
      // router emits it (router.rs) and App applies it — the report itself
      // just gets stored so the banner survives the status reload onClose
      // triggers (an LFS run partially applies; the truth outlives the rows).
      setReport(repoId, report);
      onClose();
    } catch (failure) {
      const apiError = toApiError(failure);
      message.error(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure), context: apiError.context }));
      // Keep the dialog open on refusal: the plan may still be right, and the
      // engine's answer may make the retry (or the cancel) an informed choice.
    } finally {
      setBusy(repoId, false);
    }
  };

  const reasonContext =
    decision?.reason.type === 'unaddressableScope' ? { context: decision.reason.path } : undefined;
  const allowDryRun = verb === 'fetch' || verb === 'push';
  const entries = decision ? planEntriesToShow(decision) : [];

  return (
    <Modal
      open
      title={copy(PLAN_TITLES[verb])}
      onCancel={onClose}
      footer={[
        <Button key="cancel" onClick={onClose}>
          {copy('context.cancel')}
        </Button>,
        <Button key="run" type="primary" disabled={!decision?.allowed || !decision.plan || busy} loading={busy} onClick={() => void run()}>
          {copy('lfs.planRun')}
        </Button>,
      ]}
      width={520}
      destroyOnHidden
    >
      <DialogBody onSubmit={() => void run()}>
        {loadError ? <DialogError text={t(loadError, { defaultValue: loadError })} /> : null}
        {!decision && !loadError ? (
          <div className="ag-lfs-loading">
            <Spin size="small" /> <span>{copy('lfs.planLoading')}</span>
          </div>
        ) : null}
        {decision ? (
          <>
            {/* The engine's reason sentence — ready, blocked, nothing-to-do,
                the unaddressable-name refusal naming its offender through
                {{context}} — always first: it is the sentence the run button
                below either acts on or refuses. */}
            <p className="ag-lfs-plan-reason">
              {t(decision.reasonMessageKey, { defaultValue: decision.reasonMessageKey, ...(reasonContext ?? {}) })}
            </p>
            {decision.degradedToPointerOnly ? (
              <p className="ag-lfs-plan-degraded">{copy('lfs.planDegraded')}</p>
            ) : null}
            <p className="ag-lfs-plan-scope">
              {selectedCount > 0
                ? t('lfs.planScopeSelection', { count: selectedCount, defaultValue: 'lfs.planScopeSelection' })
                : copy('lfs.planScopeAll')}
            </p>
            {verb === 'pull' ? <p className="ag-lfs-plan-warning">{copy('lfs.planPullWarning')}</p> : null}
            {verb === 'push' ? (
              <Field label={copy('lfs.pushRemoteLabel')} hint={copy('lfs.pushRemoteNote')}>
                {/* Editing the remote re-plans: `pushAll` against a different
                    remote is a different plan, and a stale answer must not be
                    runnable under edited words. `data-enter-skip` keeps the
                    body's Enter-submits off this input — Enter here means
                    "re-plan", and while the re-plan is in flight the OLD plan
                    must not be one Enter away from running. */}
                <span data-enter-skip>
                  <Input
                    size="small"
                    value={remote}
                    placeholder={copy('lfs.pushRemotePlaceholder')}
                    onChange={(event) => setRemote(event.target.value)}
                    onPressEnter={() => setPlanNonce((nonce) => nonce + 1)}
                    disabled={busy}
                  />
                </span>
              </Field>
            ) : null}
            {entries.length > 0 ? (
              <>
                <div className="ag-lfs-plan-entries-title">{copy('lfs.planEntries')}</div>
                <ul className="ag-lfs-plan-entries">
                  {entries.map((entry) => (
                    <li key={entry.path} title={entry.oid ?? undefined}>
                      <span className="ag-lfs-entry-path">{entry.path}</span>
                      {/* The per-row verb in the ENGINE's words (`lfs.entry.*`)
                          — "would transfer" vs "already has it" vs "refused"
                          is exactly the mixed-plan honesty LfsPlanEntryDto
                          exists for. */}
                      <span className="ag-lfs-entry-action">{t(entry.messageKey, { defaultValue: entry.messageKey })}</span>
                      {typeof entry.size === 'number' ? (
                        <span className="ag-lfs-entry-size">{formatBytes(entry.size, i18n.language)}</span>
                      ) : null}
                      {entry.oid ? <span className="ag-lfs-entry-oid">{shortHash(entry.oid)}</span> : null}
                    </li>
                  ))}
                </ul>
                {/* The engine flagged truncation but sends no count — the copy
                    is deliberately 「比列出的更多」, never 「还有 N 个」. */}
                {decision.truncated ? <div className="ag-lfs-plan-more">{copy('lfs.planMore')}</div> : null}
              </>
            ) : null}
            {decision.bytesAtStake > 0 ? (
              <p className="ag-lfs-plan-bytes">
                {t('lfs.planBytes', {
                  size: formatBytes(decision.bytesAtStake, i18n.language),
                  defaultValue: 'lfs.planBytes',
                })}
              </p>
            ) : null}
            {allowDryRun ? (
              <OptionRow
                checked={dryRun}
                label={copy('lfs.planDryRun')}
                onToggle={() => setDryRun((value) => !value)}
              />
            ) : null}
          </>
        ) : null}
      </DialogBody>
    </Modal>
  );
}

interface InstallDialogProps {
  repoId: string;
  preview: LfsInstallPreviewDto;
  onClose: () => void;
}

/**
 * Install consent. Every claim in this dialog is an engine claim — the filter
 * state sentence, the hook-state sentence, the hooks directory, the named
 * foreign hooks — because "what an install would meet here" is exactly the
 * knowledge the engine's preview carries and the panel must not editorialise.
 *
 * The 「覆盖钩子」 option exists iff `forceAvailable` (read via
 * `installControlView`, never derived from `foreignHooks.length`), and it is
 * rendered as a named list: DESIGN 2.7 wants the user to see the files a
 * force would replace, not a checkbox that guesses.
 */
export function LfsInstallDialog({ repoId, preview, onClose }: InstallDialogProps) {
  const { t } = useTranslation();
  const copy = (key: string) => t(key, { defaultValue: key });
  const busy = useLfsStore((state) => state.byRepo[repoId]?.busy === true);
  const setBusy = useLfsStore((state) => state.setBusy);
  const setPreview = useLfsStore((state) => state.setPreview);
  const control = installControlView(preview);
  const [force, setForce] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const install = async () => {
    if (busy) return;
    setBusy(repoId, true);
    try {
      const next = await api.lfsInstall(repoId, force);
      // The command answers with the POST-install preview, or null when the
      // engine says nothing is left to do — storing either keeps the toolbar
      // button honest (null ⇒ it hides, because the next click would be a no-op).
      setPreview(repoId, next);
      onClose();
    } catch (failure) {
      setError(messageKeyOf(failure));
    } finally {
      setBusy(repoId, false);
    }
  };

  return (
    <Modal
      open
      title={copy('lfs.installTitle')}
      onCancel={onClose}
      footer={[
        <Button key="cancel" onClick={onClose}>
          {copy('context.cancel')}
        </Button>,
        <Button
          key="ok"
          type="primary"
          // Replacing files the user wrote is a dangerous affirmative; the
          // danger styling appears exactly when the checkbox it arms is on.
          danger={force}
          loading={busy}
          disabled={busy}
          onClick={() => void install()}
        >
          {copy('lfs.installButton')}
        </Button>,
      ]}
      width={520}
      destroyOnHidden
    >
      <DialogBody onSubmit={() => void install()}>
        {error ? <DialogError text={t(error, { defaultValue: error })} /> : null}
        <p className="ag-lfs-install-blurb">{copy('lfs.installBlurb')}</p>
        <p>{t(preview.filtersMessageKey, { defaultValue: preview.filtersMessageKey })}</p>
        <p>{t(preview.hookStateMessageKey, { defaultValue: preview.hookStateMessageKey })}</p>
        <p className="ag-lfs-install-dir">
          {t('lfs.installHooksDir', { dir: preview.hooksDir, defaultValue: 'lfs.installHooksDir' })}
        </p>
        {preview.hooksPathOverride ? (
          <p className="ag-lfs-plan-warning" role="alert">
            {copy('lfs.installHooksPathWarning')}
          </p>
        ) : null}
        {control.showForceOption ? (
          <>
            {/* Named, because the warning must be verifiable: these exact files
                are what --force replaces. */}
            <div className="ag-lfs-install-foreign-title">{copy('lfs.installForeignHooks')}</div>
            <ul className="ag-lfs-install-foreign">
              {preview.foreignHooks.map((hook) => (
                <li key={hook}>{hook}</li>
              ))}
            </ul>
            <OptionRow
              checked={force}
              label={copy('lfs.installForceOption')}
              description={copy('lfs.installForceHint')}
              onToggle={() => setForce((value) => !value)}
            />
          </>
        ) : null}
      </DialogBody>
    </Modal>
  );
}
