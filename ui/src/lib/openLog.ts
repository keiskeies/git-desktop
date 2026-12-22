import { useCallback } from 'react';
import { App as AntApp } from 'antd';
import { useTranslation } from 'react-i18next';
import { api } from '../api/commands';
import { messageKeyOf } from './repoOps';

/**
 * The one action behind every 「Open Log」 row (DESIGN.md 2.12.7: task center,
 * Toast, git console). Call sites differ in *when* the row appears; none of them
 * may differ in what "open the log" does or in how a failure sounds, so the
 * dispatch and the error copy live here and each surface keeps three lines of
 * wiring.
 *
 * Everything about *which* file opens is decided engine-side
 * (`settings_open_log` in `src-tauri/src/main.rs`), because the log writer owns
 * the naming and the retention policy (`src-tauri/src/logging.rs`). The UI has no
 * opinion to contribute: it does not know how many files are retained, which one
 * is live, or where the folder is — and a UI-side guess would be a second source
 * of truth about a path that four platforms spell differently.
 *
 * `reveal` resolves with the path that was opened and this discards it. Surfacing
 * a machine-local path in a toast would be the one place in the app where a
 * private path is shown to nobody in particular: the user asked for a file
 * manager, and a file manager appeared. Failures are the only thing worth saying.
 */
export function useOpenLog(): () => Promise<void> {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  return useCallback(async () => {
    try {
      await api.settingsOpenLog();
    } catch (error) {
      // Engine copy is authoritative (`settings.dir_unwritable` /
      // `settings.launch_failed` both say *which* half failed: the folder could
      // not be made, or the file manager would not start). Falling back to the
      // raw key keeps an unmapped code diagnosable instead of rendering blank.
      const key = messageKeyOf(error);
      message.error(t(key, { defaultValue: key }));
    }
  }, [message, t]);
}
