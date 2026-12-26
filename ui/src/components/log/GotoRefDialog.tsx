import { useState } from 'react';
import { App as AntApp, Input, Modal } from 'antd';
import { useTranslation } from 'react-i18next';
import type { BranchTreeDto } from '../../api/types';
import { GOTO_ERROR_KEYS, resolveGoto, type GotoTarget } from '../../lib/gotoRef';
import { DialogBody, DialogError, Field } from '../common/DialogForm';

export interface GotoRefDialogProps {
  /** Loaded commit rows, for exact/abbreviated hash hits. */
  commits: readonly { id: string }[];
  /** Branch/tag tree for name resolution; null before it loads. */
  tree: BranchTreeDto | null;
  /** A resolved target. Commit hash fallback / ref scope changes are the parent's job. */
  onTarget: (target: GotoTarget) => void;
  onClose: () => void;
}

/**
 * §5.4 Go to Hash / Branch / Tag.
 *
 * The dialog is a thin typed-input shell: `lib/gotoRef.resolveGoto` classifies the
 * text (pure, no DOM, no git), the parent applies the result. It is mounted per
 * opening by CommitListPane, so a closed dialog discards its draft and error.
 *
 * Deliberately read-only and deliberately NOT a revision-expression resolver:
 * `A..B`, `@{…}`, `HEAD~1` are refused by `resolveGoto` instead of being sent to
 * git. The free-text Box search of the log pane is untouched — this dialog never
 * writes that filter unless the target is a hash that is not among loaded rows,
 * in which case the parent sets the store's explicit `filter.hash`.
 */
export function GotoRefDialog({ commits, tree, onTarget, onClose }: GotoRefDialogProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const [value, setValue] = useState('');
  const [error, setError] = useState<string | null>(null);

  const submit = () => {
    const target = resolveGoto(value, commits, tree);
    if (target.kind === 'error') {
      setError(GOTO_ERROR_KEYS[target.error]);
      // The same refusal, announced as well as shown beside the field: the
      // existing message mechanism is where the pane reports action outcomes.
      message.warning(t(GOTO_ERROR_KEYS[target.error]));
      return;
    }
    setError(null);
    onTarget(target);
    onClose();
  };

  return (
    <Modal
      open
      title={t('log.gotoRef')}
      onCancel={onClose}
      onOk={submit}
      okText={t('log.gotoRefOk')}
      cancelText={t('context.cancel')}
      width={460}
      destroyOnHidden
    >
      <DialogBody onSubmit={submit}>
        <Field label={t('log.gotoRefField')} hint={t('log.gotoRefHint')}>
          <Input
            autoFocus
            allowClear
            spellCheck={false}
            autoComplete="off"
            value={value}
            placeholder={t('log.gotoRefPlaceholder')}
            onChange={(event) => {
              setValue(event.target.value);
              if (error) setError(null);
            }}
          />
        </Field>
        <DialogError text={error ? t(error) : null} />
      </DialogBody>
    </Modal>
  );
}
