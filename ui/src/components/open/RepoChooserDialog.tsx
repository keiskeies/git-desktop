import { useEffect } from 'react';
import { Modal } from 'antd';
import { useTranslation } from 'react-i18next';
import type { RepoCandidateDto } from '../../api/types';
import { useListNav } from '../../lib/useListNav';

export interface RepoChooserDialogProps {
  candidates: RepoCandidateDto[];
  /** Engine honesty flag: repositories exist beyond the reported rows (2.13.4 cap). */
  truncated: boolean;
  onPick: (candidate: RepoCandidateDto) => void;
  onCancel: () => void;
}

/**
 * The multi-repository chooser (DESIGN.md 2.13.4 「子目录含多个仓库时列出选择」).
 *
 * Single-select on purpose — 「不自动全部打开」 forbids opening the set, and a
 * checkbox list would be that rule one comfortable click away from death. One
 * row opens one repository. Rows show the path *relative* to the dropped
 * folder (the absolute prefix is identical for every row and would only push
 * the distinguishing part off-screen; the tooltip carries it anyway). Branch
 * names are deliberately absent: resolving them means opening every candidate
 * — the exact cost the spec's one-click rule refuses to pay.
 *
 * Keyboard contract: the list mounts focused; Arrow keys move the highlight,
 * Enter opens the highlighted row, Escape dismisses (Modal's own onCancel).
 * `useListNav` owns the stepping and the `aria-activedescendant` wiring; this
 * component kept its hand-rolled switch only until the shared contract existed.
 * `role="listbox"` stays rather than becoming a grid: rows carry no interactive
 * descendants, so `option` is legal and is the honest role for a pure picker.
 */
export function RepoChooserDialog({ candidates, truncated, onPick, onCancel }: RepoChooserDialogProps) {
  const { t } = useTranslation();

  const nav = useListNav({
    count: candidates.length,
    // Enter picking the highlighted repository *is* the dialog's verb — there is
    // no write operation here to protect, so no `canActivate` gate.
    onActivate: (index) => {
      const candidate = candidates[index];
      if (candidate) onPick(candidate);
    },
  });

  // The chooser pre-highlights its first row: the list mounts focused and Enter
  // must pick a row even if nobody presses an arrow. Candidates arrive per flow
  // and a newer scan may return a different set, so the seed re-runs with them.
  useEffect(() => nav.setActive(0), [candidates, nav.setActive]);

  return (
    <Modal
      open
      title={t('open.chooserTitle')}
      onCancel={onCancel}
      destroyOnHidden
      footer={null}
      width={480}
      className="ag-open-dialog"
    >
      <div className="ag-open-dialog-body">
        <div className="ag-open-hint">{t('open.chooserHint')}</div>
        {candidates.length === 0 ? (
          // Reachable only when the engine capped the list at zero rows yet
          // proved repositories exist; saying so beats an empty box that looks
          // like a bug.
          <div className="ag-open-hint">{t('open.chooserEmpty')}</div>
        ) : (
          <div
            className="ag-chooser-list"
            role="listbox"
            aria-label={t('open.chooserTitle')}
            {...nav.containerProps}
            autoFocus
          >
            {candidates.map((candidate, index) => (
              <div
                key={candidate.path}
                role="option"
                className={`ag-chooser-row${nav.isActive(index) ? ' is-active' : ''}`}
                {...nav.rowProps(index)}
                title={candidate.path}
                onMouseEnter={() => nav.setActive(index)}
                onClick={() => onPick(candidate)}
              >
                <span className="ag-chooser-relpath">{candidate.relativePath}</span>
              </div>
            ))}
          </div>
        )}
        {truncated ? <div className="ag-form-error">{t('open.chooserTruncated')}</div> : null}
      </div>
    </Modal>
  );
}
