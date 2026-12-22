import { useEffect, useState, type ReactNode } from 'react';
import { App as AntApp, Button, Checkbox, Spin, Tooltip } from 'antd';
import {
  CloseOutlined,
  CloudDownloadOutlined,
  CloudUploadOutlined,
  DatabaseOutlined,
  ReloadOutlined,
  ToolOutlined,
} from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type {
  LfsPathStatusDto,
  LfsRunReportDto,
  ObjectLocationDto,
  WorktreeKindDto,
} from '../../api/types';
import { api } from '../../api/commands';
import { useAppStore } from '../../store/appStore';
import { useLfsStore } from '../../store/lfsStore';
import { formatBytes, shortHash } from '../../lib/format';
import { useListNav, type ListNav } from '../../lib/useListNav';
import {
  canClaimNoLfsFiles,
  deliveryKey,
  gateView,
  installControlView,
  nothingToRunKey,
  partialMissing,
  rowAttributionView,
  runReportView,
  truncatedNoticeKey,
  verbButtonState,
  type LfsVerb,
  type VerbButtonState,
} from '../../lib/lfsPanel';
import { EmptyState, IconButton } from '../common/Ui';
import { LfsInstallDialog, LfsPlanDialog, type LfsDialog } from './LfsDialogs';

/**
 * The Git LFS pane (D88): gate, tracked list, and the three transfer verbs.
 *
 * Why a subdirectory with a second file: this lane is the only one whose
 * primary verb needs a whole confirmation dialog of its own (the plan table —
 * a transfer whose scope and byte-count must be quoted before consent), and
 * that dialog shares no state with any other pane. `LfsDialogs.tsx` keeps the
 * two modals beside the one screen that opens them.
 *
 * Why three separate verb buttons instead of one "transfer" dropdown: the
 * three plans have different side-effect levels (fetch touches only the
 * cache, pull OVERWRITES working-tree files, push uploads to a shared
 * remote), and a dropdown hides which one the click will run. The button
 * label is the promise.
 *
 * What the pane must never render: an LFS-unavailable repository as "this
 * repository has no LFS files". That lie has a single enforcement point —
 * `canClaimNoLfsFiles` in lib/lfsPanel.ts — and the failed-read path keeps
 * the stale rows instead of offering the empty state at all (D32).
 */
export function LfsPane() {
  const { t, i18n } = useTranslation();
  const repoId = useAppStore((state) => state.activeRepoId);
  const panel = useLfsStore((state) => (repoId ? state.byRepo[repoId] : undefined));
  const load = useLfsStore((state) => state.load);
  const copy = (key: string) => t(key, { defaultValue: key });

  const [dialog, setDialog] = useState<LfsDialog | null>(null);

  useEffect(() => {
    if (repoId) void load(repoId);
  }, [repoId, load]);

  const rows = panel?.status?.paths ?? [];
  const gate = panel?.status?.gate ?? null;
  const loading = !panel || panel.state === 'loading';
  const failed = panel?.state === 'failed';
  const selected = panel?.selected ?? [];
  const busy = panel?.busy === true;
  const gateBlocked = gate ? gateView(gate).blocked : false;

  // The three verb buttons, computed by the pure predicate in lib/lfsPanel.ts
  // (gate first, then busy, then row eligibility from engine tags only).
  const verbStates: [LfsVerb, VerbButtonState][] = (['fetch', 'pull', 'push'] as LfsVerb[]).map(
    (verb) => [verb, verbButtonState(verb, { gate, rows, busy })],
  );

  const emptyByPredicate = canClaimNoLfsFiles(panel?.status ?? null, failed === true);

  const { message } = AntApp.useApp();
  const revealPath = (path: string) => {
    if (!repoId) return;
    void api.repoReveal(repoId, path).catch(() => message.error(copy('diff.revealFailed')));
  };

  // DESIGN.md 2.12.8 list navigation, same posture as the submodule pane: rows
  // are the scroller's direct children (notices live ABOVE the scroller so the
  // hook's positional indexing stays honest). Enter toggles the selection —
  // the one thing it can be without starting a transfer. The three verbs each
  // carry real side effects (pull overwrites files, push hits a shared
  // remote) and stay pointer-and-confirm verbs; a keyboard user reaching a
  // transfer via Enter in a list they are browsing is exactly the mis-click
  // the plan dialog exists to prevent.
  const nav = useListNav({
    count: rows.length,
    onActivate: (index) => {
      const row = rows[index];
      if (row && repoId) toggle(repoId, row.path);
    },
  });
  const toggle = useLfsStore((state) => state.toggleSelected);
  const setSelected = useLfsStore((state) => state.setSelected);
  const clearSelected = useLfsStore((state) => state.clearSelected);

  const installControl = installControlView(panel?.preview);
  const report = panel?.report ?? null;

  return (
    <div className="ag-lfs-pane">
      <div className="ag-pane-toolbar">
        <Tooltip title={rows.length > 0 && selected.length === rows.length ? copy('lfs.clearSelectionHint') : copy('lfs.selectAllHint')}>
          <Checkbox
            className="ag-lfs-check"
            checked={rows.length > 0 && selected.length === rows.length}
            indeterminate={selected.length > 0 && selected.length < rows.length}
            disabled={rows.length === 0}
            onChange={(event) => {
              if (!repoId) return;
              if (event.target.checked) setSelected(repoId, rows.map((row) => row.path));
              else clearSelected(repoId);
            }}
          />
        </Tooltip>
        {verbStates.map(([verb, state]) => (
          <VerbButton
            key={verb}
            verb={verb}
            state={state}
            copy={copy}
            onOpen={() => setDialog({ kind: 'plan', verb })}
          />
        ))}
        {installControl.showButton ? (
          <Tooltip title={copy('lfs.installHint')}>
            <span className="ag-icon-btn-shell">
              <Button
                size="small"
                icon={<ToolOutlined />}
                disabled={busy}
                onClick={() => setDialog({ kind: 'install' })}
              >
                {copy('lfs.installButton')}
              </Button>
            </span>
          </Tooltip>
        ) : null}
        <span className="ag-toolbar-spacer" />
        {panel?.status ? (
          <span className="ag-lfs-count">
            {t('lfs.tracked', { count: rows.length, defaultValue: 'lfs.tracked' })}
          </span>
        ) : null}
        <IconButton
          title={copy('lfs.refresh')}
          icon={<ReloadOutlined spin={panel?.state === 'loading'} />}
          onClick={() => repoId && void load(repoId)}
        />
      </div>

      {/* Notices above the scroller — see the nav comment for why they cannot be
          inside it. Order is severity-first: failure, then the gate verdict,
          then list-quality admissions, then the last run's report. */}
      {failed ? (
        <div className="ag-lfs-notice is-failed" role="alert">
          {t(panel?.error ?? 'lfs.failed', { defaultValue: copy('lfs.failed') })}
          {/* D32: a failed refresh keeps the last-known rows and labels them
              stale right where they still show — an empty list would be the
              "no LFS files" lie the pane exists not to tell. */}
          {panel?.status ? <div className="ag-lfs-stale">{copy('lfs.staleRows')}</div> : null}
        </div>
      ) : null}

      {gate && gateBlocked ? (
        <div className="ag-lfs-notice is-failed">
          {t(gateView(gate).key ?? 'lfs.verbBlocked', { defaultValue: copy('lfs.verbBlocked') })}
        </div>
      ) : gate ? (
        <div className="ag-lfs-status">
          <span>{t(gate.availability.messageKey, { defaultValue: gate.availability.messageKey })}</span>
          {gate.availability.state.type === 'present' ? (
            <span className="ag-lfs-version">
              {t('lfs.versionAtLeast', {
                version: `${gate.availability.state.version.major}.${gate.availability.state.version.minor}.${gate.availability.state.version.patch}`,
                defaultValue: 'lfs.versionAtLeast',
              })}
            </span>
          ) : null}
          <span>{t(gate.initialisedMessageKey, { defaultValue: gate.initialisedMessageKey })}</span>
        </div>
      ) : null}

      {panel?.status ? (
        truncatedNoticeKey(panel.status.truncated) ? (
          <div className="ag-lfs-notice">{copy('lfs.truncated')}</div>
        ) : null
      ) : null}

      {report ? <RunReportBanner report={report} copy={copy} /> : null}

      <div className="ag-lfs-scroll" role="grid" aria-label={copy('lfs.tab')} {...nav.containerProps}>
        {loading && rows.length === 0 ? (
          <div className="ag-lfs-loading">
            <Spin size="small" /> <span>{copy('lfs.loading')}</span>
          </div>
        ) : rows.length === 0 ? (
          /* The three empty-list branches, decided by the pure predicates —
              "no LFS files" is only claimable on the middle arm. A blocked
              gate with no rows says "could not look", and a first-read
              failure says "never read"; neither borrows the empty claim. */
          emptyByPredicate ? (
            <EmptyState compact icon={<DatabaseOutlined />} title={copy('lfs.emptyTitle')} hint={copy('lfs.emptyHint')} />
          ) : failed && !panel?.status ? (
            <EmptyState compact icon={<DatabaseOutlined />} title={copy('lfs.failedEmptyTitle')} hint={copy('lfs.failedEmptyHint')} />
          ) : gateBlocked ? (
            /* Blocked + no rows: the engine's block sentence is the red notice
               above; the empty area must NOT claim "no LFS files" — the title
               says the list was never read, which is all this state proves. */
            <EmptyState compact icon={<DatabaseOutlined />} title={copy('lfs.blockedEmptyTitle')} hint={copy('lfs.blockedEmptyHint')} />
          ) : null
        ) : (
          <RowList
            rows={rows}
            selected={selected}
            nav={nav}
            onPick={(path, extend) => {
              if (!repoId) return;
              if (!extend) {
                toggle(repoId, path);
                return;
              }
              // Shift ranges replace the selection (submodule's documented
              // reasoning: a stale row from an earlier click must not ride into
              // a transfer whose scope the dialog will quote back).
              const from = rows.findIndex((row) => selected.includes(row.path));
              const to = rows.findIndex((row) => row.path === path);
              if (from < 0 || to < 0) {
                toggle(repoId, path);
                return;
              }
              const [lo, hi] = from <= to ? [from, to] : [to, from];
              setSelected(repoId, rows.slice(lo, hi + 1).map((row) => row.path));
            }}
            onReveal={revealPath}
            locale={i18n.language}
          />
        )}
      </div>

      {repoId && dialog?.kind === 'plan' ? (
        <LfsPlanDialog
          repoId={repoId}
          verb={dialog.verb}
          scope={
            selected.length > 0
              ? { all: false, paths: selected }
              : { all: true }
          }
          selectedCount={selected.length}
          onClose={() => {
            setDialog(null);
            // Always reload after a dialog touched the lane: a run may have
            // partially applied, and what the user needs after that is the
            // engine's answer now, not the rows from before the click.
            void load(repoId);
          }}
        />
      ) : null}
      {repoId && dialog?.kind === 'install' && panel?.preview ? (
        <LfsInstallDialog repoId={repoId} preview={panel.preview} onClose={() => setDialog(null)} />
      ) : null}
    </div>
  );
}

const VERB_META: Record<LfsVerb, { labelKey: string; icon: ReactNode }> = {
  fetch: { labelKey: 'lfs.fetchVerb', icon: <DatabaseOutlined /> },
  pull: { labelKey: 'lfs.pullVerb', icon: <CloudDownloadOutlined /> },
  push: { labelKey: 'lfs.pushVerb', icon: <CloudUploadOutlined /> },
};

/**
 * One of the three verb buttons, disabled-with-reason (2.9.3): every disabled
 * state carries the sentence that explains it — the engine's block key, the
 * loading admission, or the eligibility sentence — rather than vanishing. The
 * buttons are the screen's decision; a user who cannot press one deserves to
 * know why in the same place they wanted to press it.
 */
function VerbButton({
  verb,
  state,
  copy,
  onOpen,
}: {
  verb: LfsVerb;
  state: VerbButtonState;
  copy: (key: string) => string;
  onOpen: () => void;
}) {
  const { t } = useTranslation();
  const meta = VERB_META[verb];
  const reason =
    state.kind === 'blocked'
      ? t(state.key, { defaultValue: state.key })
      : state.kind === 'nothingToRun'
        ? copy(nothingToRunKey(verb))
        : state.kind === 'busy'
          ? copy('lfs.busyHint')
          : null;
  return (
    <Tooltip title={reason ?? undefined}>
      <span className="ag-icon-btn-shell">
        <Button
          size="small"
          // `primary` on fetch would rank it above pull/push; all three are
          // equal offers with different costs, so none wears the accent.
          icon={meta.icon}
          disabled={state.kind !== 'ready'}
          onClick={onOpen}
        >
          {copy(meta.labelKey)}
        </Button>
      </span>
    </Tooltip>
  );
}

/**
 * The run-report banner: outcome tone, headline, counts, delivery sentence
 * and the missing-object list, all machine-routed through `runReportView` —
 * the test suite pins that `partial` can never reach `success` here, so the
 * JSX below only renders what the pure function already refused to lie about.
 */
function RunReportBanner({
  report,
  copy,
}: {
  report: LfsRunReportDto;
  copy: (key: string) => string;
}) {
  const { t } = useTranslation();
  const repoId = useAppStore((state) => state.activeRepoId);
  const setReport = useLfsStore((state) => state.setReport);
  const view = runReportView(report);
  const missing = partialMissing(report.outcome);
  const delivery = deliveryKey(report.delivery, report.dryRun);
  return (
    <div className={`ag-lfs-report is-${view.tone}`} role="status">
      <div className="ag-lfs-report-head">
        <span className="ag-lfs-report-headline">
          {t(view.headlineKey, { defaultValue: view.headlineKey })}
        </span>
        {view.showCounts ? (
          <span className="ag-lfs-report-counts">
            {t('lfs.reportCounts', {
              checked: report.checked,
              present: report.present,
              missing: report.missing,
              defaultValue: 'lfs.reportCounts',
            })}
          </span>
        ) : null}
        <span className="ag-toolbar-spacer" />
        <IconButton
          title={copy('lfs.reportDismiss')}
          icon={<CloseOutlined />}
          onClick={() => repoId && setReport(repoId, null)}
        />
      </div>
      {delivery ? <div className="ag-lfs-report-delivery">{copy(delivery)}</div> : null}
      {missing.length > 0 ? (
        <div className="ag-lfs-report-missing">
          <div className="ag-lfs-report-missing-title">{copy('lfs.missingObjects')}</div>
          <ul className="ag-lfs-report-missing-list">
            {missing.map((entry) => (
              <li key={`${entry.path}:${entry.oid}`} title={entry.oid}>
                <span className="ag-lfs-missing-path">{entry.path}</span>{' '}
                <span className="ag-lfs-missing-oid">{shortHash(entry.oid)}</span>
              </li>
            ))}
          </ul>
        </div>
      ) : null}
      {report.outcome.type === 'partial' && report.outcome.transferredHint ? (
        <div className="ag-lfs-report-counts">
          {t('lfs.transferredHint', {
            done: report.outcome.transferredHint.done,
            total: report.outcome.transferredHint.total,
            defaultValue: 'lfs.transferredHint',
          })}
        </div>
      ) : null}
      {/* A failed run's engine sentence: `headlineKey` for failures IS the
          engine's key (runReportView routes it), so there is nothing to
          repeat — the headline already speaks with the engine's voice. */}
    </div>
  );
}

/**
 * The per-row vocabulary. The engine sends `WorktreeKindDto`/`ObjectLocationDto`
 * as bare tags (no messageKey beside them — see the types.ts section header),
 * so these two tables are the panel's copy, keyed exhaustively by the mirrored
 * unions: a new engine tag is a compile error here, not a blank badge.
 */
const KIND_LABEL: Record<WorktreeKindDto, string> = {
  materialised: 'lfs.kindMaterialised',
  pointer_file: 'lfs.kindPointer',
  malformed_pointer: 'lfs.kindMalformedPointer',
  absent: 'lfs.kindAbsent',
  not_lfs_tracked: 'lfs.kindNotTracked',
};
const KIND_CLASS: Record<WorktreeKindDto, string> = {
  materialised: 'is-materialised',
  pointer_file: 'is-pointer',
  malformed_pointer: 'is-malformed',
  absent: 'is-absent',
  not_lfs_tracked: 'is-not-tracked',
};
const OBJECT_LABEL: Record<ObjectLocationDto, string> = {
  cached: 'lfs.objectCached',
  not_cached: 'lfs.objectNotCached',
  unknown: 'lfs.objectUnknown',
};
const OBJECT_CLASS: Record<ObjectLocationDto, string> = {
  cached: 'is-cached',
  not_cached: 'is-not-cached',
  unknown: 'is-object-unknown',
};

interface RowListProps {
  rows: LfsPathStatusDto[];
  selected: string[];
  nav: ListNav;
  onPick: (path: string, extend: boolean) => void;
  onReveal: (path: string) => void;
  locale: string;
}

function RowList({ rows, selected, nav, onPick, onReveal, locale }: RowListProps) {
  return (
    <>
      {rows.map((row, index) => (
        <LfsRow
          key={row.path}
          row={row}
          checked={selected.includes(row.path)}
          nav={nav}
          index={index}
          onPick={(extend) => onPick(row.path, extend)}
          onReveal={() => onReveal(row.path)}
          locale={locale}
        />
      ))}
    </>
  );
}

interface RowProps {
  row: LfsPathStatusDto;
  checked: boolean;
  nav: ListNav;
  index: number;
  onPick: (extend: boolean) => void;
  onReveal: () => void;
  locale: string;
}

function LfsRow({ row, checked, nav, index, onPick, onReveal, locale }: RowProps) {
  const { t } = useTranslation();
  const copy = (key: string) => t(key, { defaultValue: key });
  // The two-directional hint pair: pointer + cached object is a PULL problem
  // (the bytes are here, the file is not), materialised + missing object is a
  // PUSH problem (the file is real, the cache that push reads is not). Naming
  // the wrong verb here sends the user the wrong way across the network.
  const directionHint =
    row.kind === 'pointer_file' && row.object === 'cached'
      ? copy('lfs.verbFetchHint')
      : row.kind === 'materialised' && row.object === 'not_cached'
        ? copy('lfs.verbPushHint')
        : null;
  // The attribution projection lives in lib/lfsPanel.ts (rowAttributionView):
  // resolved rows stay quiet and only carry the rule word in the path hover,
  // while the two unresolved states (rules-vs-bytes contradiction, unaskable
  // rule answer) earn a visible badge — see the tradeoff comment there.
  const attribution = rowAttributionView(row);
  return (
    <div
      role="row"
      className={`ag-lfs-row ${checked ? 'is-selected' : ''}${nav.isActive(index) ? ' is-active' : ''}`}
      {...nav.rowProps(index)}
      aria-selected={checked}
      onClick={(event) => onPick(event.shiftKey)}
      onDoubleClick={onReveal}
      title={row.path}
    >
      <div className="ag-lfs-check" role="gridcell">
        <Checkbox
          checked={checked}
          onClick={(event) => event.stopPropagation()}
          onChange={() => onPick(false)}
        />
      </div>
      <div className="ag-lfs-main" role="gridcell">
        <Tooltip title={copy(KIND_LABEL[row.kind])}>
          <span className={`ag-lfs-tag ${KIND_CLASS[row.kind]}`}>{copy(KIND_LABEL[row.kind])}</span>
        </Tooltip>
        {/* A quiet row still answers "why does git treat this path as LFS" —
            as a hover word, never as a fourth badge: the rule answer refines
            the row, it does not act on it. When the answer could not be
            resolved the badge below already carries it; a second hover there
            would only repeat. */}
        {attribution.badge ? (
          <span className="ag-lfs-path">{row.path}</span>
        ) : (
          <Tooltip title={copy(attribution.hoverKey)}>
            <span className="ag-lfs-path">{row.path}</span>
          </Tooltip>
        )}
      </div>
      <div className="ag-lfs-detail" role="gridcell">
        <Tooltip title={directionHint ?? copy(OBJECT_LABEL[row.object])}>
          <span className={`ag-lfs-tag ${OBJECT_CLASS[row.object]}`}>{copy(OBJECT_LABEL[row.object])}</span>
        </Tooltip>
        {/* The two states the engine could not resolve are the only visible
            ones: rules-vs-bytes disagreement and unaskable rule answer. Both
            name the disagreement instead of picking a side — a silent row
            here reads as "not stored with LFS", and that is the claim users
            act on (they go add a rule the repository already has). */}
        {attribution.badge ? (
          <Tooltip title={copy(attribution.badge.tooltipKey)}>
            <span className={`ag-lfs-tag ${attribution.badge.klass}`}>{copy(attribution.badge.key)}</span>
          </Tooltip>
        ) : null}
        {/* `stored not materialised` is the one combination the two tags cannot
            say together without reading as two facts about one thing; the
            combined badge names the state, the tooltip names the fix verb. */}
        {row.kind === 'pointer_file' && row.object === 'cached' ? (
          <Tooltip title={copy('lfs.verbFetchHint')}>
            <span className="ag-lfs-tag is-combined">{copy('lfs.badgeStoredNotMaterialised')}</span>
          </Tooltip>
        ) : null}
        {/* The pointer's DECLARED size (the DTO is explicit that it is not the
            object's), so a missing file still says how big its bytes were. */}
        {typeof row.size === 'number' ? (
          <span className="ag-lfs-size">{formatBytes(row.size, locale)}</span>
        ) : null}
        {row.oid ? (
          <span className="ag-lfs-oid" title={row.oid}>
            {shortHash(row.oid)}
          </span>
        ) : null}
      </div>
    </div>
  );
}
