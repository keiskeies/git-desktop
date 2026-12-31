import { useMemo, type CSSProperties, type MouseEvent, type ReactNode, type RefObject } from 'react';
import { Checkbox } from 'antd';
import { DoubleRightOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type { AlignedDiff, DiffRow } from '../../lib/diffLayout';
import { bandBlocks } from '../../lib/diffBand';
import type { DisplayItem } from '../../lib/collapseUnchanged';
import { blameStopReason, type BlameCell } from '../../lib/blame';
import { selectionBlocksActivate } from '../../lib/annotate';
import {
  isSelectableLine,
  lineKey,
  modifiersFromEvent,
  type LineModifiers,
} from '../../lib/lineSelect';
import { useScrollLaneSync } from '../../lib/diffSync';
import type { DiffSettings, EolProfileDto } from '../../api/types';
import { item, openMenuForEvent, separator, type MenuEntry } from '../common/ContextMenu';
import { LineContent } from './LineContent';
import type { FileSyntax } from '../../lib/syntaxHighlight';

export interface DiffViewProps {
  aligned: AlignedDiff;
  /**
   * Digits the line-number column must hold (lib/diffLayout.ts `gutterDigits`,
   * 3..9). Written onto the view root as `--ag-diff-num-digits`; the gutter
   * widths and the unified gutter track derive from it so a four-digit file
   * never clips its leading digits (IDEA sizes the column to the file's widest
   * line number).
   */
  numDigits: number;
  settings: DiffSettings;
  excluded: ReadonlySet<number>;
  onToggleInclude: (changeIndex: number) => void;
  activeHunk: number;
  /**
   * The vertical scroll owner. In wrap mode that is the shared grid container
   * itself; in the split (nowrap) mode it is the LEFT pane, which is both a
   * horizontal scroll panel and the strip whose `scrollTop` the panel memoizes
   * (DESIGN.md 2.3 — the split supersedes D33's one-shared-container premise).
   */
  scrollRef: RefObject<HTMLDivElement>;
  /** Blame gutter cells (2.9.7); null when blame is off. */
  blame?: ReadonlyMap<number, BlameCell> | null;
  blameLoading?: boolean;
  onOpenBlame?: (cell: BlameCell) => void;
  /** Open the commit that produced this line at the path IT had there (C3). */
  onOpenBlamePrevious?: (cell: BlameCell) => void;
  /** Hide/show the revision this cell attributes (Annotate row, DESIGN.md 2.11.4). */
  onHideBlame?: (cell: BlameCell) => void;
  onRevealBlame?: (cell: BlameCell) => void;
  /** Copy the full commit id of the revision the cell shows. */
  onCopyBlameHash?: (cell: BlameCell) => void;
  /** Line-level staging selection, keys are `left:<n>` / `right:<n>`
   *  (lib/lineSelect.ts `lineKey`). */
  selectedLines?: ReadonlySet<string>;
  /**
   * Activate a gutter line. `modifiers` carries the normalized Shift/Ctrl intent
   * (lib/lineSelect.ts `modifiersFromEvent`); omitted means a plain click.
   * Semantics (all in `selectLine`): plain toggles and re-anchors, Ctrl/Cmd
   * toggles additively, Shift extends from the anchor. Optional so the call
   * sites of this prop can keep their arity, but both views pass it.
   */
  onToggleLine?: (side: 'left' | 'right', line: number, modifiers?: LineModifiers) => void;
  lineSelectable?: boolean;
  /** Render the include/exclude column (2.9.1: false where exclusions would lie). */
  includable?: boolean;
  /**
   * IDEA's left-gutter adopt arrow (DESIGN.md 2.3, D183 → D184): EVERY change
   * block's first row carries it, including blocks whose left side is empty.
   * "Make the right side look like the left" is a real instruction there — the
   * added lines go away. Called with the hunk index, the engine's write grain;
   * the label and refusal hint arrive translated because they are direction
   * facts of the caller's scope.
   */
  onAdoptBlock?: (hunkIndex: number) => void;
  /** The arrow's base title on a modify block — what a click will do. */
  adoptLabel?: string;
  /** Title on a block whose LEFT side is empty (a pure insertion): adopting the
   *  left deletes those added lines. Falls back to `adoptLabel`. */
  adoptLabelAdd?: string;
  /** Title on a block whose RIGHT side is empty (a pure deletion): adopting the
   *  left writes the deleted lines back. Falls back to `adoptLabel`. */
  adoptLabelDel?: string;
  /** Set = the arrow is disabled and this sentence is the reason. */
  adoptHint?: string;
  /** A write is already in flight: grey the arrows without naming a limitation. */
  adoptDisabled?: boolean;
  /**
   * Line endings of the two columns, measured by the engine from the SAME bytes
   * the hunks were built from (DESIGN.md 2.3). IDEA prints one over each number
   * column; the two may differ, which is the whole point of showing both. Null
   * means that side had no bytes — print the neutral "EOL ?" rather than copy the
   * other side's value or guess from the platform.
   */
  baseEol?: EolProfileDto | null;
  worktreeEol?: EolProfileDto | null;
  /** Checked when no change block is excluded from the commit. */
  allIncluded?: boolean;
  /** Header master checkbox: include or exclude every change block at once. */
  onSetAllIncluded?: (included: boolean) => void;
  /**
   * Collapsed display model (DESIGN.md 2.3, D216): the rows and gap
   * placeholders to render, in order. Null/undefined means no collapsing; the
   * view falls back to `aligned.rows` one-for-one, byte-identical to the
   * pre-feature DOM.
   */
  display?: DisplayItem[] | null;
  /**
   * Click on ANY gap placeholder (D225): expands the WHOLE view, every file
   * line joining the comparison. Collapsing back is the toolbar/menu toggle.
   */
  onExpandAll?: () => void;
  /**
   * The file's highlighted token source (DESIGN.md D234). Each line asks it
   * for its runs by gutter number; null renders every line plain, which is
   * also what a not-yet-loaded engine looks like.
   */
  syntax?: FileSyntax | null;
}

/** Renders one fixed blame cell; empty when blame is disabled. */
export function BlameGutterCell({
  line,
  blame,
  loading,
  onOpen,
  onOpenPrevious,
  onHide,
  onReveal,
  onCopyHash,
}: {
  line: number | null;
  blame: ReadonlyMap<number, BlameCell> | null | undefined;
  loading: boolean;
  onOpen?: (cell: BlameCell) => void;
  onOpenPrevious?: (cell: BlameCell) => void;
  onHide?: (cell: BlameCell) => void;
  onReveal?: (cell: BlameCell) => void;
  onCopyHash?: (cell: BlameCell) => void;
}) {
  const { t } = useTranslation();
  const cell = line !== null && blame ? blame.get(line) : undefined;
  // One traceback verdict drives button and tooltip, so the two can never
  // disagree about whether the history goes further back.
  const stop = cell ? blameStopReason(cell) : null;
  const stopCopy =
    stop === 'boundary' ? t('diff.blameStopBoundary') : stop === 'unknown' ? t('diff.blameStopUnknown') : null;
  const menu = (entries: MenuEntry[], event: MouseEvent<HTMLSpanElement>) => {
    event.preventDefault();
    event.stopPropagation();
    openMenuForEvent(event, entries);
  };
  const hidden = cell?.hidden;
  // A folded cell carries a strike marker for the revision it hides, so the
  // screen never claims the folded author wrote the line (honesty rule D32).
  const title = cell
    ? `${t('diff.blameRow', {
        hash: cell.hash,
        author: hidden ? `${cell.author} · ${t('diff.blameHiddenOf', { hash: hidden.hash })}` : cell.author,
        date: cell.relative,
      })}\n${cell.line.summary}${stopCopy ? `\n${stopCopy}` : ''}`
    : undefined;
  return (
    <span
      className={`ag-blame-cell ${loading ? 'is-loading' : ''} ${cell ? 'has-blame' : ''} ${hidden ? 'is-hidden' : ''}`}
      title={title}
      onClick={
        cell && onOpen
          ? (event) => {
              event.stopPropagation();
              // Dragging a text selection that ends on this gutter must not
              // open a commit and destroy the selection (click-vs-select trap).
              if (selectionBlocksActivate(window.getSelection())) return;
              onOpen(cell);
            }
          : undefined
      }
      // Right-click is the C3 entry point: the menu's disabled item with an
      // honest hint explains a stop, where a hidden button would only be an
      // absent one. (Menu density matches every other blame affordance here.)
      onContextMenu={
        cell
          ? (event) =>
              menu(
                [
                  item({
                    id: 'blame-commit',
                    label: t('diff.blameOpenCommit', { hash: cell.hash }),
                    onSelect: () => onOpen?.(cell),
                    disabled: !onOpen,
                  }),
                  separator(),
                  item({
                    id: 'blame-previous',
                    label: cell.line.previous
                      ? t('diff.blamePreviousPath', { path: cell.line.previous.path })
                      : t('diff.blamePrevious'),
                    onSelect: () => onOpenPrevious?.(cell),
                    disabled: !cell.line.previous || !onOpenPrevious,
                    hint: cell.line.previous ? undefined : stopCopy ?? undefined,
                  }),
                  separator(),
                  item({
                    id: hidden ? 'blame-reveal' : 'blame-hide',
                    label: hidden ? t('diff.blameReveal', { hash: hidden.hash }) : t('diff.blameHide', { hash: cell.hash }),
                    // Honest either way: lines with a recorded predecessor fold to it;
                    // lines without one stay labelled but marked hidden (see applyHiddenCells).
                    disabled: hidden ? !onReveal : !onHide,
                    onSelect: () => (hidden ? onReveal?.(cell) : onHide?.(cell)),
                  }),
                  item({
                    id: 'blame-copy-hash',
                    label: t('diff.blameCopyHash'),
                    onSelect: () => onCopyHash?.(cell),
                    disabled: !onCopyHash,
                  }),
                ],
                event,
              )
          : undefined
      }
    >
      {loading ? (
        <span className="ag-blame-skeleton" aria-hidden="true" />
      ) : cell ? (
        <>
          <span className="ag-blame-hash">{cell.hash}</span>
          <span className="ag-blame-author">{cell.author}</span>
          <span className="ag-blame-date">{cell.relative}</span>
        </>
      ) : null}
    </span>
  );
}

/** Which of the three row-status classes a band cell paints (add/del/modify). */
function bandStatus(row: DiffRow): string {
  const leftStatus = row.left?.status ?? null;
  const rightStatus = row.right?.status ?? null;
  if (leftStatus === 'removed' && rightStatus === 'added') return 'is-mod';
  if (rightStatus === 'added') return 'is-add';
  if (leftStatus === 'removed') return 'is-del';
  return '';
}

export function SideBySideView({
  aligned,
  numDigits,
  settings,
  excluded,
  onToggleInclude,
  activeHunk,
  scrollRef,
  blame,
  blameLoading,
  onOpenBlame,
  onOpenBlamePrevious,
  onHideBlame,
  onRevealBlame,
  onCopyBlameHash,
  selectedLines,
  onToggleLine,
  lineSelectable = false,
  includable = true,
  onAdoptBlock,
  adoptLabel,
  adoptLabelAdd,
  adoptLabelDel,
  adoptHint,
  adoptDisabled,
  baseEol = null,
  worktreeEol = null,
  allIncluded = true,
  onSetAllIncluded,
  display,
  onExpandAll,
  syntax,
}: DiffViewProps) {
  const { t } = useTranslation();
  // Soft wrap has no horizontal overflow to scroll, so it keeps the single
  // shared grid (one row per aligned row, both sides in one track); the split
  // panes only exist in nowrap mode, where each pane owns its scrollbar.
  const split = !settings.softWrap;
  const lanes = useScrollLaneSync(scrollRef, split ? 'split' : 'wrap');
  // Where each change block begins and ends, and which sides it touches
  // (lib/diffBand.ts). One derivation for both render paths: the band's spine
  // caps, its controls and the arrow's copy all read from it, so an edit here
  // cannot land on the split strips only.
  const blocks = useMemo(() => bandBlocks(aligned), [aligned]);
  const blockOf = (row: DiffRow) => (row.changeIndex === null ? undefined : blocks.get(row.changeIndex));
  const isBlockStart = (row: DiffRow, index: number) => {
    const block = blockOf(row);
    return block !== undefined && block.firstRow === index;
  };
  // The three effects of "make the right side look like the left" are named
  // separately: a pure insertion is deleted, a pure deletion is written back,
  // and a replacement swaps content. One generic sentence would hide exactly
  // the difference the user needs to approve.
  const adoptLabelFor = (block: ReturnType<typeof blockOf>) =>
    block?.kind === 'add'
      ? adoptLabelAdd ?? adoptLabel
      : block?.kind === 'del'
        ? adoptLabelDel ?? adoptLabel
        : adoptLabel;
  const adoptControl = (row: DiffRow, index: number): ReactNode => {
    if (!isBlockStart(row, index) || !onAdoptBlock) return null;
    return (
      <button
        type="button"
        className="ag-gutter-adopt"
        // A refusal hint replaces the promise: a disabled button must say WHY.
        title={adoptHint ?? adoptLabelFor(blockOf(row))}
        aria-label={adoptLabelFor(blockOf(row))}
        disabled={Boolean(adoptDisabled) || Boolean(adoptHint)}
        onClick={(event) => {
          event.stopPropagation();
          if (row.changeIndex !== null) onAdoptBlock(row.hunkIndex);
        }}
      >
        <DoubleRightOutlined />
      </button>
    );
  };
  const includeControl = (row: DiffRow, index: number): ReactNode => {
    if (!isBlockStart(row, index) || !includable) return null;
    return (
      <Checkbox
        className="ag-hunk-check"
        checked={!excluded.has(row.changeIndex ?? -1)}
        onChange={() => row.changeIndex !== null && onToggleInclude(row.changeIndex)}
        title={`${t('diff.includeHunk')} — ${t('diff.includeHunkHint')}`}
        aria-label={t('diff.includeHunk')}
      />
    );
  };
  // The gutter head is the row the two number columns belong to: IDEA prints a
  // line separator over EACH column and the "current version" master box on the
  // right one. The two separators are different facts — a CRLF baseline against
  // an LF worktree is exactly the whole-file diff this header explains — so they
  // are measured independently and neither may fall back to the other's value.
  const eolLabel = (value: EolProfileDto | null) =>
    value === 'crlf'
      ? 'CRLF'
      : value === 'lf'
        ? 'LF'
        : value === 'mixed'
          ? t('diff.eolMixed')
          : value === 'lone_cr'
            ? 'CR'
            : t('diff.eolUnknown');
  const eolBadge = (value: EolProfileDto | null, side: 'left' | 'right') => (
    <span
      className={`ag-diff-gutter-head-eol ag-diff-gutter-head-eol-${side} ${value === 'mixed' || value === 'lone_cr' ? 'is-warn' : ''}`}
      title={value ? t(side === 'left' ? 'diff.eolLeftHint' : 'diff.eolRightHint') : t('diff.eolUnknownHint')}
    >
      {eolLabel(value)}
    </span>
  );
  const gutterHead = (
    <div className="ag-diff-gutter-head">
      {eolBadge(baseEol, 'left')}
      <span className="ag-diff-gutter-head-version">
        <Checkbox
          checked={allIncluded}
          disabled={!includable || !onSetAllIncluded}
          onChange={(event) => onSetAllIncluded?.(event.target.checked)}
          title={t('diff.currentVersionHint')}
          aria-label={t('diff.currentVersionHint')}
        >
          {t('diff.contextRight')}
        </Checkbox>
      </span>
      {eolBadge(worktreeEol, 'right')}
    </div>
  );

  // IDEA's gutters are two columns with different jobs: the arrow belongs to
  // the LEFT number (it acts on the left side), the checkbox to the RIGHT one.
  // An empty side still renders its gutter — that is precisely where the pure
  // add/delete arrow lives — so the old early return had to go.
  const gutter = (
    side: 'left' | 'right',
    line: number | null | undefined,
    status: string | null,
    row: DiffRow,
    index: number,
  ) => {
    // The predicate is the shared one (lib/lineSelect.ts `isSelectableLine`,
    // the same criterion DiffArea's ordered selectable sequence and the Shift
    // range math consume).
    const selectable = Boolean(
      line !== null && line !== undefined && lineSelectable && onToggleLine && isSelectableLine(side, status, line),
    );
    const selected = Boolean(
      line !== null && line !== undefined && selectedLines?.has(lineKey({ side, line })),
    );
    return (
      <span
        className={[
          'ag-gutter',
          `ag-gutter-${side}`,
          // A changed line's number is one step brighter than a context line's
          // (IDEA's gutter), so a block's extent is readable from the number
          // column alone — the pane scrolls horizontally, the numbers do not.
          status === 'added' || status === 'removed' ? 'is-changed' : '',
          selectable ? 'is-selectable' : '',
          selected ? 'is-selected' : '',
        ]
          .filter(Boolean)
          .join(' ')}
        role={selectable ? 'button' : undefined}
        tabIndex={selectable ? 0 : undefined}
        title={selectable ? t('diff.selectLine') : undefined}
        onClick={
          selectable && line !== null && line !== undefined
            ? (event) => onToggleLine?.(side, line, modifiersFromEvent(event))
            : undefined
        }
        onKeyDown={
          selectable && line !== null && line !== undefined
            ? (event) => {
                // Enter/Space activates; Shift/Ctrl held with the key carries
                // the same range/additive intent a mouse modifier would
                // (DESIGN.md 2.8 keyboard parity — the key only normalizes,
                // the semantics stay in selectLine).
                if (event.key === 'Enter' || event.key === ' ') {
                  event.preventDefault();
                  onToggleLine?.(side, line, modifiersFromEvent(event));
                }
              }
            : undefined
        }
      >
        {side === 'left' ? (
          <span className="ag-gutter-slot ag-gutter-slot-adopt" onClick={(event) => event.stopPropagation()}>
            {adoptControl(row, index)}
          </span>
        ) : null}
        <span className="ag-gutter-num">{line ?? ''}</span>
        {side === 'right' ? (
          <span className="ag-gutter-slot ag-gutter-slot-check" onClick={(event) => event.stopPropagation()}>
            {includeControl(row, index)}
          </span>
        ) : null}
      </span>
    );
  };

  // The three cell groups of one aligned row. Both render paths consume them —
  // the wrap path puts all of them in one grid row, the split path spreads them
  // over the three strips — so a change to a cell's class or content can never
  // land on one path only. The order inside a pane cell stays
  // `blame? | gutter | marker | code`, which is what makes the marker in front
  // of an `.ag-code` name its side (DiffArea's `sbsPaneSide`).
  const leftCells = (row: DiffRow, index: number): ReactNode => {
    const status = row.left?.status ?? null;
    const block = blockOf(row);
    return (
      <>
        <BlameGutterCell
          line={row.right?.line ?? row.left?.line ?? null}
          blame={blame}
          loading={Boolean(blameLoading)}
          onOpen={onOpenBlame}
          onOpenPrevious={onOpenBlamePrevious}
          onHide={onHideBlame}
          onReveal={onRevealBlame}
          onCopyHash={onCopyBlameHash}
        />
        {gutter('left', row.left?.line, status, row, index)}
        <span className={`ag-marker ag-marker-left ${status === 'removed' ? 'is-del' : ''}`}>
          {status === 'removed' ? '−' : ''}
        </span>
        <span
          className={[
            'ag-code',
            'ag-code-left',
            status === 'removed' ? 'is-del' : '',
            row.left ? '' : 'is-empty',
            block ? `is-block-${block.kind}` : '',
            block?.firstRow === index ? 'is-block-start' : '',
            block?.lastRow === index ? 'is-block-end' : '',
          ]
            .filter(Boolean)
            .join(' ')}
        >
          {row.left ? (
            <LineContent
              text={row.left.text}
              other={row.right?.text}
              level={settings.highlight}
              showWhitespace={settings.showWhitespaces}
              changed={status === 'removed'}
              side="left"
              syntax={syntax?.tokens('left', row.left?.line) ?? null}
            />
          ) : null}
        </span>
      </>
    );
  };
  const rightCells = (row: DiffRow, index: number): ReactNode => {
    const status = row.right?.status ?? null;
    return (
      <>
        {gutter('right', row.right?.line, status, row, index)}
        <span className={`ag-marker ag-marker-right ${status === 'added' ? 'is-add' : ''}`}>
          {status === 'added' ? '+' : ''}
        </span>
        <span
          className={[
            'ag-code',
            'ag-code-right',
            status === 'added' ? 'is-add' : '',
            row.right ? '' : 'is-empty',
          ]
            .filter(Boolean)
            .join(' ')}
        >
          {row.right ? (
            <LineContent
              text={row.right.text}
              other={row.left?.text}
              level={settings.highlight}
              showWhitespace={settings.showWhitespaces}
              changed={status === 'added'}
              side="right"
              syntax={syntax?.tokens('right', row.right?.line) ?? null}
            />
          ) : null}
        </span>
      </>
    );
  };
  const viewClass = [
    'ag-diff-view',
    'ag-sbs',
    settings.softWrap ? 'is-wrap' : '',
    settings.showLineNumbers ? '' : 'is-no-lines',
    settings.showIndentGuides ? 'is-indent-guides' : '',
    blame || blameLoading ? 'is-blame' : '',
  ]
    .filter(Boolean)
    .join(' ');
  // One inline custom property drives both gutter widths (through
  // --ag-diff-num-w) and therefore every sticky offset that names them. It is
  // written on the view root so the split panes, the wrap grid and the gutter
  // head all inherit the same digit count.
  const viewStyle = { '--ag-diff-num-digits': numDigits } as CSSProperties;

  const rowState = (row: DiffRow) =>
    [
      row.firstOfHunk ? 'is-hunk-start' : '',
      row.hunkIndex === activeHunk ? 'is-active-hunk' : '',
    ]
      .filter(Boolean)
      .join(' ');

  // The band's block extent, as classes: the spine is inset at both ends so it
  // reads as a bracket around the block rather than a stripe running to the
  // hunk border. Both render paths apply it, which is why it lives here.
  const bandBlockState = (row: DiffRow, index: number) => {
    const block = row.changeIndex === null ? undefined : blocks.get(row.changeIndex);
    if (!block) return '';
    return [
      block.firstRow === index ? 'is-block-start' : '',
      block.lastRow === index ? 'is-block-end' : '',
    ]
      .filter(Boolean)
      .join(' ');
  };

  // The list both render paths loop over (D216): the collapsed display model
  // when DiffArea passed one, else one row item per aligned row. The fallback
  // reproduces the old loop exactly, so with no collapse model the DOM is
  // byte-identical to the pre-feature view.
  const items: DisplayItem[] = useMemo(
    () => display ?? aligned.rows.map((_, rowIndex) => ({ kind: 'row' as const, rowIndex })),
    [display, aligned.rows],
  );
  // One gap placeholder's three faces. The split layout keeps three stacked
  // strips, so a gap becomes one cell per strip: BOTH pane cells carry the
  // text and the click (each pane scrolls on its own, GitHub does the same),
  // the band cell is a styled spacer. A collapsed placeholder clicks to
  // expand the whole view (D225); a residual placeholder in the expanded
  // state (a middle past two 255-line contexts) states its count only.
  const gapCell = (item: Extract<DisplayItem, { kind: 'gap' }>, key: string, stripClass: string, withText: boolean) => (
    <div
      key={key}
      className={`${stripClass} ag-gap-row ${item.expandable ? 'is-clickable' : ''}`}
      role={item.expandable ? 'button' : undefined}
      tabIndex={item.expandable ? 0 : undefined}
      title={item.expandable ? t('diff.collapseUnchanged') : undefined}
      onClick={item.expandable && onExpandAll ? () => onExpandAll() : undefined}
      onKeyDown={
        item.expandable && onExpandAll
          ? (event) => {
              if (event.key === 'Enter' || event.key === ' ') {
                event.preventDefault();
                onExpandAll();
              }
            }
          : undefined
      }
    >
      {withText ? <span className="ag-gap-text">{t('diff.gapPlaceholder', { lines: item.count })}</span> : null}
    </div>
  );

  if (split) {
    // Three viewport-height strips, each holding the SAME row list at the same
    // row height (lib/diffLayout.ts pads the short side), which is what lets
    // lib/diffSync.ts mirror `scrollTop` as plain identity. Both panes keep
    // their scrollbars reserved always so their client boxes stay equal even
    // when only one side overflows — the unequal THUMBS the user asked for
    // still appear, the client heights may not.
    return (
      <div className={viewClass} style={viewStyle} tabIndex={-1}>
        {gutterHead}
        <div className="ag-sbs-body">
          <div className="ag-sbs-pane ag-sbs-pane-left" ref={scrollRef} tabIndex={0}>
            {items.map((item, pos) => {
              // pos joins every synthetic key: two placeholders can carry the
              // same gap index across a rebuild, so the index alone is not
              // a stable key inside a strip.
              if (item.kind === 'gap') return gapCell(item, `gap${item.gapIndex}-${pos}-L`, 'ag-sbs-cell', true);
              const row = aligned.rows[item.rowIndex];
              return (
                <div
                  key={row.key}
                  data-diff-row={item.rowIndex}
                  className={`ag-sbs-cell ${rowState(row)}`}
                >
                  {leftCells(row, item.rowIndex)}
                </div>
              );
            })}
          </div>
          <div className="ag-sbs-band" ref={lanes.bandRef}>
            {items.map((item, pos) => {
              if (item.kind === 'gap') return gapCell(item, `gap${item.gapIndex}-${pos}-B`, 'ag-band ag-sbs-cell ag-gap-band', false);
              const row = aligned.rows[item.rowIndex];
              return (
                <div
                  key={row.key}
                  data-diff-row={item.rowIndex}
                  className={`ag-band ag-sbs-cell ${bandStatus(row)} ${bandBlockState(row, item.rowIndex)} ${rowState(row)}`}
                />
              );
            })}
          </div>
          <div className="ag-sbs-pane ag-sbs-pane-right" ref={lanes.rightRef} tabIndex={0}>
            {items.map((item, pos) => {
              if (item.kind === 'gap') return gapCell(item, `gap${item.gapIndex}-${pos}-R`, 'ag-sbs-cell', true);
              const row = aligned.rows[item.rowIndex];
              return (
                <div
                  key={row.key}
                  data-diff-row={item.rowIndex}
                  className={`ag-sbs-cell ${rowState(row)}`}
                >
                  {rightCells(row, item.rowIndex)}
                </div>
              );
            })}
          </div>
        </div>
      </div>
    );
  }

  return (
    <div ref={scrollRef} className={viewClass} style={viewStyle} tabIndex={0}>
      {gutterHead}
      {items.map((item, pos) => {
        if (item.kind === 'gap') {
          // One full-width grid row; the text reads across the whole line
          // (the grid keeps every column's width).
          return gapCell(item, `gap${item.gapIndex}-${pos}`, 'ag-sbs-row', true);
        }
        const row = aligned.rows[item.rowIndex];
        return (
          <div
            key={row.key}
            data-diff-row={item.rowIndex}
            className={`ag-sbs-row ${rowState(row)}`}
          >
            {leftCells(row, item.rowIndex)}
            <span className={`ag-band ${bandStatus(row)} ${bandBlockState(row, item.rowIndex)}`} />
            {rightCells(row, item.rowIndex)}
          </div>
        );
      })}
    </div>
  );
}
