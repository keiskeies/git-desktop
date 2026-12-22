import { useOpenStore } from '../../store/openStore';
import { OpenPathErrorCard } from './OpenPathErrorCard';
import { RepoChooserDialog } from './RepoChooserDialog';

/**
 * Mounts the open flow's two visible surfaces (2.13.4) wherever the shell
 * renders — the same per-branch mount points `OpenRepoDialog` uses, for the
 * same portal reason. Renders nothing while `idle`/`scanning`: a bounded
 * directory scan answers in milliseconds and a spinner for it would flash, so
 * the scan's only UI is "the drop has not produced a repository *yet*" — the
 * state the next frame replaces.
 */
export function OpenFlowHost() {
  const phase = useOpenStore((state) => state.phase);
  const candidates = useOpenStore((state) => state.candidates);
  const truncated = useOpenStore((state) => state.truncated);
  const failedPath = useOpenStore((state) => state.failedPath);
  const reason = useOpenStore((state) => state.reason);
  const errorKey = useOpenStore((state) => state.errorKey);
  const choose = useOpenStore((state) => state.choose);
  const cancel = useOpenStore((state) => state.cancel);

  if (phase === 'chooser' && candidates) {
    return (
      <RepoChooserDialog candidates={candidates} truncated={truncated} onPick={(c) => void choose(c)} onCancel={cancel} />
    );
  }
  if (phase === 'error') {
    return <OpenPathErrorCard path={failedPath} reason={reason} errorKey={errorKey} />;
  }
  return null;
}
