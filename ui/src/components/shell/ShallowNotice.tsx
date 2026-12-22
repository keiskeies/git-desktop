import { useTranslation } from 'react-i18next';
import { selectActiveRepo, useAppStore } from '../../store/appStore';
import { isShallow } from '../../lib/repoOps';

/**
 * The shallow-clone disclosure (DESIGN.md 4.12): one read-only notice, mounted
 * on the two history-asserting surfaces — the commit list (above the scroll
 * container, so it stays visible while the rows it qualifies scroll) and the
 * Blame view in the diff area.
 *
 * Deliberately *not* dismissable and deliberately not danger-styled. A shallow
 * repository is a normal, intentional state (a `--depth N` clone), so the copy
 * states a fact and the styling is the neutral in-pane notice pattern already
 * used above the log (`.ag-log-live-update-warn`: `role="status"`, accent
 * tint, 11px) rather than the red alert language the conflict/trust banners
 * own — those report faults, this reports context. Non-dismissable because the
 * fact does not stop being true when clicked away, and a dismissed banner
 * would put a silent "the history below is truncated" back into the UI,
 * breaking the honesty rule the engine's `shallow` field exists to serve.
 *
 * Reads the snapshot itself rather than taking props: both hosts already hold
 * `repo?.snapshot`, but a prop would let a caller pass a stale or partial one,
 * and `isShallow` resolves the "no snapshot yet" case in exactly one place.
 */
export function ShallowNotice() {
  const { t } = useTranslation();
  const snapshot = useAppStore((state) => selectActiveRepo(state)?.snapshot ?? null);
  if (!isShallow(snapshot)) return null;
  return (
    <div className="ag-log-live-update-warn" role="status">
      <span>{t('repo.shallow')}</span>
    </div>
  );
}
