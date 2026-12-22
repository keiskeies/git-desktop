import { useMemo } from 'react';
import { Tooltip } from 'antd';
import { FieldTimeOutlined, PauseCircleOutlined, WarningOutlined } from '@ant-design/icons';
import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import type { WatchMode } from '../../api/types';
import { useAppStore } from '../../store/appStore';
import { isWatchDegraded, useWatchStore } from '../../store/watchStore';

/**
 * Icon per degraded mode, chosen for what the user has to take away rather than
 * for the mechanism:
 * - `polling` — updates still come, on a clock, so the clock glyph;
 * - `disabled` — nothing will arrive on its own, so the pause glyph;
 * - `overflow` — events existed and were dropped, so the warning glyph.
 *
 * `native` has no glyph: healthy watching shows nothing (see `isWatchDegraded`).
 * `parked` has no glyph either, and for a different reason — a parked repository
 * is by definition not the one being looked at, so `RepoTabStrip` is the only
 * surface that can point at it; the strip would spend an unrelated row
 * apologising for a policy the user chose by clicking elsewhere. A parked notice
 * can still reach this component when a wake fails while the tab is selected, and
 * the tab badge covers that case with the same fact. `isWatchDegraded` is the
 * gate that keeps the button from rendering empty, and the row exists because
 * `WatchMode` in api/types.ts makes every mode a compile error in this table.
 */
const ICON: Record<WatchMode, ReactNode> = {
  native: null,
  polling: <FieldTimeOutlined />,
  disabled: <PauseCircleOutlined />,
  overflow: <WarningOutlined />,
  parked: null,
};

/**
 * Degraded change-detection indicator for the status strip (DESIGN.md 4.4 降级提示,
 * surfaced per 2.5). The change list stays correct in every mode, so this says one
 * thing only: *how current* what you are looking at is, and what to do about it.
 */
export function WatchBadge({ repoId }: { repoId: string }) {
  const { t } = useTranslation();
  const notice = useWatchStore((state) => state.notices[repoId] ?? null);
  const refreshActive = useAppStore((state) => state.refreshActive);

  const messageKey = notice ? modeMessageKey(notice.mode) : null;
  const sentence = useMemo(
    () => (messageKey ? t(messageKey, { defaultValue: messageKey }) : ''),
    [messageKey, t],
  );

  if (!notice || !isWatchDegraded(notice.mode)) return null;

  const detail = notice.detail?.trim() ?? '';
  const tooltip = (
    <div className="ag-watch-tooltip">
      <div>{sentence}</div>
      {detail ? (
        <div className="ag-watch-tooltip-detail">
          <span className="ag-watch-tooltip-label">{t('watcher.detailLabel')}</span>
          {detail}
        </div>
      ) : null}
      <div className="ag-watch-tooltip-action">{t('watcher.checkNow')}</div>
    </div>
  );

  return (
    <Tooltip title={tooltip} mouseEnterDelay={0.35}>
      <button
        type="button"
        className={`ag-status-item ag-status-watch is-${notice.mode}`}
        aria-label={sentence}
        onClick={() => void refreshActive()}
      >
        {ICON[notice.mode]}
      </button>
    </Tooltip>
  );
}

/**
 * Engine copy for a mode (`WatchMode::message_key` in core/src/app/watcher.rs).
 *
 * The engine also sends the key on the wire through `WatchNoticeDto`, but only
 * inside `WatchNotice` objects it builds; a notice that reaches the UI from an
 * event or an open result carries the mode, so the strip keys the same table the
 * engine uses. Duplicated deliberately? No — `message_key()` returns `None` for
 * `native`, which is the one row the strip never renders, so the two tables agree
 * by construction and check-i18n proves the three degraded keys exist in both
 * locales.
 */
function modeMessageKey(mode: WatchMode): string | null {
  switch (mode) {
    case 'polling':
      return 'watcher.polling';
    case 'disabled':
      return 'watcher.disabled';
    case 'overflow':
      return 'watcher.overflow';
    case 'parked':
      return 'watcher.parked';
    case 'native':
      return null;
  }
}
