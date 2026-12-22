import { useCallback, useEffect, useRef, useState } from 'react';
import { App as AntApp, Button, Input, Modal } from 'antd';
import { useTranslation } from 'react-i18next';
import { api } from '../../api/commands';
import type { IgnoreFileDto } from '../../api/types';
import { useAppStore } from '../../store/appStore';
import { messageDetailOf, messageKeyOf, refreshRepoState } from '../../lib/repoOps';
import { offerRecovery } from '../../lib/recoveryOps';
import { DialogError } from '../common/DialogForm';

export interface IgnoreFileDialogProps {
  open: boolean;
  /** One of the engine's address forms (`lib/ignoreAddress` routes to them). */
  address: string;
  /** The ignored path this editor was opened from, shown as its reason for being. */
  originPath?: string | null;
  onClose: () => void;
}

/**
 * A failure note shown by this dialog.
 *
 * Same shape as `ApplyPatchDialog`'s: the refusals this dialog can hit (the
 * staleness refusal names the file, the untrusted-repository refusal rides
 * with a recovery action) lose half their usefulness without the engine's
 * `ApiError.context`, so the detail travels with the key.
 */
interface ErrorNote {
  key: string;
  detail: string | null;
}

/** What a read answered, kept with the text it was read into: Save echoes this
 *  token and the dirty check compares against this body, so neither can be
 *  computed against a file state the editor is no longer showing. */
interface LoadedState {
  address: string;
  exists: boolean;
  body: string;
  token: string | null;
}

const failureNote = (failure: unknown): ErrorNote => ({
  key: messageKeyOf(failure),
  detail: messageDetailOf(failure),
});

/**
 * Text-area height, in rows.
 *
 * The floor keeps an absent file — the create case — an editable target rather
 * than a one-line input. The ceiling stops the text area filling the dialog
 * beyond what the smallest supported window can hold: the arithmetic (window
 * `minHeight`, the dialog's own chrome, and the `--ag-leading-ui` line box owned
 * by `.ag-ignore-textarea` in app.css) is written out there once, because the
 * line box is a CSS fact and repeating its measurement here would create a
 * second source of truth that silently lies the day the font changes.
 */
const TEXT_ROWS_MIN = 12;
const TEXT_ROWS_MAX = 22;

/**
 * The ignore-file body editor (DESIGN.md 2.11.1 「编辑入口」, gap ④).
 *
 * The append lanes ("Add to .gitignore") can grow a file but never fix a wrong
 * rule, remove a stale one, or explain what the file already says — and the
 * ignored-files list only *names* rules. This dialog is the read/write half.
 *
 * Two engine contracts shape the whole interaction. The staleness token means
 * a save can be refused because the file moved under the editor; the honest
 * answer is a Reload affordance (engine copy says reload, the button does),
 * never a silent overwrite. And the whole-file replace the engine performs is
 * verbatim — so what the user typed is what lands, comments and line endings
 * included, and this side never re-serialises the body.
 */
export function IgnoreFileDialog({ open, address, originPath, onClose }: IgnoreFileDialogProps) {
  const { t } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const [text, setText] = useState('');
  const [loaded, setLoaded] = useState<LoadedState | null>(null);
  const [error, setError] = useState<ErrorNote | null>(null);
  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  /** Only the newest read may write state: a slow answer about a file the
   *  user already moved on from (dialog closed, re-opened on another address)
   *  must not overwrite what is on screen — the same seq discipline
   *  `ApplyPatchDialog` uses for its preview probes. */
  const readSeq = useRef(0);

  const runRead = useCallback(
    async (target: string) => {
      if (!repoId) return;
      const seq = readSeq.current + 1;
      readSeq.current = seq;
      setLoading(true);
      setError(null);
      try {
        const dto: IgnoreFileDto = await api.dispatch({ type: 'readIgnore', repoId, address: target });
        if (readSeq.current !== seq) return;
        // The engine echoes the canonical spelling of whatever it parsed;
        // from here on the editor speaks the engine's address, not the
        // spelling the menu happened to derive.
        setLoaded({ address: dto.address, exists: dto.exists, body: dto.body, token: dto.token });
        setText(dto.body);
      } catch (failure) {
        if (readSeq.current !== seq) return;
        // A file that cannot be read is a file whose contents are unknown:
        // `loaded` stays null, which is what keeps Save unreachable. The
        // trust refusal arrives here too and carries its recovery action —
        // the failure dialog offers "Trust this repository", the same
        // affordance every other refusal gets.
        setLoaded(null);
        setText('');
        setError(failureNote(failure));
        // Without a recovery dialog — every refusal that *has* one (the
        // untrusted-repository arm) opens the failure dialog instead, with its
        // own action button — the inline note below is the only channel, and
        // the engine's sentence is the copy that explains this class of
        // failure (size caps, address shape), so it renders here.
        offerRecovery(failure);
      } finally {
        if (readSeq.current === seq) setLoading(false);
      }
    },
    [repoId],
  );

  // Read on open, not before: the dialog is lazy-mounted, and opening is the
  // moment the user asked to see this file. Re-opening on another address
  // re-reads because `address` is in the deps and the seq makes the old read
  // mute.
  useEffect(() => {
    if (!open) return;
    void runRead(address);
  }, [open, address, runRead]);

  // Reset when dismissed so a fast re-open cannot flash the previous file.
  useEffect(() => {
    if (open) return;
    readSeq.current += 1;
    setText('');
    setLoaded(null);
    setError(null);
    setLoading(false);
    setSaving(false);
  }, [open]);

  const dirty = loaded !== null && text !== loaded.body;
  // Save needs something loaded (a token to echo), something changed, and no
  // write in flight. A read failure therefore leaves Save unreachable — the
  // dialog never offers to write over contents it could not show.
  const canSave = open && Boolean(repoId) && loaded !== null && dirty && !saving && !loading;

  const save = async () => {
    if (!repoId || !loaded || !canSave) return;
    setSaving(true);
    setError(null);
    try {
      const dto = await api.dispatch({
        type: 'saveIgnore',
        repoId,
        address: loaded.address,
        body: text,
        token: loaded.token,
      });
      // The save answers with the post-write facts, new token included, so a
      // second edit saves again without another round trip.
      setLoaded({ address: dto.address, exists: dto.exists, body: dto.body, token: dto.token });
      setText(dto.body);
      message.success(t('ignoreFile.saved'));
      // `.gitignore` rules decide which paths the change list shows: the whole
      // point of editing the file is to move paths in and out of that list, so
      // the snapshot refresh is not decoration (the router re-emits too; this
      // keeps the UI honest even if the event and the call interleave).
      await refreshRepoState(repoId);
    } catch (failure) {
      const apiFailure = failureNote(failure);
      setError(apiFailure);
      // The staleness refusal is the one failure with a built-in next step:
      // the engine's own sentence ends "Reload it before saving", and Reload
      // is the button this state shows. Everything else keeps the user's text
      // and their options — an oversized edit does not become smaller by
      // reloading, and discarding the edit to obey a size limit would be the
      // dialog destroying the work it exists to keep.
    } finally {
      setSaving(false);
    }
  };

  const requestClose = () => {
    if (!dirty) {
      onClose();
      return;
    }
    modal.confirm({
      title: t('ignoreFile.discardTitle'),
      content: t('ignoreFile.discardBody'),
      okText: t('ignoreFile.discardOk'),
      okButtonProps: { danger: true },
      cancelText: t('context.cancel'),
      onOk: onClose,
    });
  };

  // The staleness refusal is the one failure with a built-in next step, and
  // the engine's sentence ends by naming it ("Reload it before saving") — but
  // reload is destructive here, because the editor may hold a better version
  // of the file than the disk does. So the button asks first, and the confirm
  // says what will be lost. Two states show the same button: a failed read
  // (nothing to lose — the editor is empty, run it straight away) and a
  // refused save (text at stake — confirm).
  const stale = error?.key === 'ignore.save.stale';

  const reload = () => {
    const target = loaded?.address ?? address;
    if (!dirty) {
      void runRead(target);
      return;
    }
    modal.confirm({
      title: t('ignoreFile.reloadTitle'),
      content: t('ignoreFile.reloadBody'),
      okText: t('ignoreFile.reloadOk'),
      okButtonProps: { danger: true },
      cancelText: t('context.cancel'),
      onOk: () => void runRead(target),
    });
  };

  return (
    <Modal
      open={open}
      title={
        <span className="ag-ignore-title">
          <span className="ag-ignore-title-action">{t('ignoreFile.title')}</span>
          {/* The address is git's own spelling of the file (engine
              `display_path`), not translatable text: rendering it as copy
              would fork a second naming of the same file per locale. */}
          <span className="ag-ignore-title-path">{loaded?.address ?? address}</span>
        </span>
      }
      onCancel={requestClose}
      width={640}
      destroyOnHidden
      footer={
        <div className="ag-patch-footer">
          {loaded && !loaded.exists ? (
            <span className="ag-ignore-create" role="status">
              {t('ignoreFile.createHint')}
            </span>
          ) : (
            <span className="ag-toolbar-spacer" />
          )}
          <Button onClick={requestClose}>{t('context.cancel')}</Button>
          <Button type="primary" loading={saving} disabled={!canSave} onClick={() => void save()}>
            {t('ignoreFile.save')}
          </Button>
        </div>
      }
    >
      {originPath && (
        <div className="ag-ignore-origin" role="status">
          {t('ignoreFile.fromRule', { path: originPath })}
        </div>
      )}
      {loading && !loaded && (
        <div className="ag-patch-note" role="status">
          {t('common.loading')}
        </div>
      )}
      {loaded && (
        <>
          <div className="ag-field-hint ag-ignore-hint">{t('ignoreFile.hint')}</div>
          <Input.TextArea
            className="ag-ignore-textarea"
            spellCheck={false}
            autoSize={{ minRows: TEXT_ROWS_MIN, maxRows: TEXT_ROWS_MAX }}
            value={text}
            onChange={(event) => setText(event.target.value)}
          />
          {dirty && (
            <div className="ag-field-hint ag-ignore-dirty" role="status">
              {t('ignoreFile.dirty')}
            </div>
          )}
        </>
      )}
      {error && (
        <div className="ag-ignore-error">
          <DialogError text={t(error.key, { defaultValue: error.key })} detail={error.detail} />
          {stale && (
            <Button size="small" className="ag-patch-fix" disabled={loading} onClick={reload}>
              {t('ignoreFile.reload')}
            </Button>
          )}
        </div>
      )}
    </Modal>
  );
}
