import { useMemo, type CSSProperties, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Checkbox } from 'antd';
import { lineKey, modifiersFromEvent } from '../../lib/lineSelect';
import type { DiffHunkInfo, DiffRow } from '../../lib/diffLayout';
import type { DisplayItem } from '../../lib/collapseUnchanged';
import { BlameGutterCell, type DiffViewProps } from './SideBySideView';
import { LineContent } from './LineContent';

export function UnifiedView({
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
  display,
  onExpandAll,
  syntax,
}: DiffViewProps) {
  const { t } = useTranslation();
  const gutter = (side: 'left' | 'right', line: number | null | undefined, enabled: boolean) => {
    if (line === null || line === undefined) {
      return <span className="ag-gutter" />;
    }
    const selectable = Boolean(enabled && lineSelectable && onToggleLine);
    const selected = Boolean(selectedLines?.has(lineKey({ side, line })));
    return (
      <span
        className={[
          'ag-gutter',
          selectable ? 'is-selectable' : '',
          selected ? 'is-selected' : '',
        ]
          .filter(Boolean)
          .join(' ')}
        role={selectable ? 'button' : undefined}
        tabIndex={selectable ? 0 : undefined}
        title={selectable ? t('diff.selectLine') : undefined}
        onClick={selectable ? (event) => onToggleLine?.(side, line, modifiersFromEvent(event)) : undefined}
        onKeyDown={
          selectable
            ? (event) => {
                // Enter/Space activates; Shift/Ctrl held with the key carries
                // the same range/additive intent a mouse modifier would
                // (DESIGN.md 2.8 keyboard parity - the key only normalizes,
                // the semantics stay in selectLine).
                if (event.key === 'Enter' || event.key === ' ') {
                  event.preventDefault();
                  onToggleLine?.(side, line, modifiersFromEvent(event));
                }
              }
            : undefined
        }
      >
        <span className="ag-gutter-num">{line}</span>
      </span>
    );
  };
  // The list both display models feed (D216): the collapse model when
  // DiffArea passed one, else one row item per aligned row. The fallback
  // buffers rows into their hunk exactly like the old per-hunk loop, so
  // with no collapse model the DOM is byte-identical to the pre-feature view.
  const items: DisplayItem[] = useMemo(
    () => display ?? aligned.rows.map((_, rowIndex) => ({ kind: 'row' as const, rowIndex })),
    [display, aligned.rows],
  );
  const hunkHead = (hunk: DiffHunkInfo) => (
    <div className={`ag-unified-header ${activeHunk === hunk.index ? 'is-active-hunk' : ''}`}>
      <span className="ag-unified-header-range">
        {t('diff.hunkHeader', {
          leftStart: hunk.leftStart,
          leftCount: hunk.leftCount,
          rightStart: hunk.rightStart,
          rightCount: hunk.rightCount,
        })}
      </span>
      {includable && hunk.changeCount > 0 ? (
        <Checkbox
          className="ag-hunk-check"
          checked={!excluded.has(hunk.changeStart)}
          onChange={() => onToggleInclude(hunk.changeStart)}
          title={`${t('diff.includeHunk')} — ${t('diff.includeHunkHint')}`}
          aria-label={t('diff.includeHunk')}
        />
      ) : null}
    </div>
  );
  // One aligned row as its hunk would render it. dataRow is the row's index
  // in this answer's row sequence — jump/hover addressing targets it — and
  // stays a plain parameter so the hunk-wrapper lanes keep one code path.
  const rowNode = (row: DiffRow, dataRow: number | undefined, active: string, key: string): ReactNode => {
    if (row.left?.status === 'context' && row.right?.status === 'context') {
      return (
        <div key={key} className={`ag-unified-row ${active}`} data-diff-row={dataRow}>
          <BlameGutterCell
            line={row.right.line ?? row.left.line ?? null}
            blame={blame}
            loading={Boolean(blameLoading)}
            onOpen={onOpenBlame}
            onOpenPrevious={onOpenBlamePrevious}
            onHide={onHideBlame}
            onReveal={onRevealBlame}
            onCopyHash={onCopyBlameHash}
          />
          <span className="ag-marker" />
          <span className="ag-gutter">
            <span className="ag-gutter-num">{row.right.line ?? row.left.line ?? ''}</span>
          </span>
          <span className="ag-code">
            <LineContent
              text={row.right.text}
              level={settings.highlight}
              showWhitespace={settings.showWhitespaces}
              changed={false}
              side="right"
              syntax={syntax?.tokens('right', row.right.line) ?? null}
            />
          </span>
        </div>
      );
    }
    const out: ReactNode[] = [];
    if (row.left) {
      out.push(
        <div key={`${key}-l`} className={`ag-unified-row is-del ${active}`} data-diff-row={dataRow}>
          <BlameGutterCell
            line={row.left.line ?? null}
            blame={blame}
            loading={Boolean(blameLoading)}
            onOpen={onOpenBlame}
            onOpenPrevious={onOpenBlamePrevious}
            onHide={onHideBlame}
            onReveal={onRevealBlame}
            onCopyHash={onCopyBlameHash}
          />
          <span className="ag-marker is-del">−</span>
          {gutter('left', row.left.line, true)}
          <span className="ag-code is-del">
            <LineContent
              text={row.left.text}
              other={row.right?.text}
              level={settings.highlight}
              showWhitespace={settings.showWhitespaces}
              changed
              side="left"
              syntax={syntax?.tokens('left', row.left.line) ?? null}
            />
          </span>
        </div>,
      );
    }
    if (row.right) {
      out.push(
        <div key={`${key}-r`} className={`ag-unified-row is-add ${active}`} data-diff-row={dataRow}>
          <BlameGutterCell
            line={row.right.line ?? null}
            blame={blame}
            loading={Boolean(blameLoading)}
            onOpen={onOpenBlame}
            onOpenPrevious={onOpenBlamePrevious}
            onHide={onHideBlame}
            onReveal={onRevealBlame}
            onCopyHash={onCopyBlameHash}
          />
          <span className="ag-marker is-add">+</span>
          {gutter('right', row.right.line, true)}
          <span className="ag-code is-add">
            <LineContent
              text={row.right.text}
              other={row.left?.text}
              level={settings.highlight}
              showWhitespace={settings.showWhitespaces}
              changed
              side="right"
              syntax={syntax?.tokens('right', row.right.line) ?? null}
            />
          </span>
        </div>,
      );
    }
    return out;
  };
  // A gap placeholder is a sibling of the hunks, not a row inside one: the
  // hunk wrapper (header + rows) must not swallow it. A collapsed placeholder
  // clicks to expand the whole view (D225); a residual placeholder in the
  // expanded state (a middle past two 255-line contexts) states its count
  // only - there is no wider answer left to fetch for it.
  const gapRow = (item: Extract<DisplayItem, { kind: 'gap' }>, key: string) => (
    <div
      key={key}
      className={`ag-unified-row ag-gap-row ${item.expandable ? 'is-clickable' : ''}`}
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
      <span className="ag-gap-text">{t('diff.gapPlaceholder', { lines: item.count })}</span>
    </div>
  );
  // Row items buffer into the currently open hunk; a gap is not a hunk row,
  // so it flushes the buffer first and renders at the top level.
  const blocks: ReactNode[] = [];
  let buf: { hunk: DiffHunkInfo; nodes: ReactNode[] } | null = null;
  const flush = () => {
    if (buf) {
      const open = buf;
      buf = null;
      covered = Math.max(covered, open.hunk.index);
      blocks.push(
        <div key={`hunk-${open.hunk.index}`} className="ag-unified-hunk">
          {hunkHead(open.hunk)}
          {open.nodes}
        </div>,
      );
    }
  };
  // A hunk that produced no rows would still have rendered its header
  // wrapper in the old per-hunk loop; covered tracks the last hunk index
  // whose wrapper is guaranteed in the output, so opening a later hunk
  // first emits the headers of any it skips.
  let covered = -1;
  const coverThrough = (index: number) => {
    for (let i = covered + 1; i < index; i += 1) {
      blocks.push(
        <div key={`hunk-${i}`} className="ag-unified-hunk">
          {hunkHead(aligned.hunks[i])}
        </div>,
      );
    }
    covered = Math.max(covered, index);
  };
  items.forEach((item, pos) => {
    if (item.kind === 'gap') {
      flush();
      blocks.push(gapRow(item, `gap${item.gapIndex}-${pos}`));
      return;
    }
    const row = aligned.rows[item.rowIndex];
    const hunk = aligned.hunks[row.hunkIndex];
    let cur = buf;
    if (!cur || cur.hunk !== hunk) {
      flush();
      coverThrough(hunk.index);
      cur = { hunk, nodes: [] };
      buf = cur;
    }
    cur.nodes.push(
      rowNode(row, item.rowIndex, hunk && activeHunk === hunk.index ? 'is-active-hunk' : '', row.key),
    );
  });
  flush();
  // Trailing hunks that produced no rows keep their header wrapper too.
  coverThrough(aligned.hunks.length);
  return (
    <div
      ref={scrollRef}
      className={[
        'ag-diff-view',
        'ag-unified',
        settings.softWrap ? 'is-wrap' : '',
        settings.showLineNumbers ? '' : 'is-no-lines',
        settings.showIndentGuides ? 'is-indent-guides' : '',
        blame || blameLoading ? 'is-blame' : '',
      ]
        .filter(Boolean)
        .join(' ')}
      style={{ '--ag-diff-num-digits': numDigits } as CSSProperties}
      tabIndex={0}
    >
      {blocks}
    </div>
  );
}
