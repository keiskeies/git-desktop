import { useEffect } from 'react';
import { App as AntApp, Button, Tooltip } from 'antd';
import { EllipsisOutlined, InboxOutlined, ReloadOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { isTauri, api } from '../../api/commands';
import type { StashDto } from '../../api/types';
import { useAppStore } from '../../store/appStore';
import { useStashStore } from '../../store/stashStore';
import { useUiStore } from '../../store/uiStore';
import { messageKeyOf, refreshRepoState } from '../../lib/repoOps';
import { runStashApply, stashDropConfirmCopy } from '../../lib/stashOps';
import { formatDateTime, formatRelativeTime, shortHash } from '../../lib/format';
import { pickSavePath, saveTextFile } from '../../lib/patch';
import { useListNav } from '../../lib/useListNav';
import { EmptyState, IconButton } from '../common/Ui';
import { item, openMenuForAnchor, separator } from '../common/ContextMenu';

/**
 * Patch file name for an entry: `stash-<8 hex>.patch`. The 8-hex width is the
 * display abbreviation every hash in the shell uses (DESIGN.md 5.5 wireframes,
 * `shortHash`), and the oid — not `stash@{N}` — is what the name must carry,
 * because a selector written into a file the user mails to a colleague means
 * nothing outside this list and renumbers the moment the list changes.
 */
function stashPatchName(entry: StashDto): string {
  return `stash-${shortHash(entry.oid)}.patch`;
}

/**
 * Stash list (DESIGN.md 2.14.1 列表/操作).
 *
 * Every row shows selector, message, source branch and time — the four facts that
 * answer "is this the one I parked on Tuesday" without opening anything. The time
 * is relative with the exact timestamp in its tooltip: the natural question about
 * a parked change is how long it has been sitting, and a stale stash is the risk
 * this panel exists to remind the user about.
 *
 * Apply / Pop / Drop stay as buttons because the spec names them as *the* three
 * row actions and they are what a keyboard-less click path needs. The rest
 * (view files, export, create branch) sits behind one overflow control per row:
 * six buttons per row would push the message — the only thing that identifies the
 * entry — into a few characters of ellipsis in a dock that can be 220px wide.
 *
 * Commands are addressed by `entry.oid`; the selector is only ever display text
 * (see `RepoSession::stash_target`).
 */
export function StashPane() {
  const { t, i18n } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const entries = useStashStore((state) => state.entries);
  const loading = useStashStore((state) => state.loading);
  const error = useStashStore((state) => state.error);
  const load = useStashStore((state) => state.load);
  const openDialog = useUiStore((state) => state.openDialog);

  // DESIGN.md 2.12.8 row navigation (「树/列表方向键 + Enter」). The rows here are
  // direct children of the scroller, so the hook's measured page and its
  // scrollIntoView both work unchanged.
  const nav = useListNav({
    // The error notice replaces the rows; keys must not walk rows that are not
    // mounted, and `aria-activedescendant` must not name an id that no longer
    // exists. With no destinations `stepList` answers `null` and every key keeps
    // traveling to the shell, which is exactly right for a list showing an error.
    count: error ? 0 : entries.length,
    onActivate: (index) => {
      // Enter is the row's read-only verb: open the entry viewer, the same dialog
      // the double-click opens. Apply / Pop / Drop are writes and stay
      // pointer-and-confirm verbs (the 「Enter 只绑定只读动词」 rule the compare
      // dialog states and the credentials panel follows by omitting `onActivate`).
      const entry = entries[index];
      if (entry) openDialog({ kind: 'stashEntry', entry });
    },
  });

  useEffect(() => {
    if (repoId) void load(repoId);
  }, [repoId, load]);

  const report = (key: string, args?: Record<string, string | number>, kind: 'success' | 'warning' | 'error' = 'success') => {
    const text = t(key, { ...args, defaultValue: key });
    if (kind === 'warning') message.warning(text);
    else if (kind === 'error') message.error(text);
    else message.success(text);
  };

  const apply = async (entry: StashDto, pop: boolean) => {
    if (!repoId) return;
    try {
      const result = await runStashApply(repoId, entry, pop);
      if (result.kind === 'blocked') {
        // The engine refused before touching anything, so there is nothing to
        // announce and nothing to re-read — what the user needs is the path
        // list the refusal names, which only survives in a dialog they act on.
        openDialog({ kind: 'stashBlocked', entry, pop, blocked: result.blocked });
        return;
      }
      const toast = result.toast;
      // A conflict is not a failure and not a clean success: it is the state the
      // conflict banner (2.10.2) now describes, so the toast only has to say the
      // entry survived. Warning level, because work is parked in an unresolved
      // state that blocks a commit.
      //
      // `count` is only passed for the plural sentences: i18next picks the
      // `_one`/`_other` form from it, so an explicit `count: undefined` on the
      // non-plural key would make the lookup plural-resolve against nothing.
      report(
        toast.key,
        toast.count === null ? toast.args : { count: toast.count, ...toast.args },
        toast.count === null ? 'success' : 'warning',
      );
    } catch (failure) {
      const key = messageKeyOf(failure);
      report(key, undefined, 'error');
      // An exception here is not the pre-check refusal — that is the `blocked`
      // value handled above — but a lane that failed *while* running, after git
      // may already have written half the apply. Re-read rather than trusting
      // the cached snapshot.
      await refreshRepoState(repoId, { stash: true });
    }
  };

  const drop = (entry: StashDto) => {
    if (!repoId) return;
    modal.confirm({
      // The full disclosure copy comes from stashDropConfirmCopy (lib/stashOps.ts):
      // title names the entry, body says what the drop destroys and that this app
      // offers no way back, and the entry's message keeps its place in the body —
      // the old dialog showed the message alone, which never said what was lost.
      ...stashDropConfirmCopy(t, { selector: entry.selector, message: entry.message }),
      onOk: async () => {
        try {
          const snapshot = await api.dispatch({ type: 'stashDrop', repoId, id: entry.oid });
          useAppStore.getState().applySnapshot(snapshot);
          report('stash.dropped', { selector: entry.selector });
          await refreshRepoState(repoId, { stash: true });
        } catch (failure) {
          report(messageKeyOf(failure), undefined, 'error');
        }
      },
    });
  };

  const exportPatch = async (entry: StashDto) => {
    if (!repoId) return;
    try {
      const patch = await api.dispatch({ type: 'stashPatch', repoId, id: entry.oid });
      if (!patch.text.trim()) {
        // Reachable: an entry whose tracked diff is empty and that carries no
        // untracked parent. Saying "nothing to export" beats writing an empty file.
        message.info(t('diff.patchEmpty'));
        return;
      }
      const name = stashPatchName(entry);
      let path: string | null = null;
      if (isTauri()) {
        path = await pickSavePath(name);
        // Cancel means "do nothing"; the download path is for non-shell runs only.
        if (!path) return;
      }
      const outcome = await saveTextFile(path, patch.text, name);
      if (outcome === 'saved') report('patch.saved');
      else if (outcome === 'downloaded') message.info(t('patch.savedFallback'));
      else report('patch.saveFailed', undefined, 'error');
    } catch (failure) {
      report(messageKeyOf(failure), undefined, 'error');
    }
  };

  const createBranch = (entry: StashDto) => {
    openDialog({ kind: 'stashCreateBranch', entry });
  };

  const rowMenu = (anchor: HTMLElement, entry: StashDto) => {
    openMenuForAnchor(anchor, [
      item({ id: 'view', label: t('stash.view'), onSelect: () => openDialog({ kind: 'stashEntry', entry }) }),
      item({ id: 'export', label: t('stash.exportPatch'), onSelect: () => void exportPatch(entry) }),
      separator(),
      item({ id: 'branch', label: t('stash.createBranch'), onSelect: () => createBranch(entry) }),
      separator(),
      item({ id: 'drop', label: t('stash.drop'), danger: true, onSelect: () => drop(entry) }),
    ]);
  };

  return (
    <div className="ag-stash-pane">
      <div className="ag-pane-toolbar">
        <Button size="small" type="primary" icon={<InboxOutlined />} onClick={() => openDialog({ kind: 'stash' })}>
          {t('stash.create')}
        </Button>
        <span className="ag-toolbar-spacer" />
        <IconButton
          title={t('stash.refresh')}
          icon={<ReloadOutlined spin={loading} />}
          onClick={() => repoId && void load(repoId)}
        />
      </div>

      <div
        className="ag-stash-scroll"
        role="grid"
        aria-label={t('stash.tab')}
        aria-readonly="true"
        {...nav.containerProps}
      >
        {error ? (
          <div className="ag-form-error">{t(error, { defaultValue: error })}</div>
        ) : entries.length === 0 && !loading ? (
          <EmptyState compact icon={<InboxOutlined />} title={t('stash.empty')} hint={t('stash.emptyHint')} />
        ) : (
          entries.map((entry, index) => (
            <div
              // Keyed by the oid: the selector is a position that renumbers when
              // an entry above it is dropped, which would make React move the DOM
              // node — and any in-flight row state — to the wrong entry.
              key={entry.oid}
              role="row"
              className={nav.isActive(index) ? 'ag-stash-row is-active' : 'ag-stash-row'}
              title={entry.message}
              {...nav.rowProps(index)}
              // `rowProps` owns `onMouseDown` (highlight follow); this keeps the
              // viewer's double-click verb, matching what Enter now does.
              onDoubleClick={() => openDialog({ kind: 'stashEntry', entry })}
            >
              <span className="ag-stash-selector" role="gridcell">{entry.selector}</span>
              <span className="ag-stash-message" role="gridcell">{entry.message}</span>
              {entry.branch ? <span className="ag-stash-branch" role="gridcell">{entry.branch}</span> : null}
              <span className="ag-stash-time" role="gridcell" title={`${t('stash.timeLabel')} ${formatDateTime(entry.time, i18n.language)}`}>
                {formatRelativeTime(entry.time, i18n.language)}
              </span>
              <span className="ag-stash-actions" role="gridcell">
                <Tooltip title={t('stash.applyHint')}>
                  <Button size="small" onClick={() => void apply(entry, false)}>
                    {t('stash.apply')}
                  </Button>
                </Tooltip>
                <Tooltip title={t('stash.popHint')}>
                  <Button size="small" onClick={() => void apply(entry, true)}>
                    {t('stash.pop')}
                  </Button>
                </Tooltip>
                <IconButton
                  title={t('stash.actions')}
                  icon={<EllipsisOutlined />}
                  onClick={(event) => rowMenu(event.currentTarget, entry)}
                />
              </span>
            </div>
          ))
        )}
      </div>
    </div>
  );
}
