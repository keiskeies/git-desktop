import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { App as AntApp, Button, Select, Spin } from 'antd';
import { EditOutlined, LeftOutlined, ReloadOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type {
  EditFinalNewlineDto,
  EditTerminatorDto,
  WorktreeFileReadDto,
  WorktreeFileSaveDto,
} from '../../api/types';
import { api } from '../../api/commands';
import { useEditorStore } from '../../store/editorStore';
import { formatSize } from '../../lib/diffLayout';
import { messageDetailOf, messageKeyOf, refreshRepoState } from '../../lib/repoOps';
import { offerRecovery } from '../../lib/recoveryOps';
import { displayShortcut } from '../../lib/platform';
import { useExternalEditor } from '../../lib/openEditor';
import { DialogError } from '../common/DialogForm';
import { Kbd } from '../common/Ui';
import {
  documentAfterSave,
  documentOf,
  editorSaveBlock,
  factChipText,
  factChips,
  FINAL_NEWLINE_KEEP,
  panelNotices,
  refusalActions,
  refusalCopy,
  saveFaultStep,
  saveFileShortcut,
  saveWouldChangeDisk,
  savedNotice,
  submittedBody,
  textareaEquivalent,
  utf8Length,
  type EditDocument,
  type EditFacts,
  type RefusalCopy,
  type RefusalStep,
} from '../../lib/inlineEdit';

export interface InlineEditSurfaceProps {
  /** The diff tab this editor belongs to — the key the store and the close guard use. */
  tabId: string;
  repoId: string;
  /** Engine-canonical path, exactly as the diff tab carries it. */
  path: string;
  /**
   * Whether this panel is the one the user is looking at. The owner keeps every open
   * editor **mounted** and hides the inactive ones, because an editor that loses its
   * text when the user glances at another tab is a data-loss path wearing a tab
   * switch — while the store would still report it dirty, so the close guard would
   * ask about text that has already gone. The prop therefore drives only the initial
   * focus and the `hidden` attribute; it never gates the read.
   */
  visible: boolean;
  /**
   * Put this panel away (the ← button or Esc). Already confirmed: this component asks
   * for itself before calling it when the text is unsaved ({@link hide}), so the
   * caller can close unconditionally. It is still the caller's decision — the tab
   * topology belongs to the owner, and `lib/editGuard` is the single door for closes
   * that destroy a tab.
   */
  onClose: () => void;
}

/** What the read lane answered. Four states because "no document" has three causes. */
type ReadState =
  | { phase: 'loading' }
  | { phase: 'ready'; doc: EditDocument }
  /** A refusal carries no document, so its sentence and step are the whole panel. */
  | { phase: 'refused'; reason: Extract<WorktreeFileReadDto, { type: 'refuse' }>['reason'] }
  /**
   * An engine fault on the read lane (`ApiError`, not a refusal DTO): the panel has
   * no document and no refusal to explain itself with, so it shows the engine's own
   * words plus the detail, and offers the one action it can honestly take — read
   * again.
   */
  | { phase: 'fault'; messageKey: string; detail: string | null };

/** A save that did not write, kept apart from the read's own failure. */
interface SaveFault {
  messageKey: string;
  /** Copy key naming the next step, when the refusal has one (`refusalCopy`). */
  stepKey: string | null;
  step: RefusalStep;
  /** Engine detail, present only on the `ApiError` arm; a refusal DTO has none. */
  detail?: string | null;
}

/**
 * Edit one working-tree file in place, inside its diff tab (DESIGN.md 2.3 row ⑨
 * 「✎ 编辑 | 在 diff 中内联编辑（不支持则回退外部编辑器）」).
 *
 * The whole panel follows from one sentence: **a save writes the bytes the user read,
 * plus only the change they asked for.** Everything here is a consequence:
 *
 * - The read is a tagged union, so "nothing to edit" is a state rather than an empty
 *   textarea. A file the editor cannot open says so and offers the external editor —
 *   row ⑨'s fallback — because an empty textarea over unread bytes invites a save that
 *   replaces content nobody was ever shown.
 * - A textarea silently rewrites CR and CRLF to LF (measured, `lib/inlineEdit
 *   .textareaEquivalent`), so the two decisions the widget structurally cannot carry
 *   become two named controls, and the consequence is stated above them
 *   (`panelNotices`) rather than discovered in the diff afterwards.
 * - Only `dirty` and `saving` reach the store. The text stays here — the store that
 *   owns the close decision must not hold a second copy of the screen — and so does
 *   the staleness token, because the token addresses *this* read.
 * - No number lives here. The inline budget reaches this copy inside the engine's own
 *   `too_large` answer, the facts row is `lib/inlineEdit.factChips`, and the one live
 *   figure is a UTF-8 estimate that decorates and never gates.
 */
export function InlineEditSurface(props: InlineEditSurfaceProps) {
  const { tabId, repoId, path, visible, onClose } = props;
  const { t } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const openExternal = useExternalEditor();

  const [read, setRead] = useState<ReadState>({ phase: 'loading' });
  const [text, setText] = useState('');
  const [facts, setFacts] = useState<EditFacts | null>(null);
  const [saving, setSaving] = useState(false);
  const [saveFault, setSaveFault] = useState<SaveFault | null>(null);
  // A reload is its own read, so it needs its own trigger. Deliberately *not* the
  // `ag:diff-refresh` event the diff listens to: refreshing the diff must never pull
  // the file out from under the text the user is typing. The staleness token is what
  // handles a disk change — by refusing the write and offering a reload as the answer.
  const [reloadNonce, setReloadNonce] = useState(0);

  // Independent in-flight guards. A read that answers after a newer one started must
  // not overwrite it, and must not resurrect a document the user has since edited.
  // This is not theoretical: React's development double-mount fires the effect twice,
  // and without a token the two answers land in whichever order the platform returns
  // them.
  const readSeq = useRef(0);
  const saveSeq = useRef(0);
  const areaRef = useRef<HTMLTextAreaElement | null>(null);

  const doc = read.phase === 'ready' ? read.doc : null;
  const panelFacts = facts ?? doc?.facts ?? null;

  /* --------------------------------------------------------------- read ---- */

  useEffect(() => {
    const seq = readSeq.current + 1;
    readSeq.current = seq;
    setRead({ phase: 'loading' });
    // Every read retires the previous panel's decisions: the text, the two controls
    // and any refusal all describe bytes that are about to be replaced.
    setText('');
    setFacts(null);
    setSaveFault(null);
    if (!repoId || !path) {
      // Nothing to dispatch. Reported rather than left as a spinner that never ends:
      // 「still reading」 would be a lie, and an empty textarea would be worse.
      setRead({ phase: 'refused', reason: { type: 'not_file' } });
      return;
    }
    void api
      .repoReadFile(repoId, path)
      .then((answer: WorktreeFileReadDto) => {
        if (readSeq.current !== seq) return;
        if (answer.type === 'refuse') {
          setRead({ phase: 'refused', reason: answer.reason });
          return;
        }
        // Switched on the tag here rather than on `documentOf`'s null, because the null
        // does not narrow the answer for the compiler — and the refusal reason is the
        // panel's next sentence, so the tag has to be in the code either way.
        const next = documentOf(answer);
        if (!next) return;
        setRead({ phase: 'ready', doc: next });
        // The *baseline*, not the raw body: the widget would normalize the breaks on
        // assignment anyway, and comparing the raw CRLF body against what it holds
        // would open every Windows file marked unsaved.
        setText(next.baseline);
        setFacts(next.facts);
      })
      .catch((error: unknown) => {
        if (readSeq.current !== seq) return;
        const messageKey = messageKeyOf(error);
        const detail = messageDetailOf(error);
        // The panel is always the reporter, because 「still reading」 would be a lie and
        // an empty textarea over unread bytes is worse than a sentence.
        setRead({ phase: 'fault', messageKey, detail });
        // Additive, not either/or: the dialog appears only when the engine attached an
        // action it can actually run for this failure (trusting the repository is the
        // realistic one on a read), which the panel's own sentence cannot offer. It
        // does not replace the sentence, so a failure the engine cannot fix still
        // reaches the user in the engine's own words.
        offerRecovery(error, { repoId });
      });
  }, [tabId, repoId, path, reloadNonce]);

  /* ------------------------------------------------------------- derived --- */

  const dirty = doc !== null && !textareaEquivalent(doc.baseline, text);
  const willChangeDisk =
    doc !== null &&
    panelFacts !== null &&
    saveWouldChangeDisk({
      exists: doc.exists,
      eol: panelFacts.eol,
      finalNewlineFlag: doc.finalNewlineFlag,
      facts: panelFacts,
    });
  // The store's own entry answers "is this panel open": a panel the store has
  // forgotten must not save either, and a selector (not `getState()` at render time)
  // is what makes the answer react when the entry goes away.
  const open = useEditorStore((state) => Boolean(state.editors[tabId]));

  const blockKey = editorSaveBlock({
    loaded: doc !== null,
    dirty,
    willChangeDisk,
    busy: saving || read.phase === 'loading',
    open,
    repo: repoId !== '',
  });
  const canSave = blockKey === null;

  const notices = useMemo(() => {
    if (!doc || !panelFacts) return [];
    return panelNotices({ eol: panelFacts.eol, finalNewlineFlag: doc.finalNewlineFlag, facts: panelFacts });
  }, [doc, panelFacts]);

  const chips = useMemo(() => {
    if (!doc || !panelFacts) return [];
    return factChips({
      eol: panelFacts.eol,
      lineCount: doc.lineCount,
      bom: panelFacts.bom,
      // `null` is the absent file's honest answer: no size, so no size row
      // (`factChips` drops it) rather than a 0 that claims an empty file exists.
      bytes: doc.diskBytes,
      exists: doc.exists,
      dirty,
    });
  }, [doc, panelFacts, dirty]);

  /**
   * The pending write's size, shown only while the text differs from the file.
   *
   * The facts row already states the file's own size, so the pair is what makes an
   * oversized paste legible *before* the engine refuses the save. Estimated from the
   * submitted body — the same string handed to the write lane, so a pasted BOM is
   * priced the way it will be written. Never a gate: the number that decides anything
   * is the engine's `LARGE_FILE_BYTES`, which arrives inside the `too_large` refusal.
   */
  const pendingSize = useMemo(() => {
    if (!dirty || panelFacts === null) return null;
    const bytes = utf8Length(submittedBody(text));
    return formatSize(bytes) ?? String(bytes);
  }, [dirty, panelFacts, text]);

  /* --------------------------------------------------- store bookkeeping --- */

  useEffect(() => {
    useEditorStore.getState().setDirty(tabId, dirty);
  }, [tabId, dirty]);

  useEffect(() => {
    useEditorStore.getState().setSaving(tabId, saving);
  }, [tabId, saving]);

  // Focus once per file, and only for the panel the user is actually looking at: the
  // hidden ones are read and mounted too, so without this a tab switch could move the
  // caret into a panel that is not on screen.
  const focusedFor = useRef<string | null>(null);
  useEffect(() => {
    if (!visible || read.phase !== 'ready') return;
    const key = `${tabId}|${path}`;
    if (focusedFor.current === key) return;
    focusedFor.current = key;
    areaRef.current?.focus();
  }, [visible, read.phase, tabId, path]);

  /* --------------------------------------------------------------- write --- */

  /** Reload after confirming, because the reload replaces text the disk may not have. */
  const requestReload = useCallback(() => {
    if (!dirty) {
      setReloadNonce((value) => value + 1);
      return;
    }
    modal.confirm({
      title: t('inlineEdit.reloadTitle'),
      content: t('inlineEdit.reloadBody'),
      okText: t('inlineEdit.reloadOk'),
      cancelText: t('context.cancel'),
      // The reload is the answer to a staleness refusal, so the safe-looking answer is
      // Cancel: the editor may hold the better version and the file on disk is
      // unharmed either way. Discarding local work is the affirmative, dangerous one.
      okButtonProps: { danger: true },
      onOk: () => setReloadNonce((value) => value + 1),
    });
  }, [dirty, modal, t]);

  const runSave = useCallback(async (): Promise<void> => {
    if (!doc || !panelFacts) return;
    if (blockKey !== null) return;
    const seq = saveSeq.current + 1;
    saveSeq.current = seq;
    setSaving(true);
    setSaveFault(null);
    const body = submittedBody(text);
    try {
      const answer: WorktreeFileSaveDto = await api.repoSaveFile(repoId, doc.path, {
        text: body,
        terminator: panelFacts.terminator,
        finalNewline: panelFacts.finalNewline,
        // A read fact submitted back verbatim, never a choice: `bom` is what keeps a
        // mark the file has and refuses to invent one it does not.
        bom: panelFacts.bom,
        // Only consulted when a `preserve` policy has to invent a break for text that
        // carries none — still a fact about the file rather than an opinion.
        eol: panelFacts.eol,
        token: doc.token,
      });
      if (saveSeq.current !== seq) return;
      if (answer.type === 'refuse') {
        const copy = refusalCopy(answer.reason);
        setSaveFault({ messageKey: copy.messageKey, stepKey: copy.stepKey, step: copy.step });
        return;
      }
      const next = documentAfterSave(doc, answer, body);
      setRead({ phase: 'ready', doc: next });
      setFacts(next.facts);
      // `setText` is deliberately absent: the widget already shows these characters,
      // and rewriting them would move a caret the user may have moved during the save.
      message.success(savedNotice(answer, (key, options) => t(key, options)));
      // A worktree write invalidates the Changes list, the status bar and the open
      // diff, so it goes through the one refresh path every other mutation uses. Not
      // awaited: the write is finished, and a slow branch refresh must not hold the
      // panel in its busy state (nor make an unmount during the refresh a rejection).
      void refreshRepoState(repoId, { log: false });
    } catch (error: unknown) {
      if (saveSeq.current !== seq) return;
      // The dialog takes over only when the engine attached an action it can run. The
      // retry is a thunk through `runSaveRef` because the recovery must re-run *this*
      // render's save — the one holding the text as it is now — and `runSave` cannot
      // name itself inside its own definition.
      if (offerRecovery(error, { repoId, retry: () => runSaveRef.current() })) return;
      const key = messageKeyOf(error);
      setSaveFault({ messageKey: key, stepKey: null, step: saveFaultStep(key), detail: messageDetailOf(error) });
    } finally {
      if (saveSeq.current === seq) setSaving(false);
    }
  }, [blockKey, doc, message, panelFacts, repoId, t, text]);

  // Declared before `runSave`'s definition is evaluated but assigned after it, so the
  // thunk above always sees the newest closure.
  const runSaveRef = useRef<() => Promise<void>>(runSave);
  runSaveRef.current = runSave;

  /** Leave the panel, asking first when there is text the disk does not have. */
  const hide = useCallback(() => {
    if (!dirty) {
      onClose();
      return;
    }
    modal.confirm({
      title: t('inlineEdit.discardTitle'),
      content: t('inlineEdit.discardBody'),
      okText: t('inlineEdit.discardOk'),
      cancelText: t('context.cancel'),
      okButtonProps: { danger: true },
      onOk: onClose,
    });
  }, [dirty, modal, onClose, t]);

  /* ------------------------------------------------------------ keyboard --- */

  // Ctrl+S is `scope: 'component'` in `lib/shortcuts.ts` — owned by this textarea — and
  // Esc means "put this panel away" only while the caret is in it. `stopPropagation` is
  // what makes that scope real: the App-level chord handler otherwise sees the same key
  // press and closes the tab underneath. `isComposing` is the guard the table's comment
  // names: during an IME composition the keystrokes belong to the input method, and a
  // save or a close fired from them writes or discards half-entered text.
  const onKeyDown = useCallback(
    (event: KeyboardEvent<HTMLTextAreaElement>) => {
      if (event.nativeEvent.isComposing) return;
      const isSave =
        (event.ctrlKey || event.metaKey) && !event.shiftKey && !event.altKey && event.key.toLowerCase() === 's';
      if (isSave) {
        event.preventDefault();
        event.stopPropagation();
        void runSave();
        return;
      }
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        hide();
      }
    },
    [runSave, hide]
  );

  /* ---------------------------------------------------------------- copy --- */

  const terminatorOptions = useMemo(
    () => [
      { value: 'preserve' satisfies EditTerminatorDto, label: t('inlineEdit.terminatorKeep') },
      { value: 'lf' satisfies EditTerminatorDto, label: t('inlineEdit.terminatorLf') },
      { value: 'crlf' satisfies EditTerminatorDto, label: t('inlineEdit.terminatorCrlf') },
    ],
    [t]
  );
  const finalNewlineOptions = useMemo(
    () => [
      // Seeded at `preserve` rather than at the file's own flag: see
      // `FINAL_NEWLINE_KEEP` for why「按输入保留」must not eat a deleted Return.
      { value: FINAL_NEWLINE_KEEP, label: t('inlineEdit.finalNewlineKeep') },
      { value: 'add' satisfies EditFinalNewlineDto, label: t('inlineEdit.finalNewlineAdd') },
      { value: 'remove' satisfies EditFinalNewlineDto, label: t('inlineEdit.finalNewlineRemove') },
    ],
    [t]
  );

  const readRefusal = read.phase === 'refused' ? refusalCopy(read.reason) : null;
  // `refusalActions` gates the external lane on dirtiness: the tool opens the **file**,
  // so offering it while unsaved text is on screen would be an offer to discard it
  // without saying so. The save-side fault is described by the same shape, so the same
  // gate is reused rather than a second copy of the rule.
  const readActions = readRefusal ? refusalActions(readRefusal, dirty) : { external: false, reload: false };
  const saveCopy: RefusalCopy | null = saveFault
    ? { messageKey: saveFault.messageKey, stepKey: saveFault.stepKey, step: saveFault.step, options: null }
    : null;
  const saveActions = saveCopy ? refusalActions(saveCopy, dirty) : { external: false, reload: false };
  const chord = saveFileShortcut();

  /* -------------------------------------------------------------- render --- */

  return (
    <div
      className={`ag-inline-edit ${read.phase === 'loading' ? 'is-loading' : ''} ${dirty ? 'is-dirty' : ''}`}
      // The owner hides inactive editors rather than unmounting them (see
      // `visible`). The attribute is set here because the panel's own `display: flex`
      // outranks the UA rule for `[hidden]`, which `styles/inline-edit.css` restores.
      hidden={!visible}
    >
      <div className="ag-inline-edit-bar">
        <div className="ag-inline-edit-facts">
          {chips.map((chip) => (
            <span key={chip.labelKey} className="ag-inline-edit-fact">
              <span className="ag-inline-edit-fact-label">{`${t(chip.labelKey)}:`}</span>{' '}
              <span className="ag-inline-edit-fact-value">{factChipText(chip, (key) => t(key))}</span>
            </span>
          ))}
        </div>
        <div className="ag-inline-edit-bar-actions">
          <Button
            size="small"
            icon={<EditOutlined />}
            // Offered from an editable panel too: row ⑨'s fallback is not only for
            // refusals, and the external tool's line numbers are a reason to want one's
            // own editor for a file this panel *can* open. Disabled while the text is
            // unsaved because the tool lane opens the file on disk — the button would
            // otherwise be an offer to ignore what is on screen, and a disabled control
            // says why in its own title.
            disabled={dirty}
            title={dirty ? t('inlineEdit.dirty') : t('inlineEdit.externalHint')}
            onClick={() => openExternal(repoId, path)}
          >
            {t('context.openEditor')}
          </Button>
          <Button
            size="small"
            icon={<ReloadOutlined />}
            disabled={read.phase === 'loading' || saving}
            title={t('inlineEdit.reload')}
            aria-label={t('inlineEdit.reload')}
            onClick={requestReload}
          />
          <Button
            size="small"
            icon={<LeftOutlined />}
            disabled={saving}
            // Named for where it goes rather than for the glyph: the tab stays open and
            // the diff comes back, which is not what 「Close」 means in this strip.
            title={t('inlineEdit.hide')}
            aria-label={t('inlineEdit.hide')}
            onClick={hide}
          />
        </div>
      </div>

      {read.phase === 'loading' ? (
        <div className="ag-inline-edit-hint">
          <Spin size="small" />
          <span>{t('inlineEdit.loading')}</span>
        </div>
      ) : null}

      {read.phase === 'fault' ? (
        <div className="ag-inline-edit-error">
          <DialogError text={t(read.messageKey, { defaultValue: read.messageKey })} detail={read.detail} />
          <div className="ag-inline-edit-hint">
            <Button size="small" icon={<ReloadOutlined />} onClick={() => setReloadNonce((value) => value + 1)}>
              {t('inlineEdit.retry')}
            </Button>
          </div>
        </div>
      ) : null}

      {readRefusal ? (
        <div className="ag-inline-edit-error">
          <DialogError text={t(readRefusal.messageKey, readRefusal.options ?? {})} detail={null} />
          <div className="ag-inline-edit-hint">
            {readRefusal.stepKey ? <span>{t(readRefusal.stepKey)}</span> : null}
            {readActions.external ? (
              <Button size="small" onClick={() => openExternal(repoId, path)}>
                {t('context.openEditor')}
              </Button>
            ) : null}
            {readActions.reload ? (
              <Button size="small" onClick={requestReload}>
                {t('inlineEdit.reload')}
              </Button>
            ) : null}
          </div>
        </div>
      ) : null}

      {doc && panelFacts ? (
        <>
          <div className="ag-inline-edit-hint">{doc.exists ? t('inlineEdit.hint') : t('inlineEdit.createHint')}</div>

          {notices.length > 0 ? (
            <div className="ag-inline-edit-notices">
              {notices.map((key) => (
                <div key={key} className="ag-inline-edit-notice">
                  {t(key)}
                </div>
              ))}
            </div>
          ) : null}

          <textarea
            ref={areaRef}
            className="ag-inline-edit-area"
            value={text}
            aria-label={t('inlineEdit.title')}
            spellCheck={false}
            // The promise of this widget is that it changes nothing about the bytes, so
            // no help feature that rewrites them is welcome — including the ones a
            // mobile-oriented attribute turns on by default.
            autoCapitalize="off"
            autoCorrect="off"
            disabled={read.phase === 'loading' || saving}
            onChange={(event) => setText(event.target.value)}
            onKeyDown={onKeyDown}
          />

          <div className="ag-inline-edit-controls">
            <div className="ag-inline-edit-control">
              <span className="ag-inline-edit-control-label">{t('inlineEdit.terminatorLabel')}</span>
              <Select
                size="small"
                value={panelFacts.terminator}
                options={terminatorOptions}
                disabled={saving}
                onChange={(value: EditTerminatorDto) => setFacts({ ...panelFacts, terminator: value })}
              />
            </div>
            <div className="ag-inline-edit-control">
              <span className="ag-inline-edit-control-label">{t('inlineEdit.finalNewlineLabel')}</span>
              <Select
                size="small"
                value={panelFacts.finalNewline}
                options={finalNewlineOptions}
                disabled={saving}
                onChange={(value: EditFinalNewlineDto) => setFacts({ ...panelFacts, finalNewline: value })}
              />
            </div>
            {panelFacts.bom ? (
              <div className="ag-inline-edit-control">
                <span className="ag-inline-edit-control-label">{t('inlineEdit.factBom')}</span>
                <div className="ag-inline-edit-control-note">{t('inlineEdit.bomHint')}</div>
              </div>
            ) : null}
          </div>

          {saveFault ? (
            <div className="ag-inline-edit-error">
              <DialogError text={t(saveFault.messageKey, { defaultValue: saveFault.messageKey })} detail={saveFault.detail} />
              <div className="ag-inline-edit-hint">
                {saveCopy?.stepKey ? <span>{t(saveCopy.stepKey)}</span> : null}
                {saveActions.reload ? (
                  <Button size="small" onClick={requestReload}>
                    {t('inlineEdit.reload')}
                  </Button>
                ) : null}
                {saveActions.external ? (
                  <Button size="small" onClick={() => openExternal(repoId, path)}>
                    {t('context.openEditor')}
                  </Button>
                ) : null}
              </div>
            </div>
          ) : null}

          <div className="ag-inline-edit-footer">
            {dirty ? <span className="ag-inline-edit-dirty">{t('inlineEdit.dirty')}</span> : null}
            {pendingSize ? (
              <span className="ag-inline-edit-size">{t('inlineEdit.pendingSize', { size: pendingSize })}</span>
            ) : null}
            {/* A disabled control must say why, and a tooltip on a disabled button is
                not reliably reachable here — so the reason is rendered where the user is
                already looking, in the tier the CSS gives to explanations. */}
            {blockKey ? <span className="ag-inline-edit-hint">{t(blockKey)}</span> : null}
            {/* The chord rides the button's own tooltip, in the same slot
                `IconButton` uses for a shortcut — and only while the button works, so
                the tooltip never advertises a key that does nothing (the rule
                `SHORTCUTS` states for every row). */}
            <Button
              type="primary"
              size="small"
              disabled={!canSave}
              loading={saving}
              title={blockKey ? t(blockKey) : t('inlineEdit.save')}
              onClick={() => void runSave()}
            >
              {t('inlineEdit.save')}
              {chord && !blockKey ? <Kbd>{displayShortcut(chord)}</Kbd> : null}
            </Button>
          </div>
        </>
      ) : null}
    </div>
  );
}
