import { useEffect, useMemo, useState } from 'react';
import { App as AntApp, Button, Modal, Select, Spin } from 'antd';
import { SwapOutlined, HistoryOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type { BranchTreeDto, CommitDto, RestoreOutcomeDto } from '../../api/types';
import { api } from '../../api/commands';
import { useAppStore } from '../../store/appStore';
import { useDiffStore } from '../../store/diffStore';
import { useLogStore } from '../../store/logStore';
import { formatDateTime, shortHash } from '../../lib/format';
import { HISTORY_PAGE_SIZE } from '../../lib/historyPage';
import { PATH_LIST_CONFIRM_WIDTH } from '../../lib/dialogWidth';
import { refreshRepoState } from '../../lib/repoOps';
import { messageKeyOf } from '../../lib/repoOps';
import { useListNav } from '../../lib/useListNav';
import { EmptyState } from '../common/Ui';

export interface FileHistoryDialogProps {
  open: boolean;
  path: string;
  onClose: () => void;
}

/**
 * The column header is the list's first child, so it occupies physical row 0 and
 * is not a revision. Everything the keyboard does is addressed by physical index
 * — the container's children are what `scrollIntoView` and the page arithmetic
 * walk — so the destination test is where that offset lives rather than at each
 * call site (same treatment as `HEADER_ROWS` in ReflogDialog.tsx).
 */
const HEADER_ROWS = 1;

/** Sentinel for the `null` rev: the dialog's Select value is always a string. */
const CURRENT_HEAD = '';

/** One choice in the file-history scope select (DESIGN.md 5.5). */
export interface FileHistoryScopeOption {
  value: string;
  label: string;
}

/**
 * Build the scope select's options from the branch tree the log already holds:
 * the current HEAD (sentinel, sent as no `rev`), every local and remote branch,
 * and every tag. Values are full ref names, which git accepts as a single
 * revision tip; nothing here can produce a range expression.
 */
export function fileHistoryScopeOptions(
  tree: BranchTreeDto | null,
  t: (key: string, options?: Record<string, unknown>) => string,
): FileHistoryScopeOption[] {
  const options: FileHistoryScopeOption[] = [
    {
      value: CURRENT_HEAD,
      label: tree?.head
        ? t('fileHistory.scopeCurrentHeadNamed', { branch: tree.head })
        : t('fileHistory.scopeCurrentHead'),
    },
  ];
  if (!tree) return options;
  for (const branch of tree.local) {
    options.push({
      value: `refs/heads/${branch.name}`,
      label: t('fileHistory.scopeLocal', { name: branch.name }),
    });
  }
  for (const group of tree.remotes) {
    for (const branch of group.branches) {
      options.push({
        value: `refs/remotes/${group.remote}/${branch.name}`,
        label: t('fileHistory.scopeRemote', { name: `${group.remote}/${branch.name}` }),
      });
    }
  }
  for (const tag of tree.tags) {
    options.push({
      value: `refs/tags/${tag.name}`,
      label: t('fileHistory.scopeTag', { name: tag.name }),
    });
  }
  return options;
}

/** The blank state a (re)opened or re-scoped history starts from. */
export interface FileHistoryWindowReset {
  commits: CommitDto[];
  hasMore: boolean;
  selected: string[];
  error: string | null;
  reversed: boolean;
  restoring: boolean;
}

/**
 * Switching scope is a new history: rows, selection, pagination, comparison
 * direction and stale error all belong to the previous scope and must clear.
 */
export function resetFileHistoryWindow(): FileHistoryWindowReset {
  return {
    commits: [],
    hasMore: false,
    selected: [],
    error: null,
    reversed: false,
    restoring: false,
  };
}

/**
 * File History (DESIGN.md 2.12.5 / 2.12.6 / 2.14.2): graph-less commits for one
 * path. Shift/Ctrl-click selects up to two revisions; Compare opens one diff tab
 * per revision — each showing that revision against its parent commit — and
 * activates the pair's left side. Swap flips which revision is left
 * (2.14.2 文件历史两版本「可交换左右」).
 *
 * Deliberately not a single A-vs-B tab: the diff store's tab kinds are
 * `worktree` and `commit`, and the engine's commit diff always compares against
 * the first parent, so an arbitrary two-revision content diff needs a new tab
 * kind and command first. The footer therefore names the pair as the two
 * revisions it is — no copy claims they are subtracted from each other.
 */
export function FileHistoryDialog({ open, path, onClose }: FileHistoryDialogProps) {
  const { t, i18n } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const openCommitDiff = useDiffStore((state) => state.openCommitDiff);
  // The log already loads the branch tree; file history reuses it rather than
  // firing a second listing for its scope select. `null` is the original
  // HEAD-scoped request.
  const branchTree = useLogStore((state) => state.branchTree);
  const [scopeRev, setScopeRev] = useState<string | null>(null);
  const [commits, setCommits] = useState<CommitDto[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Whether the engine's answer continued past the page (DESIGN.md 4.5). Kept beside
  // the rows rather than derived from them: `commits.length === HISTORY_PAGE_SIZE`
  // looks equivalent but reads "complete" for a file whose history is exactly one
  // page deep, which is the silent-truncation failure this field exists to remove.
  const [hasMore, setHasMore] = useState(false);
  const [selected, setSelected] = useState<string[]>([]);
  const [reversed, setReversed] = useState(false);
  const [restoring, setRestoring] = useState(false);

  // A scope belongs to one opening of the dialog. Closing forgets it, so the
  // next file starts on Current HEAD again rather than a branch chosen for
  // another file.
  useEffect(() => {
    if (!open) setScopeRev(null);
  }, [open]);

  useEffect(() => {
    if (!open || !repoId || !path) return;
    let cancelled = false;
    // Every fetch starts a fresh window: the previous scope's rows, its selected
    // pair (Compare/Take would otherwise act on commits no longer listed),
    // pagination, direction and stale error must all go. `scopeRev` is in the
    // dependency list below, so choosing another branch runs this reset again.
    const blank = resetFileHistoryWindow();
    setLoading(true);
    setError(blank.error);
    setCommits(blank.commits);
    setHasMore(blank.hasMore);
    setSelected(blank.selected);
    setReversed(blank.reversed);
    setRestoring(blank.restoring);
    void api
      .dispatch({ type: 'fileHistory', repoId, path, rev: scopeRev, limit: HISTORY_PAGE_SIZE })
      .then((result) => {
        if (cancelled) return;
        setCommits(result.commits);
        setHasMore(result.hasMore);
        setLoading(false);
      })
      .catch((failure: unknown) => {
        if (cancelled) return;
        setError(messageKeyOf(failure));
        setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [open, repoId, path, scopeRev]);

  const openCommit = (commit: CommitDto) => {
    if (!repoId) return;
    openCommitDiff(repoId, commit.id, path);
    message.info(t('fileHistory.opened', { hash: shortHash(commit.id) }));
  };

  /**
   * The selected pair as a left/right pair. The `commits` array is the file
   * history's own walk order (newest first), which is chronology the engine
   * established; commit timestamps are not (ties on amended/squashed commits).
   * Default direction is old → new, the same `old..new` reading direction the
   * compare view uses; the swap button flips it (2.14.2「可交换左右」).
   */
  const pair = useMemo(() => {
    const chosen = commits.filter((commit) => selected.includes(commit.id));
    if (chosen.length !== 2) return null;
    const [newer, older] = chosen;
    return reversed ? { left: newer, right: older } : { left: older, right: newer };
  }, [commits, selected, reversed]);

  const toggle = (commit: CommitDto, event: React.MouseEvent) => {
    // A new selection is a new pair; the direction the previous one was
    // arranged in does not carry over.
    setReversed(false);
    setSelected((current) => {
      if (event.ctrlKey || event.metaKey) {
        return current.includes(commit.id)
          ? current.filter((id) => id !== commit.id)
          : [...current.slice(-1), commit.id];
      }
      if (event.shiftKey && current.length > 0) {
        const anchor = commits.findIndex((entry) => entry.id === current[current.length - 1]);
        const target = commits.findIndex((entry) => entry.id === commit.id);
        if (anchor >= 0 && target >= 0) {
          const [from, to] = anchor < target ? [anchor, target] : [target, anchor];
          return commits.slice(from, to + 1).map((entry) => entry.id).slice(-2);
        }
      }
      return [commit.id];
    });
  };

  const compare = () => {
    if (!repoId || !pair) return;
    // `openCommitDiff` activates the tab it opens last, so the right side opens
    // first: the left revision the footer names is the diff the user lands on.
    openCommitDiff(repoId, pair.right.id, path);
    openCommitDiff(repoId, pair.left.id, path);
    message.success(t('fileHistory.compareOpened'));
  };

  /**
   * 「取得此版本」 (DESIGN.md 2.12). One selected commit + this dialog's own path is
   * the whole request; a two-revision selection has no single answer to "which
   * version", so the button rides the one-commit case.
   *
   * The decision authority is the engine, not this component: the button is simply
   * absent while nothing is selected, but every outcome the lane can return is
   * rendered here anyway — including `empty_selection` — because the same dispatch
   * is reachable from other surfaces and the UI must not pretend to be the guard.
   */
  const takeVersion = async (commitId: string, confirm: boolean) => {
    if (!repoId) return;
    setRestoring(true);
    try {
      const outcome = await api.dispatch({
        type: 'restoreFromCommit',
        repoId,
        commit: commitId,
        paths: [path],
        confirm,
      });
      renderOutcome(repoId, commitId, outcome);
    } catch (failure: unknown) {
      // Errors ride the engine's key channel (invalid oid/path, engine refusals
      // that *are* errors); the same key-first, key-fallback display the load
      // failure above uses — never a raw key as text when copy exists.
      const key = messageKeyOf(failure);
      message.error(t(key, { defaultValue: key }));
    } finally {
      setRestoring(false);
    }
  };

  const renderOutcome = (activeRepoId: string, commitId: string, outcome: RestoreOutcomeDto) => {
    switch (outcome.type) {
      case 'empty_selection':
        // The engine's own answer to an empty selection; shown, not swallowed.
        message.warning(t('fileHistory.takeEmpty'));
        return;
      case 'unusable': {
        // The engine guarantees each group answers exactly one key: absent paths
        // `restore.missing_in_commit`, folder/submodule paths `restore.not_a_file`
        // (domain restore.rs `TreeEntry::message_key`). Group *is* the key.
        const parts: string[] = [];
        if (outcome.missing.length > 0) {
          parts.push(`${t('restore.missing_in_commit')}: ${outcome.missing.join(', ')}`);
        }
        if (outcome.notFiles.length > 0) {
          parts.push(`${t('restore.not_a_file')}: ${outcome.notFiles.join(', ')}`);
        }
        message.warning(parts.join('\n'));
        return;
      }
      case 'refused':
        // One reason key shared by every listed path (assess short-circuits per
        // class), so one sentence plus the path list says everything.
        message.warning(`${t(outcome.reasonKey)}: ${outcome.paths.join(', ')}`);
        return;
      case 'needs_confirmation':
        askConfirmation(commitId, outcome);
        return;
      case 'done':
        // The count is the engine's plan number. The router emitted the fresh
        // snapshot already; the stash lane needs the stash list re-read and the
        // open diff tabs invalidated, which is what refreshRepoState does.
        message.success(t('fileHistory.takeDone', { count: outcome.written }));
        void refreshRepoState(activeRepoId, { stash: outcome.stashed });
        return;
    }
  };

  /**
   * The confirmation the engine asked for (needs_confirmation). The blocked list
   * is the engine's capped preview plus its honest total (`truncated` forces the
   * 「等 N 个」 tail so a capped list never reads as complete). `creates` gets a
   * count line, not a list — appearing files are non-destructive and would dilute
   * the yes/no question. 「保留副本并继续」 re-sends the *identical* request with
   * `confirm: true`; the engine re-decides from live state, it is not a UI-side
   * bypass of the decision.
   */
  const askConfirmation = (
    commitId: string,
    plan: Extract<RestoreOutcomeDto, { type: 'needs_confirmation' }>,
  ) => {
    const remaining = Math.max(0, plan.blockedCount - plan.blocked.length);
    modal.confirm({
      title: t('fileHistory.takeConfirmTitle', { hash: shortHash(commitId) }),
      icon: null,
      width: PATH_LIST_CONFIRM_WIDTH,
      content: (
        <div>
          <div>{t('fileHistory.takeRiskLead')}</div>
          <ul className="ag-dialog-risk-list">
            {plan.blocked.map((row) => (
              <li key={row.path}>{row.path}</li>
            ))}
          </ul>
          {plan.truncated ? (
            <div>{t('fileHistory.takeMore', { count: remaining })}</div>
          ) : null}
          {plan.creates.length > 0 ? (
            <div>{t('fileHistory.takeCreates', { count: plan.creates.length })}</div>
          ) : null}
          <div>{t('fileHistory.takeStashNote')}</div>
        </div>
      ),
      okText: t('fileHistory.takeConfirmOk'),
      cancelText: t('context.cancel'),
      onOk: () => takeVersion(commitId, true),
    });
  };

  /** Exactly one selected row is a version to take; two rows is a comparison. */
  const sole = selected.length === 1 ? commits.find((c) => c.id === selected[0]) : undefined;

  // Enter mirrors double-click: opening this one revision's diff is the row's
  // read-only verb (a diff tab plus a toast). The write verbs of this dialog —
  // 「取得此版本」 and Compare — stay on footer buttons and are never reachable
  // from the row keyboard. Selection (up to two revisions for compare) stays
  // mouse-only because range selection has no keyboard analogue here.
  const nav = useListNav({
    count: commits.length + HEADER_ROWS,
    isDestination: (index) => index >= HEADER_ROWS,
    onActivate: (index) => {
      const commit = commits[index - HEADER_ROWS];
      if (commit) openCommit(commit);
    },
  });

  // Scope labels follow the stored branch tree and the active UI language.
  const scopeOptions = useMemo(
    () => fileHistoryScopeOptions(branchTree, t),
    [branchTree, t, i18n.language],
  );
  const scopeLabel =
    scopeRev === null
      ? branchTree?.head
        ? t('fileHistory.scopeCurrentHeadNamed', { branch: branchTree.head })
        : t('fileHistory.scopeCurrentHead')
      : (scopeOptions.find((option) => option.value === scopeRev)?.label ?? scopeRev);

  const footer = selected.length > 0 ? (
    <div className="ag-filehistory-footer">
      {pair ? (
        <span className="ag-filehistory-pair">
          {t('fileHistory.pairLabel', {
            left: shortHash(pair.left.id),
            right: shortHash(pair.right.id),
          })}
        </span>
      ) : null}
      <span className="ag-filehistory-selected">
        {t('fileHistory.selected', { count: selected.length })}
      </span>
      {/*
        The swap is the two-version control the diff viewer cannot offer yet: its
        tabs are single-revision (each vs. its predecessor), so ordering the pair
        is the one direction choice the flow still owns.
      */}
      <Button
        size="small"
        icon={<SwapOutlined />}
        disabled={!pair}
        onClick={() => setReversed((current) => !current)}
      >
        {t('fileHistory.swapSides')}
      </Button>
      <Button size="small" type="primary" disabled={!pair} onClick={compare}>
        {t('fileHistory.compare')}
      </Button>
      {/*
        「取得此版本」 needs exactly one revision — two rows have no single answer to
        "which version". The disabled state is a courtesy, not the guard: the engine
        lane answers EmptySelection for an empty selection no matter who asks, so
        removing the button here can never make an unsafe write safe and does not
        pretend otherwise (the outcome renderer still handles that branch).
      */}
      <Button
        size="small"
        icon={<HistoryOutlined />}
        disabled={!sole}
        title={!sole ? t('fileHistory.takeEmpty') : undefined}
        loading={restoring}
        onClick={() => sole && void takeVersion(sole.id, false)}
      >
        {t('fileHistory.take')}
      </Button>
    </div>
  ) : null;

  return (
    <Modal
      open={open}
      title={t('fileHistory.title', { path, scope: scopeLabel })}
      onCancel={onClose}
      footer={footer}
      width={720}
      destroyOnHidden
      className="ag-filehistory-modal"
    >
      <div className="ag-dialog-hint" style={{ display: 'flex', alignItems: 'center', gap: 'var(--ag-space-3)' }}>
        <span>{t('fileHistory.scopeTitle')}</span>
        <Select<string>
          value={scopeRev ?? CURRENT_HEAD}
          options={scopeOptions}
          onChange={(value) => setScopeRev(value === CURRENT_HEAD ? null : value)}
          aria-label={t('fileHistory.scopeLabel')}
          style={{ minWidth: 220, maxWidth: 360 }}
          popupMatchSelectWidth={false}
        />
      </div>
      <div className="ag-dialog-hint">{t('fileHistory.openHint')}</div>
      {loading ? (
        <div className="ag-dialog-loading">
          <Spin size="small" /> <span>{t('fileHistory.loading')}</span>
        </div>
      ) : error ? (
        <EmptyState title={t('fileHistory.failed')} hint={t(error, { defaultValue: error })} />
      ) : commits.length === 0 ? (
        <EmptyState title={t('fileHistory.empty', { scope: scopeLabel })} />
      ) : (
        <>
          <div
            className="ag-filehistory-list"
            role="grid"
            aria-label={t('fileHistory.title', { path, scope: scopeLabel })}
            {...nav.containerProps}
          >
          {/*
              The column header reuses the row class so its labels land in the same
              grid columns without a new style rule; it is a row of columnheaders,
              excluded from navigation by HEADER_ROWS.
            */}
            <div className="ag-filehistory-row ag-filehistory-head" role="row">
              <span className="ag-filehistory-hash" role="columnheader">
                {t('log.hash')}
              </span>
              <span className="ag-filehistory-summary" role="columnheader">
                {t('reflog.summary')}
              </span>
              <span className="ag-filehistory-author" role="columnheader">
                {t('log.author')}
              </span>
              <span className="ag-filehistory-date" role="columnheader">
                {t('log.date')}
              </span>
            </div>
            {commits.map((commit, position) => {
              const index = position + HEADER_ROWS;
              return (
                <div
                  key={commit.id}
                  role="row"
                  className={`ag-filehistory-row${selected.includes(commit.id) ? ' is-selected' : ''}${
                    nav.isActive(index) ? ' is-active' : ''
                  }`}
                  title={`${commit.summary} · ${commit.authorName}`}
                  {...nav.rowProps(index)}
                  // Selection and highlight are different things: aria-selected is
                  // the compare pair the footer names, the `is-active` ring is
                  // where the arrow keys sit. The hook's default (highlight =
                  // selection) is the wrong truth here, so the host overwrites it
                  // after the spread.
                  aria-selected={selected.includes(commit.id)}
                  onClick={(event) => {
                    toggle(commit, event);
                    nav.setActive(index);
                  }}
                  onDoubleClick={() => openCommit(commit)}
                >
                  <span className="ag-filehistory-hash" role="gridcell">
                    {shortHash(commit.id)}
                  </span>
                  <span className="ag-filehistory-summary" role="gridcell">
                    {commit.summary}
                  </span>
                  <span className="ag-filehistory-author" role="gridcell">
                    {commit.authorName}
                  </span>
                  <span className="ag-filehistory-date" role="gridcell">
                    {formatDateTime(commit.time, i18n.language)}
                  </span>
                </div>
              );
            })}
          </div>
          {/* Outside the scrolling container, and below it: see `.ag-history-more`
              in app.css for why the tail sits under these three lists. */}
          {hasMore ? (
            <p className="ag-dialog-hint ag-history-more">
              {t('fileHistory.truncated', { count: HISTORY_PAGE_SIZE })}
            </p>
          ) : null}
        </>
      )}
    </Modal>
  );
}