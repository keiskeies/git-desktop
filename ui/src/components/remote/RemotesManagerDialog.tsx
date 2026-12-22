import { useCallback, useEffect, useState } from 'react';
import { App as AntApp, Button, Input, Modal, Spin } from 'antd';
import { DeleteOutlined, EditOutlined, LinkOutlined, PlusOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { api } from '../../api/commands';
import type { RemoteEntryDto } from '../../api/types';
import { useAppStore } from '../../store/appStore';
import { messageKeyOf, refreshRepoState, validateRefName } from '../../lib/repoOps';
import { fetchIsComplete, fetchReportLines } from '../../lib/fetchOps';
import { AFTER_ADD_PROBLEM_NOTICE_SECONDS, afterAddFetchErrorNotice, afterAddFetchNotice } from '../../lib/remoteAddFlow';
import type { AfterAddFetchProblem } from '../../lib/remoteAddFlow';
import { removeRemoteConfirmCopy } from '../../lib/remoteOps';
import { useListNav } from '../../lib/useListNav';
import { DialogBody, DialogError, Field, OptionRow } from '../common/DialogForm';

export interface RemotesManagerDialogProps {
  open: boolean;
  onClose: () => void;
}

interface DraftRemote {
  name: string;
  url: string;
}

export function RemotesManagerDialog({ open, onClose }: RemotesManagerDialogProps) {
  const { t } = useTranslation();
  const { message, modal, notification } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);

  const [remotes, setRemotes] = useState<RemoteEntryDto[]>([]);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [draft, setDraft] = useState<DraftRemote>({ name: '', url: '' });
  /**
   * D52④: fetching a just-added remote touches the network, so it is a promise
   * made *before* the add click, not a surprise after it — and it defaults to
   * off, because adding the config entry and contacting the host are different
   * commitments (a wrong URL costs one write to undo, a fetch against an
   * unknown host costs a round trip and maybe an auth prompt).
   */
  const [fetchAfterAdd, setFetchAfterAdd] = useState(false);
  /**
   * Remote whose post-add fetch is in flight. Deliberately its own state
   * rather than folded into `busy`: `busy` disables the mutating buttons, and
   * an over-`busy` dialog would trap the user behind a network call they were
   * never asked to wait for. The dialog stays fully closable while fetching.
   */
  const [fetchingName, setFetchingName] = useState<string | null>(null);
  const [editing, setEditing] = useState<{ old: string; name: string } | null>(null);
  /**
   * Row whose URL is being rewritten. Deliberately starts from an empty string
   * rather than `remote.url`: the list only ever carries the credential-masked
   * form (DESIGN.md 4.10), so prefilling it would write a *different* URL than
   * the one on disk and silently drop a login the user meant to keep.
   */
  const [urlEdit, setUrlEdit] = useState<{ name: string; url: string } | null>(null);

  const load = useCallback(async () => {
    if (!repoId) return;
    setLoading(true);
    try {
      const result = await api.dispatch({ type: 'remotes', repoId });
      setRemotes(result.remotes);
      setError(null);
    } catch (failure) {
      setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
    } finally {
      setLoading(false);
    }
  }, [repoId, t]);

  useEffect(() => {
    if (!open) return;
    setDraft({ name: '', url: '' });
    // Every dialog session starts with the optional fetch unchecked (D52④):
    // the default is a product judgment, not a per-session memory.
    setFetchAfterAdd(false);
    setFetchingName(null);
    setEditing(null);
    setUrlEdit(null);
    setBusy(false);
    setError(null);
    void load();
  }, [open, load]);

  const afterMutation = async () => {
    await load();
    if (repoId) await refreshRepoState(repoId);
  };

  /**
   * The optional fetch of the remote that was just added (D52④). Fire-and-
   * forget from `addRemote`'s point of view — awaiting it there would make the
   * add button spin through a network call and, worse, invite closing the
   * dialog to feel like it has to wait.
   *
   * Runs *after* `afterMutation()` in the caller: `refreshRepoState` there and
   * the fetch's own snapshot write race each other, and the config-list reload
   * is the change this dialog actually shows, so it goes first. The fetch's
   * refs then land through the `finally` refresh below (the both-paths refresh
   * rule, gitMenuOps.ts:81-85 — a fetch that fails halfway can still have
   * written refs).
   *
   * Deliberately not routed through `runSharedFetch` or `reportFetch`: the
   * headline on the problem path is the split sentence (the add survived),
   * which `reportFetch`'s engine-only headline does not say. The decision
   * logic itself lives in lib/remoteAddFlow and is unit-tested there.
   */
  const fetchNewRemote = (name: string) => {
    if (!repoId) return;
    setFetchingName(name);
    void api
      .dispatch({ type: 'fetch', repoId, remote: name })
      .then(
        (result) => {
          // The DTO is read once, by the app-wide readers; `remoteAddFlow` only
          // decides which sentence those readings become.
          const notice = afterAddFetchNotice(fetchReportLines(result, t), fetchIsComplete(result), name, t);
          if (notice.ok) {
            message.success(notice.headline);
            return;
          }
          // The add-success toast above already happened; this notice only
          // corrects the *fetch* half. The remote stays added either way —
          // D52④ forbids rolling a successful config write back because an
          // optional network read refused.
          reportProblemNotice(notice);
          // No `offerCredentialLoginForFailed` here, unlike the app-wide fetch
          // paths: opening the credential dialog takes over the single dialog
          // slot (uiStore.ts:112-116) and unmounts this dialog mid-report, and
          // its retry would have to re-add the remote this dialog just added.
          // An auth refusal still gets a fix path — the notice stays until
          // dismissed (duration 0) and the status-bar Fetch runs the full
          // auth-offer flow (gitMenuOps.ts:46).
        },
        (failure: unknown) => {
          const key = messageKeyOf(failure);
          reportProblemNotice(afterAddFetchErrorNotice(name, key, t));
        },
      )
      .finally(() => {
        setFetchingName(null);
        if (repoId) void refreshRepoState(repoId);
      });
  };

  const reportProblemNotice = (notice: AfterAddFetchProblem) => {
    notification.warning({
      message: notice.headline,
      // Multi-line the same way `reportFetch` does (fetchOps.tsx:85): one
      // detail renders bare, several become stacked lines.
      description:
        notice.details.length > 1
          ? notice.details.map((line, index) => <div key={index}>{line}</div>)
          : notice.details[0],
      duration: AFTER_ADD_PROBLEM_NOTICE_SECONDS,
    });
  };

  const addRemote = async () => {
    if (!repoId || busy) return;
    const invalid = validateRefName(draft.name);
    if (invalid) {
      setError(t(invalid));
      return;
    }
    if (!draft.url.trim()) {
      setError(t('remotes.urlRequired'));
      return;
    }
    setBusy(true);
    setError(null);
    const addedName = draft.name.trim();
    const fetchAfter = fetchAfterAdd;
    try {
      await api.dispatch({
        type: 'addRemote',
        repoId,
        remote: { name: addedName, url: draft.url.trim() },
      });
      // Split announcement, part one: the config write succeeded, and that
      // sentence fires before anything network-side can fail (D52④).
      message.success(t('remotes.added', { name: addedName }));
      setDraft({ name: '', url: '' });
      setFetchAfterAdd(false);
      await afterMutation();
      if (fetchAfter) fetchNewRemote(addedName);
    } catch (failure) {
      setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
    } finally {
      setBusy(false);
    }
  };

  const renameRemote = async () => {
    if (!repoId || !editing || busy) return;
    const invalid = validateRefName(editing.name);
    if (invalid) {
      setError(t(invalid));
      return;
    }
    if (editing.name.trim() === editing.old) {
      setEditing(null);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api.dispatch({ type: 'renameRemote', repoId, old: editing.old, new: editing.name.trim() });
      message.success(t('remotes.renamed', { name: editing.name.trim() }));
      setEditing(null);
      await afterMutation();
    } catch (failure) {
      setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
    } finally {
      setBusy(false);
    }
  };

  const saveRemoteUrl = async () => {
    if (!repoId || !urlEdit || busy) return;
    const url = urlEdit.url.trim();
    if (!url) {
      setError(t('remotes.urlRequired'));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api.dispatch({ type: 'setRemoteUrl', repoId, name: urlEdit.name, url });
      message.success(t('remotes.urlSaved', { name: urlEdit.name }));
      setUrlEdit(null);
      await afterMutation();
    } catch (failure) {
      setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
    } finally {
      setBusy(false);
    }
  };

  const removeRemote = (remote: RemoteEntryDto) => {
    if (!repoId) return;
    modal.confirm({
      // Shared builder with the log pane (`lib/remoteOps`); the raw URL the old
      // dialog showed as its body carried none of the config-sweep disclosure.
      ...removeRemoteConfirmCopy(t, { name: remote.name }),
      onOk: async () => {
        try {
          await api.dispatch({ type: 'removeRemote', repoId, name: remote.name });
          message.success(t('remotes.removed', { name: remote.name }));
          await afterMutation();
        } catch (failure) {
          setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
        }
      },
    });
  };

  /**
   * Row navigation for the remote list (DESIGN.md 2.12.8). The index is the
   * `remotes` index directly: when rows render, the grid's children are only
   * rows (the empty hint renders in place of the grid, not inside it), so no
   * header offset exists and the mapping stays the identity.
   *
   * No `onActivate`: a remote row's only verbs are rename/URL edits that write
   * and a destructive remove, and DESIGN.md 2.12.1 keeps all of them behind an
   * explicit click (remove additionally behind `modal.confirm`). Enter on a
   * highlighted row therefore stays silent — a keyboard user must never be one
   * Enter away from deleting a remote they only wanted to look at — and the
   * hook lets the keystroke bubble instead of swallowing it.
   */
  const nav = useListNav({
    count: remotes.length,
    // The first frame lists nothing; stepping through an empty or reloading
    // grid has no destination to stop on. The container stays focusable so the
    // Tab order does not shift mid-load.
    disabled: loading,
  });

  return (
    <Modal
      open={open}
      title={t('remotes.title')}
      onCancel={onClose}
      footer={null}
      width={560}
      destroyOnHidden
    >
      <DialogBody onSubmit={() => void addRemote()}>
        {remotes.length === 0 && !loading ? (
          <div className="ag-dialog-hint">{t('remotes.empty')}</div>
        ) : (
          <div
            className="ag-remote-list"
            role="grid"
            aria-label={t('remotes.title')}
            aria-busy={loading}
            // The hook expresses "this row has no Enter verb" by letting Enter
            // bubble; DialogBody reads a bubbled Enter as submit-add-remote, so
            // the list has to opt its subtree out or walking the list would
            // fire the add form's validation at every step.
            data-enter-skip
            {...nav.containerProps}
          >
            {remotes.map((remote, index) => (
              <div
                key={remote.name}
                role="row"
                className={`ag-remote-manage-item${nav.isActive(index) ? ' is-active' : ''}`}
                {...nav.rowProps(index)}
              >
                <div className="ag-remote-manage-cell" role="gridcell">
                  <div className="ag-remote-manage-row">
                    {editing?.old === remote.name ? (
                      <Input
                        size="small"
                        autoFocus
                        value={editing.name}
                        onChange={(event) => setEditing({ old: remote.name, name: event.target.value })}
                        spellCheck={false}
                      />
                    ) : (
                      <span className="ag-remote-manage-name">{remote.name}</span>
                    )}
                    {/* Engine-masked (DESIGN.md 4.10): this is the only URL form the
                        UI ever receives, so both the label and the tooltip are safe. */}
                    <span className="ag-remote-manage-url" title={remote.url}>
                      {remote.url}
                    </span>
                    {editing?.old === remote.name ? (
                      <>
                        <Button size="small" type="primary" onClick={() => void renameRemote()} disabled={busy}>
                          {t('remotes.save')}
                        </Button>
                        <Button size="small" onClick={() => setEditing(null)}>
                          {t('context.cancel')}
                        </Button>
                      </>
                    ) : (
                      <>
                        <Button
                          size="small"
                          type="text"
                          icon={<LinkOutlined />}
                          aria-label={t('remotes.editUrl')}
                          title={t('remotes.editUrl')}
                          onClick={() => setUrlEdit({ name: remote.name, url: '' })}
                        />
                        <Button
                          size="small"
                          type="text"
                          icon={<EditOutlined />}
                          aria-label={t('remotes.rename')}
                          title={t('remotes.rename')}
                          onClick={() => setEditing({ old: remote.name, name: remote.name })}
                        />
                        <Button
                          size="small"
                          type="text"
                          danger
                          icon={<DeleteOutlined />}
                          aria-label={t('remotes.remove')}
                          title={t('remotes.remove')}
                          onClick={() => removeRemote(remote)}
                        />
                      </>
                    )}
                  </div>
                  {remote.credentialsEmbedded && (
                    <p className="ag-dialog-warning ag-remote-manage-warn">
                      {t('remotes.credentialsWarning')}
                    </p>
                  )}
                  {urlEdit?.name === remote.name && (
                    <div className="ag-remote-url-edit">
                      <Input
                        size="small"
                        autoFocus
                        value={urlEdit.url}
                        placeholder={remote.url}
                        onChange={(event) => setUrlEdit({ name: remote.name, url: event.target.value })}
                        onPressEnter={() => void saveRemoteUrl()}
                        spellCheck={false}
                      />
                      <Button
                        size="small"
                        type="primary"
                        disabled={busy || !urlEdit.url.trim()}
                        onClick={() => void saveRemoteUrl()}
                      >
                        {t('remotes.save')}
                      </Button>
                      <Button size="small" onClick={() => setUrlEdit(null)}>
                        {t('context.cancel')}
                      </Button>
                    </div>
                  )}
                </div>
              </div>
            ))}
          </div>
        )}

        <div className="ag-divider" role="separator" />

        <Field label={t('remotes.addTitle')} hint={t('remotes.addHint')}>
          <div className="ag-remote-add-row">
            <Input
              size="small"
              value={draft.name}
              onChange={(event) => setDraft({ ...draft, name: event.target.value })}
              placeholder={t('remotes.nameExample')}
              spellCheck={false}
            />
            <Input
              size="small"
              value={draft.url}
              onChange={(event) => setDraft({ ...draft, url: event.target.value })}
              placeholder={t('remotes.urlPlaceholder')}
              spellCheck={false}
            />
            <Button
              size="small"
              type="primary"
              icon={<PlusOutlined />}
              onClick={() => void addRemote()}
              loading={busy}
            >
              {t('remotes.add')}
            </Button>
          </div>
          {/* The in-progress state for the optional fetch (D52④): a transient
              toast would expire before a slow fetch ends, and a `busy`-style
              modal lock would make the network call look like it must be
              waited for. A quiet inline Spin on the row that started it says
              "running" without holding the dialog open — closing it lets the
              fetch finish in the background and still report. The Spin idiom
              is PushDialog's auto-recovery line (PushDialog.tsx:550). */}
          {fetchingName ? (
            <div className="ag-settings-inline" role="status">
              <Spin size="small" />
              <span>{t('remotes.fetching', { name: fetchingName })}</span>
            </div>
          ) : null}
          <OptionRow
            checked={fetchAfterAdd}
            label={t('remotes.fetchAfterAdd')}
            description={t('remotes.fetchAfterAddDesc')}
            onToggle={setFetchAfterAdd}
          />
        </Field>

        <DialogError text={error} />
      </DialogBody>
    </Modal>
  );
}
