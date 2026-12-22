import { useEffect, useMemo, useState } from 'react';
import { App as AntApp, Input, Modal, Select } from 'antd';
import { useTranslation } from 'react-i18next';
import { api } from '../../api/commands';
import { useAppStore } from '../../store/appStore';
import { useLogStore } from '../../store/logStore';
import { messageKeyOf, refreshRepoState, validateRefName, validateUpstream } from '../../lib/repoOps';
import { DialogBody, DialogError, Field, OptionRow } from '../common/DialogForm';

/**
 * Example branch name shown in the empty field (DESIGN.md 2.9.1 uses this shape
 * for `New Branch`). Exported so every ref-name field in the app suggests the
 * same convention instead of each dialog inventing its own example.
 */
export const NAME_PLACEHOLDER = 'feature/my-branch';

export interface NewBranchDialogProps {
  open: boolean;
  at: string | null;
  name: string;
  onClose: () => void;
}

export function NewBranchDialog({ open, at, name: presetName, onClose }: NewBranchDialogProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const [name, setName] = useState('');
  const [checkout, setCheckout] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setName(presetName);
    setCheckout(true);
    setBusy(false);
    setError(null);
  }, [open, presetName]);

  const submit = async () => {
    if (!repoId || busy) return;
    const invalid = validateRefName(name);
    if (invalid) {
      setError(t(invalid));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api.dispatch({ type: 'createBranch', repoId, name: name.trim(), at, checkout });
      message.success(t('branch.created', { name: name.trim() }));
      await refreshRepoState(repoId);
      onClose();
    } catch (failure) {
      setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      title={t('branch.newTitle')}
      onCancel={onClose}
      onOk={() => void submit()}
      okText={t('branch.create')}
      cancelText={t('context.cancel')}
      confirmLoading={busy}
      width={440}
      destroyOnHidden
    >
      <DialogBody onSubmit={() => void submit()}>
        <Field label={t('branch.nameLabel')} hint={at ? t('branch.fromHint', { at: at.slice(0, 8) }) : undefined}>
          <Input
            autoFocus
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder={NAME_PLACEHOLDER}
            spellCheck={false}
          />
        </Field>
        <OptionRow checked={checkout} label={t('branch.checkoutAfter')} onToggle={setCheckout} />
        <DialogError text={error} />
      </DialogBody>
    </Modal>
  );
}

export interface RenameBranchDialogProps {
  open: boolean;
  branch: string;
  onClose: () => void;
}

export function RenameBranchDialog({ open, branch, onClose }: RenameBranchDialogProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const [name, setName] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setName(branch);
    setBusy(false);
    setError(null);
  }, [open, branch]);

  const submit = async () => {
    if (!repoId || busy) return;
    const next = name.trim();
    if (next === branch) {
      onClose();
      return;
    }
    const invalid = validateRefName(next);
    if (invalid) {
      setError(t(invalid));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api.dispatch({ type: 'renameBranch', repoId, old: branch, new: next });
      message.success(t('branch.renamed', { name: next }));
      await refreshRepoState(repoId);
      onClose();
    } catch (failure) {
      setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      title={t('branch.renameTitle')}
      onCancel={onClose}
      onOk={() => void submit()}
      okText={t('branch.rename')}
      cancelText={t('context.cancel')}
      confirmLoading={busy}
      width={440}
      destroyOnHidden
    >
      <DialogBody onSubmit={() => void submit()}>
        <Field label={t('branch.nameLabel')} hint={branch}>
          <Input
            autoFocus
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder={NAME_PLACEHOLDER}
            spellCheck={false}
          />
        </Field>
        <DialogError text={error} />
      </DialogBody>
    </Modal>
  );
}

export interface CreateTagDialogProps {
  open: boolean;
  at: string | null;
  name: string;
  onClose: () => void;
}

export function CreateTagDialog({ open, at, name: presetName, onClose }: CreateTagDialogProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const [name, setName] = useState('');
  const [tagMessage, setTagMessage] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setName(presetName);
    setTagMessage('');
    setBusy(false);
    setError(null);
  }, [open, presetName]);

  const submit = async () => {
    if (!repoId || busy) return;
    const invalid = validateRefName(name);
    if (invalid) {
      setError(t(invalid));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api.dispatch({
        type: 'createTag',
        repoId,
        name: name.trim(),
        at,
        message: tagMessage.trim() ? tagMessage.trim() : null,
      });
      message.success(t('branch.tagCreated', { name: name.trim() }));
      await refreshRepoState(repoId);
      onClose();
    } catch (failure) {
      setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      title={t('branch.newTagTitle')}
      onCancel={onClose}
      onOk={() => void submit()}
      okText={t('branch.create')}
      cancelText={t('context.cancel')}
      confirmLoading={busy}
      width={440}
      destroyOnHidden
    >
      <DialogBody onSubmit={() => void submit()}>
        <Field label={t('branch.tagNameLabel')} hint={at ? t('branch.fromHint', { at: at.slice(0, 8) }) : undefined}>
          <Input
            autoFocus
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder={t('branch.tagPlaceholder')}
            spellCheck={false}
          />
        </Field>
        <Field label={t('branch.tagMessageLabel')} hint={t('branch.tagMessageHint')}>
          <Input
            value={tagMessage}
            onChange={(event) => setTagMessage(event.target.value)}
            placeholder={t('branch.tagMessagePlaceholder')}
          />
        </Field>
        <DialogError text={error} />
      </DialogBody>
    </Modal>
  );
}

export interface SetUpstreamDialogProps {
  open: boolean;
  branch: string;
  onClose: () => void;
}

export function SetUpstreamDialog({ open, branch, onClose }: SetUpstreamDialogProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const branchTree = useLogStore((state) => state.branchTree);
  const [upstream, setUpstream] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const options = useMemo(() => {
    const out: { value: string; label: string }[] = [];
    for (const group of branchTree?.remotes ?? []) {
      for (const entry of group.branches) {
        out.push({ value: `${group.remote}/${entry.name}`, label: `${group.remote}/${entry.name}` });
      }
    }
    return out;
  }, [branchTree?.remotes]);

  useEffect(() => {
    if (!open) return;
    const local = branchTree?.local.find((entry) => entry.name === branch);
    setUpstream(local?.upstream ? `${local.upstream.remote}/${local.upstream.branch}` : '');
    setBusy(false);
    setError(null);
  }, [open, branch, branchTree?.local]);

  const submit = async () => {
    if (!repoId || busy) return;
    const remotes = (branchTree?.remotes ?? []).map((group) => group.remote);
    const invalid = validateUpstream(upstream.trim(), remotes);
    if (invalid) {
      setError(t(invalid));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api.dispatch({ type: 'setUpstream', repoId, branch, upstream: upstream.trim() });
      message.success(t('branch.upstreamSet', { upstream: upstream.trim() }));
      await refreshRepoState(repoId);
      onClose();
    } catch (failure) {
      setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      title={t('branch.upstreamTitle')}
      onCancel={onClose}
      onOk={() => void submit()}
      okText={t('branch.setUpstream')}
      cancelText={t('context.cancel')}
      confirmLoading={busy}
      width={440}
      destroyOnHidden
    >
      <DialogBody onSubmit={() => void submit()}>
        <Field label={t('branch.upstreamBranch', { branch })} hint={t('branch.upstreamHint')}>
          <div data-enter-skip>
            <Select
              autoFocus
              value={upstream || undefined}
              onChange={(value) => setUpstream(value ?? '')}
              options={options}
              placeholder={t('branch.upstreamPlaceholder')}
              showSearch
              allowClear
            />
          </div>
        </Field>
        <DialogError text={error} />
      </DialogBody>
    </Modal>
  );
}
