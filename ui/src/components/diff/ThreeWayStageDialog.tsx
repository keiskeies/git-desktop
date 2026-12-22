import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { App as AntApp, Button, Modal, Spin, Switch } from 'antd';
import {
  ArrowDownOutlined,
  ArrowLeftOutlined,
  ArrowRightOutlined,
  ArrowUpOutlined,
  CheckOutlined,
  EyeOutlined,
  ReloadOutlined,
} from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type {
  ThreeWayAlignmentDto,
  ThreeWayChoiceDto,
  ThreeWayReadDto,
  ThreeWayRegionDto,
  ThreeWayRegionKindDto,
  ThreeWayUnavailableDto,
} from '../../api/types';
import { api, isTauri } from '../../api/commands';
import { selectActiveRepo, useAppStore } from '../../store/appStore';
import { useDiffStore } from '../../store/diffStore';
import { messageDetailOf, messageKeyOf, refreshRepoState } from '../../lib/repoOps';
import { displayShortcut } from '../../lib/platform';
import { useListNav } from '../../lib/useListNav';
import {
  buildDraft,
  choiceOf,
  contributes,
  endingState,
  isEditable,
  overrideFor,
  overridesOf,
  pristineEdits,
  textareaValue,
  toTextarea,
  visibleRegions,
  withChoice,
  withDraft,
  withReset,
  isDirty,
  type ThreeWayEdits,
} from '../../lib/threeWayStage';
import { EmptyState, IconButton, Kbd } from '../common/Ui';
import { DialogError } from '../common/DialogForm';

export interface ThreeWayStageDialogProps {
  open: boolean;
  path: string;
  onClose: () => void;
}

/**
 * Region-shaped staging across the index and the worktree (DESIGN.md 2.11.2
 * 「Compare HEAD, Staged and Local Versions：左仓库 / 右本地 / 中间可编辑」, the
 * upgrade of 2.9.1's line staging).
 *
 * The dialog has one job, and the whole design follows from stating it: **the write
 * stages what the middle column shows, and nothing else.** Hence the middle cell is
 * a textarea rather than a rendered preview, the two side cells are read-only panes
 * rather than buttons, and the footer verb is enabled by the count of regions whose
 * bytes actually move, not the count of regions on screen.
 *
 * Regions are rows, not three continuous panes: the unit the engine addresses a
 * decision by has to be the unit the user points at, and two regions 200 lines apart
 * in the file are neighbours here. `styles/diff-threeway.css` documents the layout
 * consequences, including why the ancestor is a per-region disclosure instead of a
 * fourth column.
 *
 * Nothing here writes to the worktree, and the header says so: a user who believes
 * this dialog edits the file will be surprised by the next ordinary diff (5.4).
 */

/** Region badges, resolved through `copy` so the i18n scanner sees every literal. */
const KIND_KEYS: Record<ThreeWayRegionKindDto, string> = {
  stable: 'threeWay.kindStable',
  changed_staged: 'threeWay.kindChangedStaged',
  changed_local: 'threeWay.kindChangedLocal',
  both_same: 'threeWay.kindBothSame',
  both_changed: 'threeWay.kindBothChanged',
};

/** The evidence behind each badge (2.5: a badge explains, it does not decorate). */
const KIND_HINT_KEYS: Record<ThreeWayRegionKindDto, string> = {
  stable: 'threeWay.kindHintStable',
  changed_staged: 'threeWay.kindHintChangedStaged',
  changed_local: 'threeWay.kindHintChangedLocal',
  both_same: 'threeWay.kindHintBothSame',
  both_changed: 'threeWay.kindHintBothChanged',
};

/**
 * The read refusal, in the engine's words: the write lane refuses the same five
 * shapes with the same keys, and one vocabulary is the difference between a dialog
 * that explains itself and one that contradicts its own banner
 * (../i18n/engineMessages.ts header).
 */
const UNAVAILABLE_KEYS: Record<ThreeWayUnavailableDto, string> = {
  no_head: 'staging.threeway.no_head',
  unmerged: 'staging.threeway.unmerged',
  gitlink: 'staging.threeway.gitlink',
  binary: 'staging.threeway.binary',
  oversized: 'staging.threeway.oversized',
};

/** Read answer plus the file it answers, so a late reply can be refused. */
interface Comparison {
  path: string;
  read: ThreeWayReadDto;
}

/**
 * The column header is the grid's first child, so it occupies physical row 0 and is
 * not a region. Every keyboard index the hook uses is a *physical* child index —
 * that is what `scrollIntoView` and the page arithmetic walk — so the offset lives
 * in the destination test rather than at each call site (the same treatment as
 * `HEADER_ROWS` in FileHistoryDialog.tsx:22).
 */
const HEADER_ROWS = 1;

/** `endings` is whole-file (only a side's last line can lack a terminator), so the
 *  marker belongs to the pane whose side it describes. */
function missingNewline(endings: ThreeWayAlignmentDto['endings'], side: 'base' | 'staged' | 'local'): boolean {
  return endingState(endings[side]) === 'missing';
}

interface CodePaneProps {
  label: string;
  text: string;
  note: string | null;
}

/** Read-only side pane. The accessible name comes from the column it stands for. */
function CodePane({ label, text, note }: CodePaneProps) {
  return (
    <div className="ag-3way-cell" role="gridcell">
      <pre className="ag-3way-pre" tabIndex={0} aria-label={label}>
        {text}
      </pre>
      {note ? <div className="ag-3way-no-newline">{note}</div> : null}
    </div>
  );
}

export function ThreeWayStageDialog({ open, path, onClose }: ThreeWayStageDialogProps) {
  const { t } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  // The snapshot decides where the oversized fallback lands: `tooLargeToAlign`
  // arrives with no partition, so the index's own staging state is the only evidence
  // of which two-pane diff has content.
  const changes = useAppStore((state) => selectActiveRepo(state)?.snapshot?.changes ?? null);
  const openStagedDiff = useDiffStore((state) => state.openStagedDiff);
  const openWorktreeDiff = useDiffStore((state) => state.openWorktreeDiff);
  const copy = useCallback((key: string) => t(key, { defaultValue: key }), [t]);

  const [comparison, setComparison] = useState<Comparison | null>(null);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [writeError, setWriteError] = useState<{ text: string; detail: string | null } | null>(null);
  const [edits, setEdits] = useState<ThreeWayEdits>(pristineEdits);
  const [showUnchanged, setShowUnchanged] = useState(false);
  const [baseOpen, setBaseOpen] = useState<ReadonlySet<number>>(new Set());
  const bodyRef = useRef<HTMLDivElement | null>(null);
  // The conflict editor's guard, and for the same reason: one dialog slot means a
  // close and a re-open on another file can overlap an in-flight read, and the later
  // reply would otherwise describe a file that is no longer on screen.
  const seqRef = useRef(0);

  const read = comparison?.path === path ? comparison.read : null;
  const alignment: ThreeWayAlignmentDto | null = read?.alignment ?? null;

  const load = useCallback(() => {
    if (!open || !repoId || !path) return;
    if (!isTauri()) {
      setLoadError(t('diff.notTauri'));
      return;
    }
    const seq = ++seqRef.current;
    const mine = () => seqRef.current === seq;
    setLoading(true);
    setLoadError(null);
    setWriteError(null);
    setComparison(null);
    void (async () => {
      try {
        const answer = await api.dispatch({ type: 'threeWayRead', repoId, path });
        if (!mine()) return;
        setComparison({ path, read: answer });
        // A fresh read is a fresh partition. The write addresses decisions by
        // position, so decisions taken against the previous partition must not be
        // carried into one that may not contain them — that is the `stale` refusal,
        // and dropping them here is why it should be rare.
        setEdits(pristineEdits);
        setBaseOpen(new Set());
      } catch (failure) {
        if (!mine()) return;
        setLoadError(copy(messageKeyOf(failure)));
      } finally {
        if (mine()) setLoading(false);
      }
    })();
  }, [open, repoId, path, t, copy]);

  useEffect(() => {
    load();
  }, [load]);

  const overrides = useMemo(
    () => (alignment ? overridesOf(alignment, edits) : new Map<number, ThreeWayChoiceDto>()),
    [alignment, edits],
  );
  const rows = useMemo(
    () => (alignment ? visibleRegions(alignment, showUnchanged) : []),
    [alignment, showUnchanged],
  );
  const draft = useMemo(() => (alignment ? buildDraft(alignment, overrides) : null), [alignment, overrides]);

  const stage = useCallback(async () => {
    if (!repoId || !alignment || !draft || busy) return;
    // The verb is already disabled in this case; the guard exists because the chord
    // arrives from a keystroke, and a no-op write would answer `changed: false` with
    // a toast that reads like a result.
    if (!draft.choices) {
      message.info(t('threeWay.pendingNone'));
      return;
    }
    setBusy(true);
    setWriteError(null);
    try {
      const result = await api.dispatch({ type: 'threeWayStage', repoId, path, choices: draft.choices });
      useAppStore.getState().applySnapshot(result.snapshot);
      // Two answers, because `changed: false` is a fact the user needs: the index
      // already held what was on screen, and this app never reports a write that did
      // not happen (2.14.1).
      if (result.changed) {
        message.success(t('threeWay.stagedToast', { count: result.regionsApplied }));
      } else {
        message.info(t('threeWay.stagedNothing'));
      }
      await refreshRepoState(repoId);
      onClose();
    } catch (failure) {
      setBusy(false);
      // `stale` in particular is not fixable by pressing the verb again: the read is
      // only a preview, so the detail line and the toolbar's reload are the recovery
      // path, and the button is deliberately not left enabled as if it were.
      setWriteError({ text: copy(messageKeyOf(failure)), detail: messageDetailOf(failure) });
    }
  }, [repoId, alignment, draft, busy, path, message, t, copy, onClose]);

  // Ctrl/Cmd+Enter — the app's "commit what is in front of me" chord
  // (lib/shortcuts.ts `commit-now`, which the conflict editor answers too). The
  // listener is on `window` so a footer button keeps the chord, but it only answers
  // for keystrokes addressed inside this modal: both dialogs listen, and the single
  // dialog slot plus `destroyOnHidden` means containment is what distinguishes them.
  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey) || event.key !== 'Enter') return;
      const box = bodyRef.current?.closest('.ant-modal-wrap');
      if (!box || !box.contains(event.target as Node)) return;
      event.preventDefault();
      void stage();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [open, stage]);

  /** Enter on a row puts the caret in that row's middle; it never stages. */
  const focusMiddle = useCallback((region: ThreeWayRegionDto | undefined) => {
    if (!region || !isEditable(region)) return;
    const node = bodyRef.current?.querySelector<HTMLTextAreaElement>(
      `[data-ag-3way-middle="${region.index}"]`,
    );
    if (!node) return;
    node.focus();
    // Caret at the end: Enter on a region means "work on this one", and the end of a
    // region is where a merge gets appended.
    const end = node.value.length;
    node.setSelectionRange(end, end);
  }, []);

  /** Region at a *visual* index (header excluded), guarded for a shrunk listing. */
  const rowAt = useCallback(
    (index: number): ThreeWayRegionDto | undefined => rows[index - HEADER_ROWS],
    [rows],
  );

  const nav = useListNav({
    count: rows.length + HEADER_ROWS,
    // Only regions with a decision to make are destinations: stepping onto a `stable`
    // row would park a keyboard user on a row whose every button is disabled.
    isDestination: (index) => {
      const region = rowAt(index);
      return region !== undefined && isEditable(region);
    },
    canActivate: (index) => {
      const region = rowAt(index);
      return region !== undefined && isEditable(region);
    },
    onActivate: (index) => focusMiddle(rowAt(index)),
    disabled: loading || busy,
  });

  const requestClose = useCallback(() => {
    if (!isDirty(edits)) {
      onClose();
      return;
    }
    modal.confirm({
      title: t('threeWay.discardTitle'),
      content: t('threeWay.discardBody'),
      okText: t('threeWay.discardOk'),
      okButtonProps: { danger: true },
      cancelText: t('context.cancel'),
      onOk: onClose,
    });
  }, [edits, modal, t, onClose]);

  const step = useCallback(
    (direction: -1 | 1) => {
      if (rows.length === 0) return;
      // Both ends are real ends: the buttons stop at the first and last region rather
      // than wrapping, because the arrows in the container do the same and a control
      // that wraps while its sibling clamps reads as two different lists.
      const first = HEADER_ROWS;
      const last = rows.length;
      const from =
        nav.active >= first && nav.active <= last ? nav.active : direction > 0 ? first - 1 : last + 1;
      for (let walked = 1; walked <= rows.length; walked += 1) {
        const physical = from + direction * walked;
        if (physical < first || physical > last) return;
        const region = rows[physical - HEADER_ROWS];
        if (region && isEditable(region)) {
          nav.setActive(physical);
          // Focus the container, not the row: the container owns the single tab stop
          // (2.12.8), so this is what keeps the arrow keys working afterwards.
          bodyRef.current?.querySelector<HTMLElement>('[data-ag-row-nav]')?.focus({ preventScroll: true });
          return;
        }
      }
      // Every row between here and the end is unchanged: there is nothing to walk to,
      // so the highlight stays put rather than landing on a dead row.
    },
    [rows, nav],
  );

  const toggleBase = useCallback((index: number) => {
    setBaseOpen((current) => {
      const next = new Set(current);
      if (next.has(index)) next.delete(index);
      else next.add(index);
      return next;
    });
  }, []);

  const stagedSideHasContent = useMemo(() => {
    if (alignment) return alignment.regions.some((region) => region.staged.length > 0);
    // `tooLargeToAlign` has no partition to consult, so the snapshot answers which
    // two-pane tab has something. A path carries one row per stage, so a `staged`
    // row means HEAD and the index differ — which is the diff being decided about.
    const entry = changes?.find((change) => change.path === path);
    return entry?.stage === 'staged';
  }, [alignment, changes, path]);

  const newlineNote = t('threeWay.noNewline');
  const regionTotal = alignment?.regions.length ?? 0;

  const title = (
    <div className="ag-conflict-title">
      <span className="ag-conflict-path">{t('threeWay.title', { path })}</span>
      {alignment && alignment.actionable > 0 ? (
        <span className="ag-conflict-counter">{t('threeWay.actionableCount', { count: alignment.actionable })}</span>
      ) : null}
    </div>
  );

  const footer = (
    <div className="ag-3way-footer">
      <span className="ag-3way-hint">
        <Kbd>{displayShortcut('Ctrl+Enter')}</Kbd>
        <span>{t('threeWay.stageHint')}</span>
      </span>
      <span className="ag-toolbar-spacer" />
      <Button onClick={requestClose}>{t('context.cancel')}</Button>
      <Button
        type="primary"
        loading={busy}
        disabled={Boolean(loadError) || !draft || !draft.choices}
        title={!draft || !draft.choices ? t('threeWay.pendingNone') : undefined}
        onClick={() => void stage()}
      >
        <CheckOutlined />
        {t('context.stage')}
      </Button>
    </div>
  );

  const tooLargeFallback = () => {
    if (!repoId) return;
    if (stagedSideHasContent) openStagedDiff(repoId, path);
    else openWorktreeDiff(repoId, path);
    onClose();
  };

  return (
    <Modal
      open={open}
      onCancel={requestClose}
      width="100%"
      style={{ maxWidth: 'var(--ag-threepane-modal-max)' }}
      className="ag-conflict-modal"
      destroyOnHidden
      title={title}
      footer={footer}
    >
      <div ref={bodyRef} className="ag-3way-body">
        <div className="ag-3way-toolbar">
          <span className="ag-3way-hint">{t('threeWay.hint')}</span>
          <span className="ag-toolbar-spacer" />
          {draft ? (
            <span className="ag-3way-count">
              {draft.pending > 0
                ? t('threeWay.pendingCount', { count: draft.pending })
                : t('threeWay.pendingNone')}
            </span>
          ) : null}
          <IconButton
            title={t('threeWay.prevRegion')}
            icon={<ArrowUpOutlined />}
            disabled={rows.length === 0 || busy}
            onClick={() => step(-1)}
          />
          <IconButton
            title={t('threeWay.nextRegion')}
            icon={<ArrowDownOutlined />}
            disabled={rows.length === 0 || busy}
            onClick={() => step(1)}
          />
          <label className="ag-3way-toggle">
            <Switch size="small" checked={showUnchanged} onChange={setShowUnchanged} />
            <span>{t('threeWay.showUnchanged')}</span>
          </label>
          <IconButton title={t('threeWay.reload')} icon={<ReloadOutlined />} disabled={busy} onClick={load} />
        </div>

        {writeError ? <DialogError text={writeError.text} detail={writeError.detail} /> : null}
        {loadError ? (
          <div className="ag-3way-notice" role="alert">
            <div>
              <div>{t('threeWay.loadFailed')}</div>
              <div>{loadError}</div>
            </div>
            <Button size="small" onClick={load}>
              {t('threeWay.reload')}
            </Button>
          </div>
        ) : null}

        {loading ? (
          <div className="ag-dialog-loading">
            <Spin size="small" />
            <span>{t('diff.loading')}</span>
          </div>
        ) : null}

        {!loading && read?.unavailable ? (
          <div className="ag-3way-empty">
            <EmptyState title={copy(UNAVAILABLE_KEYS[read.unavailable])} />
          </div>
        ) : null}

        {/* Never a region view: a plausible-looking wrong alignment would silently
            corrupt what the user stages, so the engine declines to compute one and
            this surface points at the lane that can still answer (hunk staging works
            off the coarse diff). */}
        {!loading && read?.tooLargeToAlign ? (
          <div className="ag-3way-empty">
            <EmptyState
              title={t('threeWay.tooLarge')}
              action={
                <Button onClick={tooLargeFallback} disabled={!repoId}>
                  {t('threeWay.tooLargeAction')}
                </Button>
              }
            />
          </div>
        ) : null}

        {!loading && alignment && rows.length === 0 ? (
          <div className="ag-3way-empty">
            <EmptyState
              title={t('threeWay.noChanges')}
              action={<Button onClick={onClose}>{t('threeWay.noChangesAction')}</Button>}
            />
          </div>
        ) : null}

        {!loading && alignment && rows.length > 0 ? (
          <>
            <div className="ag-3way-regions" role="grid" aria-label={t('threeWay.title', { path })} {...nav.containerProps}>
              {/* The header is a row of the grid, not a separate strip: a grid's
                  column names belong inside the grid they name. It is sticky in
                  `diff-threeway.css`, so the 已暂存 / 将暂存 / 本地 reading — the thing
                  that makes the middle obviously the editable one — survives
                  scrolling. */}
              <div className="ag-3way-head" role="row">
                <span role="columnheader">{t('threeWay.columnStaged')}</span>
                <span role="columnheader">{t('threeWay.columnMiddle')}</span>
                <span role="columnheader">{t('threeWay.columnLocal')}</span>
                <span role="columnheader" />
              </div>
              {rows.map((region, position) => {
                const physical = position + HEADER_ROWS;
                const choice = choiceOf(region, overrides);
                const willStage = contributes(region, choice);
                const editable = isEditable(region);
                const value = textareaValue(region, edits);
                // "The user changed this region" is exactly `overrideFor` answering a
                // choice: the helper already compares against what the region started
                // with, so a second comparison here would be free to disagree.
                const dirty = overrideFor(region, edits) !== undefined;
                const showBase = baseOpen.has(region.index);
                return (
                  <div
                    key={region.index}
                    className={[
                      'ag-3way-row',
                      willStage ? 'is-changed' : 'is-noop',
                      dirty ? 'is-editing' : '',
                      nav.isActive(physical) ? 'is-active' : '',
                    ]
                      .filter(Boolean)
                      .join(' ')}
                    role="row"
                    data-ag-3way-region={region.index}
                    {...nav.rowProps(physical)}
                    aria-label={t('threeWay.rowLabel', {
                      number: region.index + 1,
                      total: regionTotal,
                      kind: copy(KIND_KEYS[region.kind]),
                    })}
                    // The badge explains why one row has live buttons and the next has
                    // none, which is the question a two-line row otherwise raises.
                    title={copy(KIND_HINT_KEYS[region.kind])}
                  >
                    <CodePane
                      label={t('threeWay.columnStaged')}
                      text={toTextarea(region.staged)}
                      note={missingNewline(alignment.endings, 'staged') ? newlineNote : null}
                    />
                    <div className="ag-3way-cell" role="gridcell">
                      <textarea
                        className="ag-3way-mid"
                        readOnly={!editable}
                        spellCheck={false}
                        aria-label={t('threeWay.middleLabel', { number: region.index + 1 })}
                        data-ag-3way-middle={region.index}
                        value={value}
                        onChange={(event) => setEdits((current) => withDraft(region, current, event.target.value))}
                      />
                      {showBase ? (
                        <div className="ag-3way-base">
                          <pre className="ag-3way-pre" tabIndex={0} aria-label={t('threeWay.columnBase')}>
                            {toTextarea(region.base)}
                          </pre>
                          {missingNewline(alignment.endings, 'base') ? (
                            <div className="ag-3way-no-newline">{newlineNote}</div>
                          ) : null}
                        </div>
                      ) : null}
                      <div className="ag-3way-cell-tag">
                        <IconButton
                          title={t('threeWay.baseToggle')}
                          icon={<EyeOutlined />}
                          active={showBase}
                          onClick={() => toggleBase(region.index)}
                        />
                        <span>{t('threeWay.columnBase')}</span>
                      </div>
                    </div>
                    <CodePane
                      label={t('threeWay.columnLocal')}
                      text={toTextarea(region.local)}
                      note={missingNewline(alignment.endings, 'local') ? newlineNote : null}
                    />
                    <div role="gridcell" className="ag-3way-side">
                      {/* IDEA's arrow pair (DESIGN.md 2.3), the same language the
                          split band's adopt arrow uses: the icon points at the
                          middle column and each arrow's home column is the side
                          it brings (left = staged, right = local — the physical
                          column order). The hint keeps the sentences the words
                          carried; the full verb stays the accessible name. */}
                      <div className="ag-3way-arrows">
                        <IconButton
                          title={t('threeWay.keepStagedHint')}
                          ariaLabel={t('threeWay.keepStaged')}
                          icon={<ArrowLeftOutlined />}
                          disabled={!editable || busy}
                          onClick={() => setEdits((current) => withChoice(region, current, { type: 'keep_staged' }))}
                        />
                        <IconButton
                          title={t('threeWay.useLocalHint')}
                          ariaLabel={t('threeWay.useLocal')}
                          icon={<ArrowRightOutlined />}
                          disabled={!editable || busy}
                          onClick={() => setEdits((current) => withChoice(region, current, { type: 'take_local' }))}
                        />
                      </div>
                      <Button
                        size="small"
                        type="text"
                        disabled={!editable || !dirty || busy}
                        title={t('threeWay.resetHint')}
                        onClick={() => setEdits((current) => withReset(region, current))}
                      >
                        {t('threeWay.reset')}
                      </Button>
                      <span className={['ag-3way-state', willStage ? '' : 'is-noop'].filter(Boolean).join(' ')}>
                        {willStage ? t('threeWay.rowWillStage') : t('threeWay.rowAlreadyStaged')}
                      </span>
                      <span className="ag-3way-kind">{copy(KIND_KEYS[region.kind])}</span>
                    </div>
                  </div>
                );
              })}
            </div>
          </>
        ) : null}
      </div>
    </Modal>
  );
}
