import { useEffect, useMemo } from 'react';
import { App as AntApp, Button, Tooltip } from 'antd';
import {
  DeleteOutlined,
  ExportOutlined,
  PlusOutlined,
  ReloadOutlined,
  BranchesOutlined,
  ClearOutlined,
  WarningOutlined,
  QuestionCircleOutlined,
  MinusCircleOutlined,
} from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type { WorktreeDirtyState, WorktreeDto } from '../../api/types';
import { toApiError } from '../../api/commands';
import { useAppStore } from '../../store/appStore';
import { useTrustStore } from '../../store/trustStore';
import { useUiStore } from '../../store/uiStore';
import { useWorktreeStore } from '../../store/worktreeStore';
import { messageKeyOf } from '../../lib/repoOps';
import { baseName, dirName, shortHash } from '../../lib/format';
import { useListNav, type ListNav } from '../../lib/useListNav';
import { registerWorktreeRowOpener } from '../../lib/worktreeBranchInUse';
import { worktreeDirtyBadge, worktreeDirtyRefusalKeys } from '../../lib/worktreeDirty';
import { EmptyState, IconButton } from '../common/Ui';

/** Wire code for "the working copy has work in it, nothing was removed" (measured, git 2.56). */
const DIRTY_CODE = 'E_WORKTREE_DIRTY';

/**
 * Icon per dirty state, keyed off the same wire value as the colour.
 *
 * Colour alone is not an answer here: `dirty` next to a destructive control is a warning, and
 * DESIGN.md 4.9's contrast rule cannot make two hues distinguishable for a colour-blind user. The
 * word is already in the badge, so the icon carries the *valence* — which of these states mean
 * "look before you press Remove" and which mean "nothing to see here".
 */
const BADGE_ICONS: Record<WorktreeDirtyState, typeof WarningOutlined> = {
  dirty: WarningOutlined,
  unknown: QuestionCircleOutlined,
  clean: BranchesOutlined,
  no_working_copy: MinusCircleOutlined,
  unavailable: MinusCircleOutlined,
  // `not_scanned` never reaches this table (`worktreeDirtyBadge` returns null for it), but the
  // entry is required: an exhaustive record is what makes a new engine state a compile error
  // here rather than an undefined icon.
  not_scanned: MinusCircleOutlined,
};

/**
 * Rows are not virtualised on purpose: the panel is the one list in the app whose length is
 * bounded by a human decision (how many working copies someone chose to create), and
 * DESIGN.md §3's budget concern is the commit timeline, not a handful of directories.
 */
export function WorktreePane() {
  const { t } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const openRepository = useAppStore((state) => state.openRepository);
  const list = useWorktreeStore((state) => state.list);
  const panelState = useWorktreeStore((state) => state.state);
  const error = useWorktreeStore((state) => state.error);
  const busy = useWorktreeStore((state) => state.busy);
  const load = useWorktreeStore((state) => state.load);
  const loadDirties = useWorktreeStore((state) => state.loadDirties);
  const mutate = useWorktreeStore((state) => state.mutate);
  const dirties = useWorktreeStore((state) => state.dirties);
  const dirtyState = useWorktreeStore((state) => state.dirtyState);
  const dirtyBlocked = useWorktreeStore((state) => state.dirtyBlocked);
  const dirtyError = useWorktreeStore((state) => state.dirtyError);
  const openDialog = useUiStore((state) => state.openDialog);
  // Read for one reason: the moment the repository becomes trusted, the column that the
  // engine refused has to be retried without the user closing and reopening the tab. The
  // settings page's own copy already promises that ("applies to already-open repositories as
  // soon as you change it"), and a panel that kept saying "needs your trust" after the grant
  // would contradict it.
  //
  // `=== true` rather than `!== false`: with no report yet the panel does not know the
  // repository's state, and defaulting to "trusted" would spend a real scan on a guess. The
  // engine sets `trusted` for unrestricted repositories too, so this covers the ordinary
  // repository as soon as its audit has been read.
  const trusted = useTrustStore(
    (state) => (repoId ? state.reports[repoId]?.trusted === true : false),
  );

  useEffect(() => {
    if (repoId) void load(repoId);
  }, [repoId, load]);

  const rows = list?.worktrees ?? [];
  // The command-line lane is what implements `git worktree`, so a session built on the
  // library lane answers every worktree command with `E_WORKTREE_UNAVAILABLE`. Writing the
  // notice into `error` and keying the whole panel off it keeps one source of truth for the
  // sentence and makes the disabled controls explain themselves with the same words.
  const cliMissing = panelState === 'unavailable';

  // Re-scan when the repository stops being restricted, and only then. `blocked` is the gate:
  // without it, every unrelated change to the trust report (a refresh, a revocation) would
  // spend up to five status spawns on a column that already has an answer.
  useEffect(() => {
    if (!repoId || !trusted) return;
    if (useWorktreeStore.getState().dirtyState !== 'blocked') return;
    void loadDirties(repoId);
  }, [repoId, trusted, loadDirties]);

  // Joined by path (the DTO's stated key) rather than by index: the listing and the scan are
  // two independent commands, and the panel may hold a listing that predates the scan by a
  // mutation. A row with no entry renders without a badge, which is the same rendering as
  // `not_scanned` — the honest reading of "the column has not answered for this row".
  const dirtyByPath = useMemo(() => {
    const map = new Map<string, WorktreeDirtyState>();
    for (const entry of dirties?.dirties ?? []) map.set(entry.path, entry.state);
    return map;
  }, [dirties]);

  const copy = (key: string) => t(key, { defaultValue: key });
  // `count` is i18next's plural selector, so the header reads "1 working copy" /
  // "3 working copies" without the component holding a second string.
  const counted = (key: string, count: number) => t(key, { count, defaultValue: key });

  /**
   * Opens the working copy in a new tab.
   *
   * This is what the 2.9.2 mock drew as a per-row "dirty" badge, and it replaces it by
   * design: dirt is a status scan of *that* directory, so a badge needs one full status run
   * per row (a count the user controls) and a stale badge misleads. Opening the folder shows
   * the real, live state in the panel the user then works in.
   */
  const open = async (row: WorktreeDto) => {
    if (row.bare) return;
    const opened = await openRepository(row.path);
    if (!opened) message.error(copy('worktree.openFailed'));
  };

  // Publish this pane's `open` to the add-worktree dialog (DESIGN.md 2.11.3 「Open Worktree」): when a
  // submission is refused because another worktree holds the branch, the dialog's answer
  // button hands the holder row back here, so opening keeps the bare guard and the
  // `worktree.openFailed` toast instead of a second implementation. `open` is recreated
  // every render, so the effect re-registers every render rather than pinning a stale
  // closure over `openRepository`/`message`; the slot keeps only the live pane, and the
  // unregister guard inside ignores a cleanup that fires after a remount replaced it.
  useEffect(() => registerWorktreeRowOpener(open));

  // DESIGN.md 2.12.8 row navigation. The rows are direct children of the scroller
  // (nothing is virtualised here, see the note above), so the shared hook's
  // measured page and scrollIntoView both apply unchanged.
  const nav = useListNav({
    // The failure notice replaces the rows in the ternary below; keys must not
    // walk rows that are not mounted (the hook would then measure the notice's
    // height for its page and point `aria-activedescendant` at a missing id).
    count: panelState === 'failed' || cliMissing ? 0 : rows.length,
    // Enter is the row's read-only verb: open the working copy in a tab, exactly
    // what the double-click does. A bare registration has no working copy to open
    // (`open` returns early for it), so Enter on that row must bubble rather than
    // be swallowed — the `canActivate` gate exists for this exact case. Removal is
    // a write verb and stays pointer-and-confirm, never reachable from Enter.
    canActivate: (index) => rows[index]?.bare !== true,
    onActivate: (index) => {
      const row = rows[index];
      if (row) void open(row);
    },
  });

  const refuse = (failure: unknown) => {
    const key = messageKeyOf(failure);
    message.error(copy(key));
    // The engine re-reads git's registry on every write and can therefore report a partial
    // result (the registration is forgotten before the directory is deleted), so the honest
    // thing after any refusal is to show what git now says rather than the rows we had.
    if (repoId) void load(repoId);
  };

  const removePlain = async (row: WorktreeDto) => {
    if (!repoId) return;
    try {
      const result = await mutate({ type: 'worktreeRemove', repoId, path: row.path, force: false });
      if (!result) return;
      if (result.affected.length === 0) {
        // git forgot the registration and then failed to delete the directory (measured:
        // `failed to delete '<p>': Permission denied`, typically because a shell or editor
        // is sitting in it). Saying "removed" here would be a lie the user believes.
        message.warning(copy('worktree.deregistered'));
        return;
      }
      message.success(copy('worktree.removed'));
    } catch (failure) {
      const apiError = toApiError(failure);
      if (apiError.code === DIRTY_CODE) {
        offerForce(row);
        return;
      }
      refuse(failure);
    }
  };

  /**
   * Second, explicit confirmation for a dirty working copy.
   *
   * `force` is never a default and never a checkbox on the first dialog: the engine passes
   * it straight to `--force`, which throws away uncommitted and untracked files in that
   * tree. The cost is only revealed once git has actually refused, because the engine
   * deliberately does not scan the other working copy to predict it.
   */
  const offerForce = (row: WorktreeDto) => {
    modal.confirm({
      title: copy('worktree.forceTitle'),
      content: copy('worktree.forceBody'),
      okText: copy('worktree.forceOk'),
      cancelText: copy('context.cancel'),
      okButtonProps: { danger: true },
      onOk: async () => {
        if (!repoId) return;
        try {
          const result = await mutate({ type: 'worktreeRemove', repoId, path: row.path, force: true });
          if (!result) return;
          if (result.affected.length === 0) {
            message.warning(copy('worktree.deregistered'));
            return;
          }
          message.success(copy('worktree.removed'));
        } catch (failure) {
          refuse(failure);
        }
      },
    });
  };

  const confirmRemove = (row: WorktreeDto) => {
    modal.confirm({
      title: copy('worktree.removeTitle'),
      // The path is the confirmation's subject: the danger is deleting the wrong directory,
      // so the dialog repeats git's own spelling rather than a shortened label.
      content: (
        <div className="ag-worktree-confirm">
          <div className="ag-worktree-confirm-path">{row.path}</div>
          <div className="ag-worktree-confirm-hint">{copy('worktree.removeBody')}</div>
        </div>
      ),
      okText: copy('worktree.remove'),
      cancelText: copy('context.cancel'),
      okButtonProps: { danger: true },
      onOk: () => removePlain(row),
    });
  };

  const prune = async () => {
    if (!repoId) return;
    try {
      const result = await mutate({ type: 'worktreePrune', repoId, dryRun: true });
      if (!result) return;
      if (result.affected.length === 0) {
        message.info(copy('worktree.pruneNothing'));
        return;
      }
      modal.confirm({
        title: copy('worktree.pruneTitle'),
        content: (
          <ul className="ag-worktree-prune-list">
            {result.affected.map((path) => (
              <li key={path}>{path}</li>
            ))}
          </ul>
        ),
        okText: copy('worktree.prune'),
        cancelText: copy('context.cancel'),
        onOk: async () => {
          if (!repoId) return;
          try {
            const applied = await mutate({ type: 'worktreePrune', repoId, dryRun: false });
            if (!applied) return;
            // Fewer than the dry run promised is possible (a lock, or another window raced
            // us), so the count comes from the applied answer, never from the preview.
            message.success(copy('worktree.pruneDone'));
          } catch (failure) {
            refuse(failure);
          }
        },
      });
    } catch (failure) {
      refuse(failure);
    }
  };

  /**
   * The panel's one sentence about the dirty column, shown under the rows.
   *
   * Each case exists because an absent badge is otherwise indistinguishable from a clean
   * working copy — and in this panel "clean" is the claim that makes the Remove button on the
   * same row safe. `loading` is deliberately silent: the column is up to five status runs
   * (DESIGN.md §3's 300 ms budget divided by the measured cost of one cold scan), and holding
   * a whole sentence in the layout for it would jitter the list while a column that fills in a
   * moment later needs no announcement.
   */
  const columnNote = () => {
    if (cliMissing || panelState === 'failed' || rows.length === 0) return null;
    if (dirtyState === 'blocked' && dirtyBlocked) {
      const keys = worktreeDirtyRefusalKeys(dirtyBlocked);
      return (
        <div className="ag-worktree-column-note">
          <span>{copy(keys.messageKey)}</span>
          {/* Both trust refusals have an exit, and it is the settings switch rather than a
              second Trust button: the banner above the workspace already offers 「Trust and
              enable」, but the user can answer 「Keep restricted」 and dismiss it — and a
              dismissed banner must not leave a column permanently unexplained with no way to
              revisit the decision. The switch is the durable path, and `git` is the section
              that holds it. `not_checked` points at the same switch because it is an
              override, not a repair: it lets the scan run whether or not the check can read. */}
          {dirtyBlocked === 'restricted' || dirtyBlocked === 'not_checked' ? (
            <Button
              size="small"
              type="link"
              className="ag-worktree-column-action"
              onClick={() => openDialog({ kind: 'settings', section: 'git' })}
            >
              {copy('worktree.dirtyTrustAction')}
            </Button>
          ) : null}
          <span className="ag-worktree-column-hint">{copy(keys.hintKey)}</span>
        </div>
      );
    }
    if (dirtyState === 'failed') {
      return (
        <div className="ag-worktree-column-note is-failed">
          <span>{copy(dirtyError ?? 'worktree.dirtyFailed')}</span>
          <Button
            size="small"
            type="link"
            className="ag-worktree-column-action"
            onClick={() => repoId && void loadDirties(repoId)}
          >
            {copy('worktree.dirtyRetry')}
          </Button>
        </div>
      );
    }
    // The cap is the one *successful* answer that still needs explaining: the engine measured
    // the cost of a cold scan against its time budget, so a repository with more parallel
    // trees than the cap holds has rows with no badge by design, not by accident.
    if (dirties && dirties.unscanned > 0) {
      return (
        <div className="ag-worktree-column-note">
          {t('worktree.unscanned', { count: dirties.unscanned, defaultValue: 'worktree.unscanned' })}
          <span className="ag-worktree-column-hint">{copy('worktree.unscannedHint')}</span>
        </div>
      );
    }
    return null;
  };

  return (
    <div className="ag-worktree-pane">
      <div className="ag-pane-toolbar">
        <Tooltip title={cliMissing ? copy(error ?? 'worktree.unavailable') : undefined}>
          <span className="ag-icon-btn-shell">
            <Button
              size="small"
              type="primary"
              icon={<PlusOutlined />}
              disabled={!repoId || busy || cliMissing}
              onClick={() => openDialog({ kind: 'worktreeAdd' })}
            >
              {copy('worktree.add')}
            </Button>
          </span>
        </Tooltip>
        <Tooltip
          title={
            cliMissing
              ? copy(error ?? 'worktree.unavailable')
              : list && list.prunable === 0
                ? copy('worktree.pruneDisabled')
                : copy('worktree.pruneHint')
          }
        >
          <span className="ag-icon-btn-shell">
            <IconButton
              title={copy('worktree.prune')}
              icon={<ClearOutlined />}
              disabled={!repoId || busy || cliMissing || !list || list.prunable === 0}
              onClick={() => void prune()}
            />
          </span>
        </Tooltip>
        <span className="ag-toolbar-spacer" />
        {list ? (
          <span className="ag-worktree-count">{counted('worktree.linked', list.linked)}</span>
        ) : null}
        <IconButton
          title={copy('worktree.refresh')}
          icon={<ReloadOutlined spin={panelState === 'loading'} />}
          onClick={() => repoId && void load(repoId)}
        />
      </div>

      <div
        className="ag-worktree-scroll"
        role="grid"
        aria-label={copy('worktree.tab')}
        aria-readonly="true"
        {...nav.containerProps}
      >
        {panelState === 'failed' || cliMissing ? (
          <div className={`ag-worktree-notice${panelState === 'failed' ? ' is-failed' : ''}`}>
            {copy(error ?? 'worktree.failed')}
          </div>
        ) : rows.length === 0 && panelState !== 'loading' ? (
          <EmptyState
            compact
            icon={<BranchesOutlined />}
            title={copy('worktree.empty')}
            hint={copy('worktree.emptyHint')}
          />
        ) : (
          rows.map((row, index) => (
            <WorktreeRow
              key={row.path}
              row={row}
              busy={busy}
              nav={nav}
              index={index}
              dirty={dirtyByPath.get(row.path) ?? 'not_scanned'}
              onOpen={() => void open(row)}
              onRemove={() => confirmRemove(row)}
            />
          ))
        )}
      </div>

      {/* Outside the grid, on purpose: `role="grid"` promises its children are rows, and a
          sentence about a whole column is not one. Below the scroller also keeps the note
          readable for a long list — which is exactly the case that produced the cap it
          explains. */}
      {columnNote()}
    </div>
  );
}

interface WorktreeRowProps {
  row: WorktreeDto;
  busy: boolean;
  nav: ListNav;
  index: number;
  /**
   * This row's answer from the dirty column, defaulting to `not_scanned` at the call site.
   *
   * The default is spelled in one place so the rule "a row the column did not answer for has
   * no badge" is a property of the data flow, not of each renderer.
   */
  dirty: WorktreeDirtyState;
  onOpen: () => void;
  onRemove: () => void;
}

function WorktreeRow({ row, busy, nav, index, dirty, onOpen, onRemove }: WorktreeRowProps) {
  const { t } = useTranslation();
  const copy = (key: string) => t(key, { defaultValue: key });

  const badge = worktreeDirtyBadge(dirty);
  const BadgeIcon = badge ? BADGE_ICONS[dirty] : null;

  // A locked worktree refuses removal even with `--force` (measured, git 2.56), and
  // unlock/relock is its own confirmed action that this build does not expose yet. A
  // control that is certain to fail is worse than one that explains itself.
  const removeBlocked = row.main
    ? copy('worktree.isMainHint')
    : row.locked
      ? copy('worktree.lockedRemoveHint')
      : row.prunable
        ? copy('worktree.prunableRemoveHint')
        : null;

  const label = baseName(row.path) || row.path;
  const parent = dirName(row.path);

  return (
    <div
      role="row"
      className={`ag-worktree-row ${row.current ? 'is-current' : ''}${nav.isActive(index) ? ' is-active' : ''}`}
      // Double-click opens the working copy (2.9.2 "双击在新标签打开"). The single-click
      // affordance is deliberately inert: this row has no selection semantics of its own,
      // and a click that appears to do nothing reads as a broken control. The hook's
      // default `aria-selected` (highlight == selection) is the honest value here for
      // exactly that reason — there is no separate user selection to overwrite.
      {...nav.rowProps(index)}
      onDoubleClick={() => onOpen()}
      title={row.path}
    >
      <div className="ag-worktree-main" role="gridcell">
        <span className="ag-worktree-name">{label}</span>
        {parent ? <span className="ag-worktree-dir">{parent}</span> : null}
      </div>
      <div className="ag-worktree-ref" role="gridcell">
        {row.branch ? (
          <span className="ag-worktree-branch">{row.branch}</span>
        ) : row.bare ? (
          <span className="ag-worktree-flag">{copy('worktree.bare')}</span>
        ) : row.detached ? (
          <span className="ag-worktree-flag">{copy('worktree.detached')}</span>
        ) : (
          <span className="ag-worktree-flag">{copy('worktree.noBranch')}</span>
        )}
        {row.head ? (
          <Tooltip title={row.head}>
            <span className="ag-worktree-hash">{shortHash(row.head)}</span>
          </Tooltip>
        ) : null}
      </div>
      <div className="ag-worktree-flags" role="gridcell">
        {/* First in the cell: the dirty column is the one tag whose meaning changes what the
            reader should do next (2.9.2 「路径 + 分支 + dirty 标记」), while the tags after it
            only describe the registration. `badge === null` renders nothing at all — see
            `worktreeDirtyBadge`: an unanswered row must not acquire a claim. */}
        {badge && BadgeIcon ? (
          <Tooltip title={copy(badge.hintKey)}>
            <span className={`ag-worktree-tag ${badge.tone}`}>
              <BadgeIcon className="ag-worktree-tag-icon" />
              {copy(badge.messageKey)}
            </span>
          </Tooltip>
        ) : null}
        {row.main ? <span className="ag-worktree-tag is-main">{copy('worktree.main')}</span> : null}
        {row.current ? <span className="ag-worktree-tag is-current">{copy('worktree.current')}</span> : null}
        {row.locked ? (
          <Tooltip title={row.lockReason ? row.lockReason : copy('worktree.lockedTag')}>
            <span className="ag-worktree-tag is-locked">{copy('worktree.lockedTag')}</span>
          </Tooltip>
        ) : null}
        {row.prunable ? (
          <Tooltip title={copy('worktree.prunableHint')}>
            <span className="ag-worktree-tag is-prunable">{copy('worktree.prunable')}</span>
          </Tooltip>
        ) : null}
      </div>
      {/* The action cell is a gridcell too: the reflog and credentials rows set the
          precedent that a cell hosting buttons keeps its role. Enter never reaches
          this cell — `open` is gated and remove is a write verb the hook contract
          keeps off the keyboard. */}
      <div className="ag-worktree-actions" role="gridcell">
        <Tooltip title={row.bare ? copy('worktree.bareOpenHint') : copy('worktree.openHint')}>
          <span className="ag-icon-btn-shell">
            <IconButton
              title={copy('worktree.open')}
              icon={<ExportOutlined />}
              disabled={row.bare}
              onClick={onOpen}
            />
          </span>
        </Tooltip>
        <Tooltip title={removeBlocked ?? copy('worktree.removeHint')}>
          <span className="ag-icon-btn-shell">
            <IconButton
              title={copy('worktree.remove')}
              icon={<DeleteOutlined />}
              danger
              disabled={busy || removeBlocked !== null}
              onClick={onRemove}
            />
          </span>
        </Tooltip>
      </div>
    </div>
  );
}
