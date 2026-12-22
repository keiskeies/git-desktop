import { useEffect, useRef, useState } from 'react';
import { Input, Modal } from 'antd';
import { useTranslation } from 'react-i18next';
import { api, toApiError } from '../../api/commands';
import { useDiffStore } from '../../store/diffStore';
import { DialogBody, DialogError, Field } from '../common/DialogForm';

export interface BaselineDialogProps {
  open: boolean;
  repoId: string;
  path: string;
  onClose: () => void;
}

/**
 * The free-text comparison-baseline picker (DESIGN.md 2.3 「右侧 `Current
 * version` 决定对比基」, the header control's escape hatch).
 *
 * The dialog's entire job is to turn one typed string into one
 * `setWorktreeBaseline` call on the tab that opened it — the diff itself is
 * re-fetched by the tab's own read, so nothing here renders or touches a diff,
 * and the request it was opened from carries no tab id (the pick belongs to
 * whichever worktree tab is showing, which is why the tab is resolved at submit
 * time rather than captured at open).
 *
 * It deliberately offers nothing but the field: the branch/tag convenience list
 * lives in the header menu, because the menu lists refs the app already listed,
 * while this dialog is exactly for the spec no listing can enumerate — `HEAD~3`,
 * a bare oid, `v1.2^0`.
 */
export function BaselineDialog({ open, repoId, path, onClose }: BaselineDialogProps) {
  const { t } = useTranslation();
  const [spec, setSpec] = useState('');
  const [error, setError] = useState<{ text: string; detail?: string } | null>(null);
  const [busy, setBusy] = useState(false);
  // The `busy` state cannot guard the second Enter: two keydowns can reach the
  // handler before React re-renders, and both closures still read busy === false,
  // so a held key (or a double Enter) would fire two diff reads for one spec.
  // A ref flipped synchronously is what actually serialises submits.
  const inFlight = useRef(false);
  // Whether the modal is still open when the validation read lands: Escape means
  // the user withdrew the pick, and writing the baseline after that would act on
  // an intent they just cancelled.
  const openRef = useRef(open);
  openRef.current = open;

  // Reset on every open, the open-guarded-reset idiom of this app: the dialog
  // slot is persistent, so without this the previous spec and its refusal would
  // greet the user under a field they have not typed into yet.
  useEffect(() => {
    if (!open) return;
    setSpec('');
    setError(null);
    setBusy(false);
    inFlight.current = false;
  }, [open]);

  const submit = async () => {
    // An empty value disables the submit button (okButtonProps below) instead of
    // erroring: nothing has been typed yet, and scolding the user for having
    // opened the dialog is not what a refusal is for. The check stays as the
    // button's own precondition, not as a message.
    const value = spec.trim();
    if (!value || busy || inFlight.current) return;
    inFlight.current = true;
    setBusy(true);
    setError(null);
    try {
      // Ask the engine rather than pattern-guessing: `resolve_baseline`
      // (core/src/app/session.rs) is rev-parse plus a "must be a commit" check —
      // measured, a `HEAD:path` blob spec or a tree spec resolves under plain
      // rev-parse yet is refused — so any client-side validator would be a
      // second, weaker resolver that accepts specs the engine then rejects.
      // This read IS the validation, and its refusal is the message to show.
      // The trimmed spec is what gets validated AND written, so what the tab
      // stores is exactly what the engine proved.
      await api.repoDiff(repoId, path, { type: 'revspec', spec: value });
      // Withdrawn while the read was in flight (Escape, or the slot re-pointed at
      // another dialog — `uiStore.dialog` is one slot): the pick is dead, and an
      // onClose now would close whatever dialog took the slot. The success
      // answer of a validation the user stopped waiting for writes nothing.
      if (!openRef.current) return;
      const store = useDiffStore.getState();
      const tab = store.tabs.find((entry) => entry.id === store.activeTabId);
      if (!tab || tab.kind !== 'worktree' || tab.repoId !== repoId || tab.path !== path) {
        // The tab the dialog was opened for is gone — closed, or the user moved
        // to another file while the modal sat open. Writing to whatever tab is
        // active now would re-aim a different file's diff, so close without
        // writing; the pick dies with the tab it belonged to.
        onClose();
        return;
      }
      // `label` is deliberately undefined: for a typed spec the spec IS the
      // label, and storing both lets the two halves disagree (normalizeBaseline
      // in lib/diffBaseline.ts states the rule).
      store.setWorktreeBaseline(tab.id, { type: 'revspec', spec: value });
      onClose();
    } catch (failure) {
      // Surface the engine's own refusal under the field so the spec can be
      // fixed in place instead of losing the typing to a closed dialog. Printed
      // the way every other engine-error surface prints it: the translated
      // sentence from `messageKey` plus `context` — the spec the refusal named —
      // as a separate raw line, because it is data and stays untranslated
      // (ImageDiffView's card and FailureDialog's details follow this rule).
      const apiError = toApiError(failure);
      setError({
        // An engine key resolves through the merged catalog; the fallback is the
        // dialog's own sentence rather than the key, because a non-engine
        // rejection's `messageKey` is raw transport text and rendering it would
        // put internals on screen for a mistake the user can see.
        text: t(apiError.messageKey, { defaultValue: t('diff.baselineDialogInvalid') }),
        ...(apiError.context ? { detail: apiError.context } : {}),
      });
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      title={t('diff.baselineDialogTitle')}
      onCancel={onClose}
      onOk={() => void submit()}
      // A verb instead of the app-wide `context.ok`: this button does not merely
      // accept a value, it asks the engine to resolve the revspec and re-aims the
      // diff, so the label names the consequence the user is agreeing to.
      okText={t('diff.baselineDialogSubmit')}
      cancelText={t('context.cancel')}
      // Refuse-empty by disabling rather than by erroring — see submit().
      okButtonProps={{ disabled: !spec.trim() }}
      confirmLoading={busy}
      width={440}
      destroyOnHidden
    >
      {/* Enter submits through DialogBody (DESIGN.md 2.8), so the Input carries
          no onPressEnter: both handlers see the same keydown and Enter would
          fire two validation reads. DialogBody is also the CJK-safe form — it
          ignores Enter while an IME composition is in progress. Escape closes
          through the Modal default. */}
      <DialogBody onSubmit={() => void submit()}>
        <Field label={t('diff.baselineDialogField')} hint={t('diff.baselineDialogHint')}>
          <Input autoFocus value={spec} onChange={(event) => setSpec(event.target.value)} spellCheck={false} />
        </Field>
        <DialogError text={error?.text ?? null} detail={error?.detail} />
      </DialogBody>
    </Modal>
  );
}
