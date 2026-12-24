import { useTranslation } from 'react-i18next';
import { App as AntApp, Tooltip } from 'antd';
import {
  BranchesOutlined,
  CloudDownloadOutlined,
  CloudUploadOutlined,
  DownOutlined,
  SettingOutlined,
  SyncOutlined,
} from '@ant-design/icons';
import { selectActiveRepo, useAppStore } from '../../store/appStore';
import { isAvailableLanguage, type AppLanguage } from '../../i18n';
import { LANGUAGES, languageMeta } from '../../i18n/languageMeta';
import { useLogStore } from '../../store/logStore';
import { useSettingsStore } from '../../store/settingsStore';
import { useUiStore } from '../../store/uiStore';
import { deleteLocalBranch } from '../../lib/branchOps';
import { branchDeleteGate, branchMenuDeleteGate } from '../../lib/branchDelete';
import { protectedPatternFor } from '../../lib/protectedBranches';
import { runSharedFetch, syncMenuEntries, upstreamStateOf } from '../../lib/gitMenuOps';
import { messageKeyOf, refreshRepoState } from '../../lib/repoOps';
import { checkoutToastKey, runSmartCheckout } from '../../lib/checkoutOps';
import { offerRecovery } from '../../lib/recoveryOps';
import { copyTextSafe } from '../../lib/format';
import { item, openMenuForAnchor, openMenuForEvent, separator, type MenuEntry } from '../common/ContextMenu';
import { IconButton } from '../common/Ui';

export function TitleBar() {
  const { t } = useTranslation();
  const { message, modal, notification } = AntApp.useApp();
  const repo = useAppStore((state) => selectActiveRepo(state));
  const themeMode = useAppStore((state) => state.themeMode);
  const language = useAppStore((state) => state.language);
  const setLanguage = useAppStore((state) => state.setLanguage);
  const resetLayout = useAppStore((state) => state.resetLayout);
  const refreshActive = useAppStore((state) => state.refreshActive);
  const settings = useSettingsStore((state) => state.settings);
  const patchAppearance = useSettingsStore((state) => state.patchAppearance);
  const branchTree = useLogStore((state) => state.branchTree);
  const setLogTab = useLogStore((state) => state.setTab);
  const openDialog = useUiStore((state) => state.openDialog);

  if (!repo) return null;
  const snapshot = repo.snapshot;
  const headBranch = snapshot?.headBranch ?? null;
  const detached = snapshot?.detached ?? false;
  const currentLocal = branchTree?.local.find((branch) => branch.isHead);
  const ahead = currentLocal?.divergence?.ahead ?? 0;
  const behind = currentLocal?.divergence?.behind ?? 0;
  const repoId = repo.repoId;
  const hasUpstream = Boolean(currentLocal?.upstream);

  const run = async (
    action: () => Promise<unknown>,
    /**
     * `null` is for the one action that speaks for itself: the delete ladder
     * returns a `cancelled` outcome, and this helper's unconditional success
     * line would announce a deletion the user just refused.
     */
    successKey: string | null,
    params?: Record<string, string | number>,
    /** Names what is being done for the failure dialog; see `BranchPane.run`. */
    failure?: { operationKey?: string; remote?: string },
  ) => {
    if (!repoId) return;
    try {
      await action();
      if (successKey) message.success(t(successKey, params));
      await refreshRepoState(repoId);
    } catch (error) {
      if (
        offerRecovery(error, {
          repoId,
          ...(failure?.operationKey ? { operation: failure.operationKey } : {}),
          ...(failure?.remote ? { remote: failure.remote } : {}),
          ...(successKey ? { successKey } : {}),
          ...(params ? { successParams: params } : {}),
          retry: async () => {
            await action();
            await refreshRepoState(repoId);
          },
        })
      ) {
        await refreshRepoState(repoId);
        return;
      }
      const key = messageKeyOf(error);
      message.error(t(key, { defaultValue: key }));
      await refreshRepoState(repoId);
    }
  };

  /**
   * Fetch cannot go through `run`: that takes the success sentence before the call
   * happens, while the honest sentence depends on what the fetch actually did. The
   * pipeline lives in lib/gitMenuOps because the status-bar Git-status menu
   * (DESIGN.md 2.12.3 「状态栏 Git 状态」) runs this same fetch — two menus, one
   * implementation (D48 ①). This wrapper keeps the toolbar button and the branch
   * menu wired to it.
   */
  const runFetch = () => {
    runSharedFetch(repoId, { t, message, notification });
  };

  /**
   * DESIGN.md 2.12.3 「↑ / ↓ 计数 | Fetch Now；Pull / Rebase；Push；Sync All」.
   * Three of the four rows: 「Sync All」 has no defined semantics anywhere in
   * DESIGN and no implementation, and this anchor only exists when ahead/behind
   * are non-zero, so it is reported as a spec conflict instead of being faked in.
   * 「Pull / Rebase」 is the Update dialog — the rebase-vs-merge strategy choice
   * is what that dialog carries (D36/D48), so the row opens it rather than
   * dispatching a strategy guess.
   */
  const divergenceEntries = () =>
    syncMenuEntries({
      repoId,
      snapshotReady: snapshot !== null && snapshot !== undefined,
      upstream: upstreamStateOf(branchTree),
      fetchLabel: t('status.menuFetchNow'),
      openDialog,
      t,
      message,
      notification,
    });

  const divergenceMenu = (anchor: HTMLElement) => {
    openMenuForAnchor(anchor, divergenceEntries());
  };

  /**
   * Smart checkout (DESIGN.md 2.10.4): when the engine refuses to overwrite
   * local work the blocked dialog takes over, so neither a success toast nor a
   * failure is reported for an operation that simply did not happen.
   */
  const checkout = (name: string) => {
    if (name === headBranch) return;
    void runSmartCheckout(repoId, name).then(
      (result) => {
        if (result.kind === 'blocked') return;
        const toast = checkoutToastKey(result);
        message.success(t(toast.key, toast.count === null ? { name } : { name, count: toast.count }));
      },
      async (failure: unknown) => {
        const key = messageKeyOf(failure);
        message.error(t(key, { defaultValue: key }));
        await refreshRepoState(repoId);
      },
    );
  };

  const deleteBranch = (name: string) => {
    modal.confirm({
      title: t('branch.deleteTitle', { name }),
      content: t('branch.deleteBody'),
      okText: t('branch.delete'),
      cancelText: t('context.cancel'),
      okButtonProps: { danger: true },
      // No `operationKey`: a local branch delete is neither a push nor a fetch, and
      // a wrong noun in the title is worse than the generic line.
      // One helper with BranchPane's delete so the two entry points cannot drift;
      // the helper owns the refuse-first ladder (plain dispatch, then — only
      // after the engine's branch.not_merged refusal — a danger confirm that
      // borrows this modal) and the undo offer. The null success key is the
      // ladder's `cancelled` answer: a dismissed force dialog deleted nothing.
      onOk: () =>
        run(async () => {
          const outcome = await deleteLocalBranch(repoId, name, { t, confirm: (options) => modal.confirm(options) });
          if (outcome.kind === 'deleted') message.success(t('branch.deleted', { name }));
        }, null),
    });
  };

  const settingsMenu = (anchor: HTMLElement) => {
    openMenuForAnchor(anchor, [
      item({ id: 'settings', label: t('settings.title'), onSelect: () => openDialog({ kind: 'settings' }) }),
      separator(),
      item({
        id: 'theme-light',
        label: t('shell.light'),
        checked: themeMode === 'light',
        onSelect: () => patchAppearance({ theme: 'light' }),
      }),
      item({
        id: 'theme-dark',
        label: t('shell.dark'),
        checked: themeMode === 'dark',
        onSelect: () => patchAppearance({ theme: 'dark' }),
      }),
      item({
        id: 'theme-system',
        label: t('shell.system'),
        checked: themeMode === 'system',
        onSelect: () => patchAppearance({ theme: 'system' }),
      }),
      separator(),
      item({
        id: 'language',
        label: `${t('shell.language')}: ${languageMeta(language)?.endonym ?? language}`,
        // One flyout row per shipped locale (resources.ts is the referee), each
        // showing its endonym — the name of the language IN that language — so
        // a user stuck in unreadable copy can still find their way out.
        children: LANGUAGES.filter((entry) => isAvailableLanguage(entry.code)).map((entry) =>
          item({
            id: `language-${entry.code}`,
            label: `${entry.endonym} (${entry.code})`,
            checked: entry.code === language,
            onSelect: () => setLanguage(entry.code as AppLanguage),
          }),
        ),
      }),
      separator(),
      item({ id: 'reset-layout', label: t('shell.resetLayout'), onSelect: resetLayout }),
      item({ id: 'refresh', label: t('shell.refreshSnapshot'), shortcut: 'F5', onSelect: () => void refreshActive() }),
    ]);
  };

  const branchMenu = () => {
    const local = branchTree?.local ?? [];
    const isProtected = (name: string) => Boolean(protectedPatternFor(settings, repo.root, name));
    const deleteGate = branchMenuDeleteGate(local, isProtected);
    const entries: MenuEntry[] = [];
    // Compare needs a real current branch as the dialog's `left` (three-dot runs
    // merge-base(left,right)…right, CompareDialog.tsx:25), so each reason it
    // cannot run gets its own hint rather than one collapsed guess.
    const compareDisabled = detached || !headBranch || local.filter((branch) => !branch.isHead).length === 0;
    const compareHint = detached
      ? t('compare.menuDetachedHint')
      : !headBranch
        ? t('branch.renameDisabled')
        : compareDisabled
          ? t('compare.menuNoOtherHint')
          : undefined;

    if (local.length > 0) {
      entries.push(
        item({ id: 'checkout-header', label: t('log.checkout'), disabled: true }),
        ...local.map((branch) =>
          item({
            id: `checkout-${branch.name}`,
            label: branch.name,
            checked: branch.isHead,
            onSelect: () => checkout(branch.name),
          }),
        ),
        separator(),
      );
    }

    entries.push(
      item({ id: 'create-branch', label: t('branch.newMenu'), onSelect: () => openDialog({ kind: 'newBranch' }) }),
      item({
        id: 'rename-branch',
        label: t('branch.renameMenu'),
        disabled: !headBranch || detached,
        hint: t('branch.renameDisabled'),
        onSelect: () => headBranch && openDialog({ kind: 'renameBranch', name: headBranch }),
      }),
      item({
        id: 'delete-branch',
        label: t('branch.deleteMenu'),
        // One gate with BranchPane (DESIGN.md 2.12.6): a menu-level row that
        // only HEAD could disable would look enabled while its flyout is all
        // protected branches. The top-level row is danger too.
        danger: true,
        disabled: deleteGate.disabled,
        hint: deleteGate.hintKey ? t(deleteGate.hintKey) : undefined,
        onSelect: () => {
          const anchor = document.getElementById('ag-branch-button') as HTMLElement | null;
          if (!anchor) return;
          openMenuForAnchor(
            anchor,
            local
              .filter((branch) => !branch.isHead)
              .map((branch) => {
                const gate = branchDeleteGate({ isHead: branch.isHead, protected: isProtected(branch.name) });
                return item({
                  id: `delete-${branch.name}`,
                  label: branch.name,
                  danger: true,
                  disabled: gate.disabled,
                  hint: gate.hintKey ? t(gate.hintKey) : undefined,
                  onSelect: () => deleteBranch(branch.name),
                });
              }),
          );
        },
      }),
      separator(),
      item({ id: 'update', label: t('sync.updateMenu'), onSelect: () => openDialog({ kind: 'update' }) }),
      item({ id: 'push', label: t('sync.pushMenu'), onSelect: () => openDialog({ kind: 'push' }) }),
      item({ id: 'fetch', label: t('shell.fetch'), onSelect: runFetch }),
      item({
        id: 'set-upstream',
        label: hasUpstream ? t('branch.changeUpstream') : t('branch.setUpstream'),
        disabled: !headBranch,
        hint: t('branch.noBranch'),
        onSelect: () => headBranch && openDialog({ kind: 'setUpstream', branch: headBranch }),
      }),
      item({ id: 'create-tag', label: t('branch.newTagMenu'), onSelect: () => openDialog({ kind: 'createTag' }) }),
      item({ id: 'remotes', label: t('remotes.title'), onSelect: () => openDialog({ kind: 'remotes' }) }),
      separator(),
      // Read-only compare (DESIGN.md 2.1 「下拉含 … Compare」): kept after the
      // remote-touching group because a misclick here changes nothing.
      item({
        id: 'compare-branch',
        label: t('compare.menuRemote'),
        disabled: compareDisabled,
        hint: compareHint,
        onSelect: () => {
          const anchor = document.getElementById('ag-branch-button') as HTMLElement | null;
          if (!anchor || !headBranch) return;
          // Second-level picker, same pattern as delete-branch above. `left` is
          // the current branch and `right` the picked one — BranchPane's
          // established direction (BranchPane.tsx compare entry): three-dot
          // means merge-base(left,right)…right, so `right` is the tip whose
          // commits the dialog lists.
          openMenuForAnchor(
            anchor,
            local.map((branch) =>
              item({
                id: `compare-with-${branch.name}`,
                label: branch.name,
                disabled: branch.isHead,
                hint: branch.isHead ? t('branch.sameBranch') : undefined,
                onSelect: () =>
                  openDialog({
                    kind: 'compare',
                    left: headBranch,
                    right: branch.name,
                    leftLabel: headBranch,
                    rightLabel: branch.name,
                  }),
              }),
            ),
          );
        },
      }),
      separator(),
      item({
        id: 'copy-branch',
        label: t('context.copyBranchName'),
        disabled: !headBranch,
        onSelect: () => headBranch && void copyTextSafe(headBranch),
      }),
      item({
        id: 'show-log',
        label: t('context.openInLog'),
        onSelect: () => {
          setLogTab('log');
          window.dispatchEvent(new CustomEvent('ag:show-log'));
        },
      }),
    );

    openMenuForAnchor(document.getElementById('ag-branch-button') as HTMLElement, entries);
  };

  return (
    <div className="ag-titlebar">
      <div className="ag-titlebar-left">
        <button
          type="button"
          id="ag-branch-button"
          className="ag-branch-button"
          onClick={branchMenu}
          title={headBranch ?? t('shell.noBranch')}
        >
          <BranchesOutlined />
          <span className="ag-branch-name">
            {detached ? t('shell.detached') : headBranch ?? t('shell.noBranch')}
          </span>
          <DownOutlined className="ag-caret" />
        </button>
        {ahead > 0 || behind > 0 ? (
          <button
            type="button"
            className="ag-divergence ag-toolbar-text-btn"
            title={`${t('shell.ahead')} ${ahead} / ${t('shell.behind')} ${behind}`}
            aria-label={t('status.menuSync')}
            onClick={(event) => divergenceMenu(event.currentTarget)}
            onContextMenu={(event) => openMenuForEvent(event, divergenceEntries())}
          >
            {ahead > 0 ? <span className="ag-ahead">↑{ahead}</span> : null}
            {behind > 0 ? <span className="ag-behind">↓{behind}</span> : null}
          </button>
        ) : null}
      </div>

      <div className="ag-titlebar-repo" title={repo.path}>
        {repo.name}
      </div>

      <div className="ag-titlebar-actions">
        <Tooltip title={t('shell.fetch')} mouseEnterDelay={0.35}>
          <button
            type="button"
            className="ag-sync-btn"
            onClick={runFetch}
          >
            <CloudDownloadOutlined /> {t('shell.fetch')}
          </button>
        </Tooltip>
        <button type="button" className="ag-sync-btn" onClick={() => openDialog({ kind: 'update' })}>
          <SyncOutlined /> {t('shell.update')}
        </button>
        <Tooltip title={t('shell.focusCommitHint')} mouseEnterDelay={0.35}>
          <button
            type="button"
            className="ag-sync-btn"
            aria-label={t('palette.focusCommit')}
            onClick={() => window.dispatchEvent(new CustomEvent('ag:focus-commit'))}
          >
            {t('palette.focusCommit')} <span className="ag-shortcut-hint">Ctrl+K</span>
          </button>
        </Tooltip>
        <button type="button" className="ag-sync-btn" onClick={() => openDialog({ kind: 'push' })}>
          <CloudUploadOutlined /> {t('shell.push')}
        </button>
        <IconButton
          title={t('shell.settings')}
          icon={<SettingOutlined />}
          onClick={(event) => settingsMenu(event.currentTarget)}
        />
      </div>
    </div>
  );
}
