import { useEffect, useState, type MouseEvent } from 'react';
import { App as AntApp, Button, Checkbox, Spin, Tooltip } from 'antd';
import {
  AppstoreOutlined,
  CloudDownloadOutlined,
  ReloadOutlined,
  SyncOutlined,
  ThunderboltOutlined,
} from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type { SubmoduleRowDto, SubmoduleStateDto } from '../../api/types';
import { api, toApiError } from '../../api/commands';
import { selectActiveRepo, useAppStore } from '../../store/appStore';
import { useSubmoduleStore, type SubmodulePanel } from '../../store/submoduleStore';
import { messageKeyOf } from '../../lib/repoOps';
import { copyTextSafe } from '../../lib/format';
import { useListNav, type ListNav } from '../../lib/useListNav';
import { EmptyState, IconButton } from '../common/Ui';
import { item, openMenuForEvent } from '../common/ContextMenu';

/**
 * Rows are not virtualised on purpose — the worktree panel records the reasoning
 * (DESIGN.md §3's budget concern is the commit timeline): a repository's gitlink
 * count is bounded by a human decision, and the engine's probe cap assumes the
 * list stays small enough to read at a glance.
 *
 * The read lane has no fallback (every session answers it) but the write lane has
 * none either (`RepoSession::submodule_lane` refuses rather than trying another
 * adapter), so this pane has both a read failure notice and a *latched* write
 * unavailability. The latch is set by an actual `E_SUBMODULE_UNAVAILABLE` refusal
 * because nothing observable before the first click distinguishes the two session
 * shapes — see `submoduleStore.writeUnavailable`.
 */
export function SubmodulePane() {
  const { t } = useTranslation();
  const repoId = useAppStore((state) => state.activeRepoId);
  const panel = useSubmoduleStore((state) => (repoId ? state.byRepo[repoId] : undefined));
  const load = useSubmoduleStore((state) => state.load);
  const copy = (key: string) => t(key, { defaultValue: key });

  useEffect(() => {
    if (repoId) void load(repoId);
  }, [repoId, load]);

  const rows = panel?.list?.submodules ?? [];
  const loading = !panel || panel.state === 'loading';
  const selected = panel?.selected ?? [];
  const busy = panel?.busy === true;
  // The pane-wide half of the disabled-reason logic: everything that blocks a write
  // regardless of which rows are named. The rows get only this half — a row's own
  // button must not be blocked by "select a row first", which is a statement about the
  // batch, not about the row.
  const laneBlocked = laneBlockedReasonOf(panel, busy, copy);
  // One instance for the whole pane: the toolbar button and a row button must not be
  // able to open two confirmations for the same repository.
  const writes = useSubmoduleWrites(repoId);
  // The 4.10 credential posture: the engine masks the URL at the wire boundary,
  // so `credentialsEmbedded` is the only evidence the list carries. Several rows
  // can share the condition; one sentence above the rows beats one badge per row.
  const anyCredential = rows.some((row) => row.credentialsEmbedded);

  const { message } = AntApp.useApp();
  const openRepository = useAppStore((state) => state.openRepository);
  const activeRepo = useAppStore(selectActiveRepo);

  /**
   * Opens the child as its own repository tab — the row's read-mostly verb, now
   * shared by the double-click, the context menu and Enter.
   *
   * Hoisted to the pane because Enter arrives through `useListNav`, which lives
   * where the container lives; the row keeps only the pointer half of the gesture.
   */
  const openChild = async (row: SubmoduleRowDto) => {
    if (!repoId) return;
    // The DTO path is repo-relative with forward slashes (`SubmoduleRowDto.path`),
    // so the join follows CommitPanel's `absolutePath`, same root-trim. Opening it
    // is 2.9.2 采纳 3's 取舍 line: the child becomes a normal repository tab.
    const root = (activeRepo?.root ?? activeRepo?.path ?? '').replace(/[\\/]+$/, '');
    const opened = await openRepository(`${root}/${row.path}`);
    if (!opened) message.error(copy('submodule.openFailed'));
  };

  // DESIGN.md 2.9.3 「列表方向键 + Enter」 for the submodule list. The rows are
  // direct children of the scroller (the pane's notices live above it, not inside
  // it, so the hook's positional `children` indexing stays honest) and nothing is
  // virtualised, so the shared hook applies unchanged.
  const nav = useListNav({
    count: rows.length,
    // Enter means exactly what the double-click means: open the child as a tab.
    // Update and Sync are writes with confirmations and network cost; they stay
    // pointer-and-confirm verbs, reachable from the row's button or menu only.
    onActivate: (index) => {
      const row = rows[index];
      if (row) void openChild(row);
    },
  });

  return (
    <div className="ag-submodule-pane">
      <div className="ag-pane-toolbar">
        <SelectionActions repoId={repoId} rows={rows} writes={writes} />
        <span className="ag-toolbar-spacer" />
        {panel?.list ? (
          <span className="ag-submodule-count">
            {t('submodule.count', { count: rows.length, defaultValue: 'submodule.count' })}
          </span>
        ) : null}
        <IconButton
          title={copy('submodule.refresh')}
          icon={<ReloadOutlined spin={panel?.state === 'loading'} />}
          onClick={() => repoId && void load(repoId)}
        />
      </div>

      {/* The notices live above the scroller, not inside it: the nav hook indexes
          the scroller's children positionally for its page measurement and its
          scrollIntoView, and a notice node ahead of the rows would shift every
          index. They never scrolled with the rows in spirit either — each one is a
          statement about the list, not an item in it. */}
      {panel?.state === 'failed' ? (
        <div className="ag-submodule-notice is-failed">
          {/* The engine key arrives at runtime, so it sits outside the static scan.
              Keys the catalogs do define (parse errors) render their copy; an
              undefined key falls back to the translated generic failure instead of
              a raw key or a hardcoded English sentence. */}
          {t(panel.error ?? 'submodule.failed', { defaultValue: copy('submodule.failed') })}
          {/* A failed read keeps the last-known rows instead of painting an
              empty list, because "this repo has no submodules" is a positive
              claim the failure cannot support (D32) — so the kept rows are
              labelled as possibly stale right where they still show. */}
          {panel.list ? <div className="ag-submodule-stale">{copy('submodule.staleRows')}</div> : null}
        </div>
      ) : panel?.list?.deviationTruncated ? (
        <div className="ag-submodule-notice">{copy('submodule.deviationTruncated')}</div>
      ) : null}

      {/* The write lane is missing while the read lane is healthy, which is the
          one state where the rows below are correct and the buttons beside them
          are not. It says so once, above the rows, rather than as N tooltips. */}
      {panel?.writeUnavailable ? (
        <div className="ag-submodule-notice">{copy('submodule.unavailable')}</div>
      ) : null}

      {anyCredential ? <p className="ag-dialog-warning ag-submodule-credential-warn">{copy('submodule.credentialsWarning')}</p> : null}

      <div
        className="ag-submodule-scroll"
        role="grid"
        aria-label={copy('submodule.tab')}
        {...nav.containerProps}
      >
        {loading && rows.length === 0 ? (
          <div className="ag-submodule-loading">
            <Spin size="small" /> <span>{copy('submodule.loading')}</span>
          </div>
        ) : rows.length === 0 && !loading ? (
          <EmptyState compact icon={<AppstoreOutlined />} title={copy('submodule.empty')} hint={copy('submodule.emptyHint')} />
        ) : (
          <RowList
            repoId={repoId}
            rows={rows}
            selected={selected}
            affected={panel?.affected ?? []}
            laneBlocked={laneBlocked}
            writes={writes}
            nav={nav}
            onOpen={(row) => void openChild(row)}
          />
        )}
      </div>
    </div>
  );
}

/**
 * Why no write can run right now, whatever the selection says.
 *
 * Split from the batch-level reasons because the two are shown in different places
 * and answer different questions: this one is true of the *session* (no write lane)
 * or of the *moment* (a command is already running), so it belongs in every tooltip
 * including a single row's button. The batch reasons below are only meaningful for a
 * button that acts on a selection.
 *
 * Each returns a sentence rather than a boolean because every reason here is one the
 * user can act on (restart with the Git command line, wait for the running command),
 * and DESIGN.md 2.9.3's disabled-with-reason rule means the control stays visible and
 * explains itself instead of disappearing.
 */
function laneBlockedReasonOf(
  panel: SubmodulePanel | undefined,
  busy: boolean,
  copy: (key: string) => string,
): string | null {
  // Checked before everything else: with no lane, "select a row first" would send the
  // user off to do something that cannot help.
  if (panel?.writeUnavailable) return copy('submodule.unavailable');
  if (busy) return copy('submodule.busyHint');
  return null;
}

/** Why the Update button cannot act on the current selection, after the lane checks. */
function updateBatchBlockedReason(
  laneBlocked: string | null,
  selected: string[],
  rows: SubmoduleRowDto[],
  copy: (key: string) => string,
): string | null {
  if (laneBlocked) return laneBlocked;
  if (selected.length === 0) return copy('submodule.selectFirst');
  // A row without `action` is one where git has no safe command (missing gitlink,
  // no manifest entry, mid-conflict), so a batch of only those rows has nothing to
  // run; the state badge and its tooltip are where those states are explained instead.
  if (!rows.some((row) => selected.includes(row.path) && row.action)) {
    return copy('submodule.noActionable');
  }
  return null;
}

/** Why the Sync button cannot act on the current selection, after the lane checks. */
function syncBatchBlockedReason(
  laneBlocked: string | null,
  selected: string[],
  rows: SubmoduleRowDto[],
  copy: (key: string) => string,
): string | null {
  if (laneBlocked) return laneBlocked;
  if (selected.length === 0) return copy('submodule.selectFirst');
  if (!rows.some((row) => selected.includes(row.path) && row.urlSync === 'out_of_sync')) {
    return copy('submodule.syncNotNeeded');
  }
  return null;
}

interface RowListProps {
  repoId: string | null;
  rows: SubmoduleRowDto[];
  selected: string[];
  affected: string[];
  laneBlocked: string | null;
  writes: SubmoduleWrites;
  nav: ListNav;
  onOpen: (row: SubmoduleRowDto) => void;
}

/**
 * Selection lives in the store but the *anchor* for a Shift-click range lives
 * here, because it is only meaningful inside one gesture: the user is naming a
 * contiguous run of rows they can see, and a range across a refresh or a tab
 * switch would name rows they never looked at.
 */
function RowList({
  repoId,
  rows,
  selected,
  affected,
  laneBlocked,
  writes,
  nav,
  onOpen,
}: RowListProps) {
  const [anchor, setAnchor] = useState<number | null>(null);
  const toggle = useSubmoduleStore((state) => state.toggleSelected);
  const setSelected = useSubmoduleStore((state) => state.setSelected);

  const pick = (index: number, path: string, extend: boolean) => {
    if (!repoId) return;
    if (!extend) {
      setAnchor(index);
      toggle(repoId, path);
      return;
    }
    // A range is taken in *display* order and replaces the selection rather than
    // unioning into it: the user is naming the block they just dragged across, and a
    // stale row from an earlier unrelated click would ride along into a write.
    if (anchor === null) {
      setAnchor(index);
      setSelected(repoId, [path]);
      return;
    }
    const [from, to] = anchor <= index ? [anchor, index] : [index, anchor];
    setSelected(
      repoId,
      rows.slice(from, to + 1).map((row) => row.path),
    );
  };

  return (
    <>
      {rows.map((row, index) => (
        <SubmoduleRow
          key={row.path}
          row={row}
          repoId={repoId}
          checked={selected.includes(row.path)}
          affected={affected.includes(row.path)}
          laneBlocked={laneBlocked}
          nav={nav}
          index={index}
          onPick={(extend) => pick(index, row.path, extend)}
          onOpen={() => onOpen(row)}
          onUpdate={writes.runUpdate}
          onSync={writes.runSync}
        />
      ))}
    </>
  );
}

/**
 * The two batch commands, both aimed at the selection.
 *
 * The toolbar verb is "Update" for Init and Update alike because that is git's own
 * word for the one command the engine sends (`submodule update --init --checkout`,
 * and the engine deliberately merges the two labels for that reason); the row's own
 * button carries the precise verb the engine chose in `row.action`, and the
 * confirmation dialog names the network case. Naming every path in the dialog is
 * what the engine's "explicit list, never an empty pathspec" policy buys the UI.
 */
function SelectionActions({
  repoId,
  rows,
  writes,
}: {
  repoId: string | null;
  rows: SubmoduleRowDto[];
  writes: SubmoduleWrites;
}) {
  const { t } = useTranslation();
  const panel = useSubmoduleStore((state) => (repoId ? state.byRepo[repoId] : undefined));
  const setSelected = useSubmoduleStore((state) => state.setSelected);
  const clearSelected = useSubmoduleStore((state) => state.clearSelected);
  const copy = (key: string) => t(key, { defaultValue: key });
  const selected = panel?.selected ?? [];
  const busy = panel?.busy === true;
  const laneBlocked = laneBlockedReasonOf(panel, busy, copy);
  const updateBlockedReason = updateBatchBlockedReason(laneBlocked, selected, rows, copy);
  const syncBlockedReason = syncBatchBlockedReason(laneBlocked, selected, rows, copy);
  const actionable = rows.filter((row) => selected.includes(row.path) && row.action);
  const outOfSync = rows.filter(
    (row) => selected.includes(row.path) && row.urlSync === 'out_of_sync',
  );
  const allChecked = rows.length > 0 && selected.length === rows.length;

  return (
    <>
      <Tooltip title={allChecked ? copy('submodule.clearSelection') : copy('submodule.selectAll')}>
        <Checkbox
          className="ag-submodule-check"
          checked={allChecked}
          // Indeterminate is the honest third state: a partial selection is neither,
          // and showing it unchecked would tell the user their click selected nothing.
          indeterminate={selected.length > 0 && !allChecked}
          disabled={rows.length === 0}
          onChange={(event) => {
            if (!repoId) return;
            if (event.target.checked) setSelected(repoId, rows.map((row) => row.path));
            else clearSelected(repoId);
          }}
        />
      </Tooltip>
      <span className="ag-submodule-selected">
        {t('submodule.selected', { count: selected.length, defaultValue: 'submodule.selected' })}
      </span>
      <Tooltip title={updateBlockedReason ?? undefined}>
        <span className="ag-icon-btn-shell">
          <Button
            size="small"
            type="primary"
            icon={<ThunderboltOutlined />}
            disabled={updateBlockedReason !== null}
            onClick={() =>
              writes.runUpdate({
                paths: actionable.map((row) => row.path),
                skipped: selected.length - actionable.length,
                needsNetwork: actionable.some((row) => row.action === 'init'),
              })
            }
          >
            {copy('submodule.update')}
          </Button>
        </span>
      </Tooltip>
      <Tooltip title={syncBlockedReason ?? copy('submodule.syncHint')}>
        <span className="ag-icon-btn-shell">
          <Button
            size="small"
            icon={<SyncOutlined />}
            disabled={syncBlockedReason !== null}
            onClick={() => writes.runSync(outOfSync.map((row) => row.path))}
          >
            {copy('submodule.sync')}
          </Button>
        </span>
      </Tooltip>
    </>
  );
}

/** What the update confirmation and its request need to know about the selection. */
interface UpdateIntent {
  /** Rows carrying an `action`: exactly what git will be asked to touch. */
  paths: string[];
  /** Selected rows with no safe command, named in the dialog rather than dropped silently. */
  skipped: number;
  /** True when at least one row is an Init, so the click may reach the network. */
  needsNetwork: boolean;
  /** Set only by the retry after git refused a dirty child. */
  force: boolean;
  /** Set only by the retry after git refused a local-folder child URL. */
  localTransport?: boolean;
}

/** The two writes the pane can start, from the toolbar or from one row. */
export interface SubmoduleWrites {
  runUpdate: (intent: Omit<UpdateIntent, 'force'>) => void;
  runSync: (paths: string[]) => void;
}

/**
 * The three write confirmations, in the order the user meets them.
 *
 * Extracted as a hook because every one of them needs `App.useApp()`'s contextual
 * modal and message — the same reason the worktree panel keeps them in the
 * component — and because the row button and the toolbar button run the *same*
 * confirmation with a different subject, which two copies of this code would drift.
 * It is instantiated once, in the pane, and passed down: two instances would mean
 * two modals that could both be opened for one repository.
 *
 * `force` and `localTransport` are never reachable from the first dialog. Both are
 * security- or data-destroying git flags, and the engine's refusal is what reveals
 * that one is needed: it deliberately does not scan a child working tree to predict
 * a refusal (`E_SUBMODULE_CHILD_DIRTY`), and the file-allow override exists per
 * call precisely so that no ambient setting can enable it (D53③ — a global "allow
 * local submodule transport" toggle would turn a per-click decision into a
 * permanent one). So the cost is offered only after git has actually refused, and
 * each dialog names what the flag spends.
 */
function useSubmoduleWrites(repoId: string | null): SubmoduleWrites {
  const { t } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const mutate = useSubmoduleStore((state) => state.mutate);
  const load = useSubmoduleStore((state) => state.load);
  const copy = (key: string) => t(key, { defaultValue: key });

  // A pane with no open repository can still be mounted for one frame while a tab
  // closes, so the writes exist and do nothing rather than being `undefined` — the
  // controls are already disabled in that state (`writeBlockedReason` covers it via
  // the absent panel), so this arm is unreachable from a click.
  if (!repoId) return { runUpdate: () => undefined, runSync: () => undefined };
  const id = repoId;

  /**
   * Shows git's refusal and re-reads the list.
   *
   * The refresh after a refusal is the point, not decoration: `update` is a
   * partially-applied operation (an Init can clone the child and then fail to check
   * out the recorded commit), so what the user needs after a refusal is git's answer
   * now, not the rows from before the click. Same posture as the worktree panel's
   * `refuse`.
   */
  const refuse = (failure: unknown) => {
    message.error(copy(messageKeyOf(failure)));
    void load(id);
  };

  const applyUpdate = async (intent: UpdateIntent) => {
    try {
      const result = await mutate(id, {
        type: 'submoduleUpdate',
        repoId: id,
        request: {
          paths: intent.paths,
          force: intent.force,
          // Absent, not `true`: the engine substitutes the global `git.runHooks`
          // setting on the router (Router::submodule_update), and hardcoding `true`
          // here would silently overrule a user who turned hooks off. Same posture
          // as WorktreeAddDialog.
          localTransport: intent.localTransport === true,
        },
      });
      if (!result) return;
      message.success(copy('submodule.updateDone'));
    } catch (failure) {
      const apiError = toApiError(failure);
      // Two refusals, two different second chances, and they must not be conflated:
      // a dirty child is worth a Force, a blocked local transport is worth an
      // explicit allowance. Offering the wrong one invites the user to spend the
      // wrong cost.
      if (intent.force || intent.localTransport) {
        refuse(failure);
        return;
      }
      if (apiError.code === 'E_SUBMODULE_CHILD_DIRTY') {
        offerForce(intent, 'submodule.forceTitle', 'submodule.forceBody');
        return;
      }
      if (apiError.code === 'E_SUBMODULE_CHILD_UNTRACKED') {
        // Force here deletes a file that exists in no commit, so the engine's own
        // sentence tells the user to deal with it inside the child first. Offering
        // the button anyway would be offering to destroy something unrecoverable
        // without asking them to look at it; the confirmation's title says which.
        offerForce(intent, 'submodule.forceUntrackedTitle', 'submodule.forceUntrackedBody');
        return;
      }
      // Offered on the refusal rather than predicted: which children git will try to
      // *clone* (the only step the file-allow override can unblock) follows from the
      // child's state at the moment git runs, not from the row's state when it was
      // listed — a child that populated in between changes the answer.
      if (apiError.code === 'E_SUBMODULE_TRANSPORT_BLOCKED') {
        offerLocalTransport(intent);
        return;
      }
      refuse(failure);
    }
  };

  const offerForce = (intent: UpdateIntent, titleKey: string, bodyKey: string) => {
    modal.confirm({
      title: copy(titleKey),
      content: <ConfirmBody paths={intent.paths} hintKey={bodyKey} />,
      okText: copy('submodule.forceOk'),
      cancelText: copy('context.cancel'),
      okButtonProps: { danger: true },
      onOk: () => applyUpdate({ ...intent, force: true }),
    });
  };

  const offerLocalTransport = (intent: UpdateIntent) => {
    modal.confirm({
      title: copy('submodule.transportTitle'),
      content: <ConfirmBody paths={intent.paths} hintKey="submodule.transportBody" />,
      okText: copy('submodule.transportOk'),
      cancelText: copy('context.cancel'),
      onOk: () => applyUpdate({ ...intent, force: true, localTransport: true }),
    });
  };

  const runUpdate = (intent: Omit<UpdateIntent, 'force'>) => {
    if (intent.paths.length === 0) return;
    modal.confirm({
      title: copy('submodule.updateTitle'),
      content: (
        <ConfirmBody
          paths={intent.paths}
          skipped={intent.skipped}
          hintKey={intent.needsNetwork ? 'submodule.updateBodyNetwork' : 'submodule.updateBody'}
        />
      ),
      okText: copy('submodule.update'),
      cancelText: copy('context.cancel'),
      onOk: () => applyUpdate({ ...intent, force: false }),
    });
  };

  const runSync = (paths: string[]) => {
    if (paths.length === 0) return;
    modal.confirm({
      title: copy('submodule.syncTitle'),
      // Sync is the one write here that is not trust-gated and moves no checkout,
      // but it rewrites config in two files (the parent's `submodule.<name>.url`
      // and the child's `remote.origin.url`), so the dialog says which two — that is
      // what makes the change reviewable instead of mysterious.
      content: <ConfirmBody paths={paths} hintKey="submodule.syncBody" />,
      okText: copy('submodule.sync'),
      cancelText: copy('context.cancel'),
      onOk: async () => {
        try {
          const result = await mutate(id, {
            type: 'submoduleSync',
            repoId: id,
            request: { paths },
          });
          if (!result) return;
          message.success(copy('submodule.syncDone'));
        } catch (failure) {
          refuse(failure);
        }
      },
    });
  };

  return { runUpdate, runSync };
}

/**
 * A confirmation body: the paths about to be touched, then the cost.
 *
 * The paths come first and wrap instead of ellipsising because the danger these
 * dialogs guard against is *scope* — a batch that quietly includes a repository the
 * user did not mean — and the engine's explicit-pathspec policy exists so that this
 * list is exactly the set git will act on. One line each, in selection order.
 */
function ConfirmBody({
  paths,
  hintKey,
  skipped,
}: {
  paths: string[];
  hintKey: string;
  skipped?: number;
}) {
  const { t } = useTranslation();
  return (
    <div className="ag-submodule-confirm">
      <ul className="ag-submodule-confirm-list">
        {paths.map((path) => (
          <li key={path}>{path}</li>
        ))}
      </ul>
      {skipped && skipped > 0 ? (
        <div className="ag-submodule-confirm-skipped">
          {t('submodule.skipped', { count: skipped, defaultValue: 'submodule.skipped' })}
        </div>
      ) : null}
      <div className="ag-submodule-confirm-hint">{t(hintKey, { defaultValue: hintKey })}</div>
    </div>
  );
}

/**
 * Git's own status column letters (`git submodule status`), kept as the glyph so
 * the badge cross-reads with terminal output. The engine's letters are
 * deviation-prefixed rather than lifecycle-tagged, so this state→letter mapping
 * is a UI decision; the tooltip (`submodule.state.*`) carries the explanation.
 */
const STATE_LETTER: Record<SubmoduleStateDto, string> = {
  populated: '·',
  uninitialized: '-',
  missing: '!',
  unconfigured: '?',
  merge_conflicted: 'U',
};

/**
 * The badge's colour is the state's meaning in tokens (see panels.css): green
 * answers "working", amber answers "needs your action", red answers "broken".
 */
function stateBadgeClass(state: SubmoduleStateDto): string {
  switch (state) {
    case 'populated':
      return 'is-populated';
    case 'uninitialized':
      return 'is-uninitialized';
    case 'missing':
      return 'is-missing';
    case 'unconfigured':
      return 'is-unconfigured';
    case 'merge_conflicted':
      return 'is-conflicted';
  }
}

interface RowProps {
  row: SubmoduleRowDto;
  repoId: string | null;
  checked: boolean;
  affected: boolean;
  /** Why every write is blocked right now (no lane / a write is running). */
  laneBlocked: string | null;
  nav: ListNav;
  index: number;
  onPick: (extend: boolean) => void;
  onOpen: () => void;
  onUpdate: (intent: { paths: string[]; skipped: number; needsNetwork: boolean }) => void;
  onSync: (paths: string[]) => void;
}

function SubmoduleRow({
  row,
  repoId,
  checked,
  affected,
  laneBlocked,
  nav,
  index,
  onPick,
  onOpen,
  onUpdate,
  onSync,
}: RowProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const copy = (key: string) => t(key, { defaultValue: key });

  const needsSync = row.urlSync === 'out_of_sync';
  // The pane-wide reason wins over the row's own: telling someone to fix a mid-merge
  // conflict when the real blocker is a running clone would send them looking in the
  // wrong place. `row.action` is authoritative for *whether* there is a command (the
  // engine decides it in `SubmoduleView::action`); the per-state sentences only explain
  // a state the engine left unlabeled, and `submodule.noActionGeneric` keeps a state
  // added by a newer engine from disabling the button in silence.
  const noActionKey = noActionReasonKey(row.state);
  const actionReason =
    laneBlocked ??
    (row.action ? null : copy(noActionKey ?? 'submodule.noActionGeneric'));
  // A row whose registration matches the manifest has nothing to sync, so the badge is
  // absent entirely (see the flags column); this only answers for the menu entry.
  const syncReason = laneBlocked ?? (needsSync ? null : copy('submodule.syncNotNeeded'));

  const reveal = () => {
    if (!repoId) return;
    void api.repoReveal(repoId, row.path).catch(() => message.error(copy('diff.revealFailed')));
  };

  const openMenu = (event: MouseEvent) => {
    const entries = [
      item({
        id: 'update',
        label: row.action ? copy(`submodule.action.${row.action}`) : copy('submodule.update'),
        disabled: actionReason !== null,
        hint: actionReason ?? undefined,
        onSelect: () =>
          onUpdate({ paths: [row.path], skipped: 0, needsNetwork: row.action === 'init' }),
      }),
    ];
    if (needsSync) {
      entries.push(
        item({
          id: 'sync',
          label: copy('submodule.sync'),
          disabled: syncReason !== null,
          hint: syncReason ?? undefined,
          onSelect: () => onSync([row.path]),
        }),
      );
    }
    openMenuForEvent(event, [
      ...entries,
      item({ id: 'reveal', label: t('context.reveal'), onSelect: reveal }),
      item({ id: 'copy-path', label: t('context.copyPath'), onSelect: () => void copyTextSafe(row.path) }),
      item({ id: 'open-tab', label: copy('submodule.openTab'), onSelect: () => onOpen() }),
    ]);
  };

  return (
    <div
      role="row"
      className={`ag-submodule-row ${checked ? 'is-selected' : ''} ${affected ? 'is-affected' : ''}${nav.isActive(index) ? ' is-active' : ''}`}
      // Single click selects, because the checkboxes beside the rows only make sense
      // as part of a click target: aiming a batch at a list you cannot click is how a
      // panel ends up with one checkbox per row that nobody uses. Double-click still
      // opens the child as its own repository tab (2.9.2 采纳 3), and the two clicks a
      // double-click delivers toggle the same path twice, so it lands exactly where it
      // started — the open gesture never changes the selection behind the user's back.
      // `rowProps` before the host's handlers: its `aria-selected` is the arrow-key
      // highlight, and the checkbox stays the user's selection — the FileHistoryDialog
      // split, with `checked` as the honest selection value the class name already
      // carries.
      {...nav.rowProps(index)}
      aria-selected={checked}
      onClick={(event) => onPick(event.shiftKey)}
      onDoubleClick={onOpen}
      onContextMenu={openMenu}
      title={row.path}
    >
      {/* The checkbox stops the row's own click so a checkbox click cannot also
          toggle through the row handler and cancel itself out. The cell wrapper is a
          div rather than `role` on the Checkbox because AntD forwards unknown props to
          the inner input, where a gridcell role would overwrite the checkbox's own. */}
      <div className="ag-submodule-check" role="gridcell">
        <Checkbox
          checked={checked}
          onClick={(event) => event.stopPropagation()}
          onChange={() => onPick(false)}
        />
      </div>
      <div className="ag-submodule-main" role="gridcell">
        <Tooltip title={t(`submodule.state.${row.state}`, { defaultValue: row.state })}>
          <span className={`ag-submodule-tag ${stateBadgeClass(row.state)}`}>{STATE_LETTER[row.state]}</span>
        </Tooltip>
        <span className="ag-submodule-path">{row.path}</span>
        {/* The name is `git submodule sync`'s addressing unit; it repeats the
            folder name in the common case, so it only earns column space when it
            differs from the last path segment. */}
        {row.name && row.name !== lastSegment(row.path) ? <span className="ag-submodule-name">{row.name}</span> : null}
      </div>

      <div className="ag-submodule-detail" role="gridcell">
        {row.branch ? <span className="ag-submodule-branch">{row.branch}</span> : null}
        {row.url ? (
          <span className="ag-submodule-url" title={row.url}>
            {row.url}
          </span>
        ) : (
          // No URL is a fact about the row (unconfigured has no manifest), not an
          // empty cell: it says so in the slot the URL would occupy.
          <span className="ag-submodule-url ag-submodule-url-missing">{copy('submodule.noUrl')}</span>
        )}
        {row.describe ? <span className="ag-submodule-describe">{row.describe}</span> : null}
      </div>

      <div className="ag-submodule-flags" role="gridcell">
        {/* `+` (HEAD vs the index gitlink) and the ↑/↓ class (HEAD vs the
            *recorded* commit) stay separate badges — the DTO notes they disagree
            daily in real repositories, and merging them would hide which one the
            user is looking at. */}
        {row.headDiffersFromIndex ? (
          <Tooltip title={copy('submodule.headDiffers')}>
            <span className="ag-submodule-flag is-glyph">+</span>
          </Tooltip>
        ) : null}
        {row.dirty ? (
          <Tooltip title={copy('submodule.dirtyHint')}>
            <span className="ag-submodule-flag is-dirty">{copy('submodule.dirty')}</span>
          </Tooltip>
        ) : null}
        {row.state === 'merge_conflicted' ? (
          <Tooltip title={copy('submodule.conflictHint')}>
            <span className="ag-submodule-flag is-conflict">{copy('submodule.conflict')}</span>
          </Tooltip>
        ) : null}
        <DeviationBadge row={row} />
        {/* Only `out_of_sync` renders anything. `unknown` and `relative` are deliberate
            silences: the first means no comparison was possible, the second means git
            registered its *resolution* of a relative manifest URL so the two strings
            cannot be compared at all. A badge there would be a claim about the child's
            remote that the measurement cannot support. */}
        {needsSync ? (
          <Tooltip
            title={
              <span className="ag-tooltip-content">
                <span>{copy('submodule.urlOutOfSync')}</span>
                {row.registeredUrl ? (
                  <span className="ag-tooltip-shortcut">{row.registeredUrl}</span>
                ) : null}
              </span>
            }
          >
            <span className="ag-icon-btn-shell">
              <IconButton
                title={copy('submodule.sync')}
                icon={<SyncOutlined />}
                disabled={syncReason !== null}
                onClick={(event) => {
                  event.stopPropagation();
                  onSync([row.path]);
                }}
              />
            </span>
          </Tooltip>
        ) : null}
        {row.action ? (
          <Tooltip title={actionReason ?? copy(`submodule.actionHint.${row.action}`)}>
            <span className="ag-icon-btn-shell">
              <IconButton
                title={copy(`submodule.action.${row.action}`)}
                icon={row.action === 'init' ? <CloudDownloadOutlined /> : <ThunderboltOutlined />}
                disabled={actionReason !== null}
                onClick={(event) => {
                  event.stopPropagation();
                  onUpdate({ paths: [row.path], skipped: 0, needsNetwork: row.action === 'init' });
                }}
              />
            </span>
          </Tooltip>
        ) : null}
      </div>
    </div>
  );
}

/**
 * The reason a state carries no `action`, keyed by the state that produces it.
 *
 * An exhaustive switch rather than a lookup table because `populated` and
 * `uninitialized` are the two states the engine *does* label (`SubmoduleView::action`)
 * and returning `null` for them from a table of five strings would mean two dead
 * entries someone later "fixes" by inventing copy. Each sentence states the fix the
 * user can apply, which is what the engine's refusal reasons say (see the state
 * table's comments); the conflict arm points at the conflict flow rather than
 * promising this command.
 */
function noActionReasonKey(state: SubmoduleStateDto): string | null {
  switch (state) {
    case 'populated':
    case 'uninitialized':
      return null;
    case 'missing':
      return 'submodule.noAction.missing';
    case 'unconfigured':
      return 'submodule.noAction.unconfigured';
    case 'merge_conflicted':
      return 'submodule.noAction.merge_conflicted';
  }
}

function lastSegment(path: string): string {
  const index = path.lastIndexOf('/');
  return index >= 0 ? path.slice(index + 1) : path;
}

/**
 * ↑/↓ counts plus the class word. `unknown` is a rendered badge, never an empty
 * slot and never "in sync": absence of counts means absence of a probe (D32),
 * and the row says exactly that. `matching` only claims the checkout equals the
 * recorded commit — a submodule checkout is a detached HEAD, so it must not read
 * as "up to date with a branch".
 */
function DeviationBadge({ row }: { row: SubmoduleRowDto }) {
  const { t } = useTranslation();
  const copy = (key: string) => t(key, { defaultValue: key });
  const classLabel = copy(`submodule.class.${row.deviationClass}`);
  const counts = row.deviation;

  if (row.deviationClass === 'unknown' || !counts) {
    return (
      <Tooltip title={copy('submodule.unknownHint')}>
        <span className="ag-submodule-flag is-unknown">{classLabel}</span>
      </Tooltip>
    );
  }
  if (row.deviationClass === 'matching') {
    return (
      <Tooltip title={copy('submodule.matchingHint')}>
        <span className="ag-submodule-flag is-matching">{classLabel}</span>
      </Tooltip>
    );
  }
  return (
    <Tooltip title={copy(`submodule.classHint.${row.deviationClass}`)}>
      <span className={`ag-submodule-flag is-${row.deviationClass}`}>
        {counts.ahead > 0 ? <span className="ag-ahead">↑{counts.ahead}</span> : null}
        {counts.behind > 0 ? <span className="ag-behind">↓{counts.behind}</span> : null}
        <span className="ag-submodule-class-word">{classLabel}</span>
      </span>
    </Tooltip>
  );
}
