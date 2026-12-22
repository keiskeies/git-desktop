import { Button, Modal } from 'antd';
import { useTranslation } from 'react-i18next';
import type { AutoMergeDto } from '../../api/types';
import { unlistedMergedPaths } from '../../lib/pullReport';
import { DialogBody } from '../common/DialogForm';

export interface PullMergedDialogProps {
  open: boolean;
  /** The tally this dialog was opened from, or `null` while closed. */
  merged: AutoMergeDto | null;
  onClose: () => void;
}

/**
 * The list behind :387's 「查看」 — the files an inbound merge resolved without help.
 *
 * A modal rather than a pane, because the question it answers ("what landed?") arrives
 * from a toast that is already off in the chrome and fading: the answer has to be a
 * window the user is looking at, and it has to stay while they read forty paths. It is
 * also the surface the app already uses for exactly this shape — Smart Checkout's
 * `CheckoutBlockedDialog` lists the paths an operation will touch and admits its own
 * truncation the same way.
 *
 * No actions. The merge is finished and every file it resolved is already staged, so the
 * next move belongs to the Change List (commit, or unstage a file that should not have
 * come along) and duplicating those buttons here would put a second write path in front
 * of the index — the rule 2.12.7's read-only contexts follow and D34's "a report reports"
 * generalises. `Done` closes; nothing here can go wrong, so nothing here is dangerous.
 *
 * The list shows every path the engine reported rather than a UI-side window of five:
 * the engine caps the list itself (`domain::sync::MAX_AUTO_MERGED_PATHS`) and says when
 * it did, the container scrolls, and the line underneath states the remainder — so the
 * dialog is the whole truth except for the part it names as missing.
 */
export function PullMergedDialog({ open, merged, onClose }: PullMergedDialogProps) {
  const { t } = useTranslation();
  const rows = merged?.paths ?? [];
  // Derived from `count − paths.length` rather than read from `truncated`, so the line
  // states the number the reader can check against the list above it. The engine sets
  // `truncated` from the same comparison (`domain::sync::merge_tally`); if that ever
  // means something else, a remainder computed from the two visible quantities is the
  // one that cannot contradict what is on screen.
  const remaining = merged ? unlistedMergedPaths(merged) : 0;

  return (
    <Modal
      open={open}
      title={t('sync.pullMerged.title', { count: merged?.count ?? 0 })}
      onCancel={onClose}
      width={520}
      destroyOnHidden
      footer={[
        <Button key="done" type="primary" onClick={onClose}>
          {t('sync.pullMerged.done')}
        </Button>,
      ]}
    >
      <DialogBody>
        <p className="ag-dialog-text">{t('sync.pullMerged.intro')}</p>
        {rows.length > 0 ? (
          <div className="ag-field">
            <div className="ag-field-label">
              {t('sync.pullMerged.pathsLabel', { count: merged?.count ?? 0 })}
            </div>
            {/* Reuses Smart Checkout's path-list styling rather than adding a near-identical
                block: same row height token, same mono path, same capped-and-scrolling
                frame, same overflow line. `__tests__/pullReport.test.ts` pins that these
                rules still exist, so deleting the block fails a test instead of silently
                unstyling this dialog. */}
            <div className="ag-checkout-blocked-list">
              {rows.map((path) => (
                <div key={path} className="ag-checkout-blocked-row" title={path}>
                  <span className="ag-checkout-blocked-path">{path}</span>
                </div>
              ))}
            </div>
            {remaining > 0 ? (
              <div className="ag-checkout-blocked-more">
                {t('sync.pullMerged.morePaths', { count: remaining })}
              </div>
            ) : null}
          </div>
        ) : null}
        <p className="ag-dialog-hint">{t('sync.pullMerged.stagedHint')}</p>
      </DialogBody>
    </Modal>
  );
}
