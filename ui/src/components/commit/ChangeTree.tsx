import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { Checkbox } from 'antd';
import { ExclamationCircleOutlined, FolderOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { useVirtualizer } from '@tanstack/react-virtual';
import {
  allNodeIds,
  baseName,
  checkState,
  collectKeys,
  flattenRows,
  middleEllipsisPath,
  renameSourceOf,
  rowIndent,
  type ChangeSection,
  type ChangeTreeNode,
  type FlatRow,
  type SectionKind,
} from '../../lib/changeTree';
import {
  activateRow,
  collapseTargetRow,
  moveActiveRow,
  rowFromEdge,
  treeRowInfo,
} from '../../lib/changeTreeNav';
import { viewportRows } from '../../lib/listNav';
import { CHANGE_BADGE, RENAME_ARROW, ROW_HINT_SEPARATOR, badgeClass } from '../../lib/format';
import { partialBadgeText, type PartialSides } from '../../lib/changeTreePartial';
import { conflictStateHintKey, conflictStateLabelKey } from '../../lib/conflictStates';
import { FileKindIcon } from './FileKindIcon';
import { StatusBadge } from '../common/Ui';

/** 变更树行 = 24px (DESIGN.md 5.2「变更树行」; token `--ag-change-row-h`, D240). */
export const CHANGE_ROW_HEIGHT = 24;
/**
 * Virtualization threshold: 200 rows = 5600px, about ten screens of a
 * half-height commit pane. Below it full DOM rendering costs less than the
 * virtualizer's windowing bookkeeping.
 */
const VIRTUALIZE_AFTER = 200;

/**
 * Partial-staging badge glyph (TASK-dual-counts §2.2). Derivation: the mark
 * must read as "half of this file's change lives elsewhere" at a glance inside
 * the 18px mono badge, next to one-letter kind badges (M/A/D/R/T/U/!) that are
 * all ASCII — "½" is the only single glyph in the Latin-1 Supplement block
 * (every monospace coding font covers it; U+25D0 "◐" is not core coverage)
 * that means "half" to both cultures we ship to.
 */
const PARTIAL_BADGE_GLYPH = '½';

export interface ChangeTreeProps {
  sections: ChangeSection[];
  selected: ReadonlySet<string>;
  expanded: Set<string>;
  onToggleExpand: (id: string) => void;
  onSelectKeys: (keys: string[], select: boolean) => void;
  onRowContextMenu: (event: React.MouseEvent, node: ChangeTreeNode, section: SectionKind) => void;
  onBackgroundContextMenu?: (event: React.MouseEvent) => void;
  onOpenFile?: (node: ChangeTreeNode) => void;
  hideSections?: boolean;
  emptyText?: string;
  /**
   * "This path also lives on the other stage" facts, keyed by path, built by
   * `indexPartialPaths` from the snapshot's own changes (TASK-dual-counts
   * §2.2/§2.3). Looked up AT RENDER TIME, never baked into node construction:
   * nodes are rebuilt by `buildChangeSections`/`flattenRows` on every
   * expand/collapse and the virtualizer recycles rows, so any state smuggled
   * through the node tree would show stale markers exactly where the unit
   * tests cannot see it (brief §2.2). Optional because the second ChangeTree
   * consumer (RollbackDialog) renders an immutable rollback preview, not live
   * stage state — there is no "other half" there to hint at.
   */
  partialSides?: ReadonlyMap<string, PartialSides>;
}

function sectionLabelKey(kind: SectionKind): string {
  if (kind === 'staged') return 'commit.sectionStaged';
  if (kind === 'unstaged') return 'commit.sectionUnstaged';
  if (kind === 'ignored') return 'commit.sectionIgnored';
  return 'commit.sectionUnversioned';
}

/** Ignored rows carry their own metadata; they are never selectable. */
function nodeIsIgnored(row: FlatRow): boolean {
  return row.kind === 'file' && row.node?.section === 'ignored';
}

export function ChangeTree({
  sections,
  selected,
  expanded,
  onToggleExpand,
  onSelectKeys,
  onRowContextMenu,
  onBackgroundContextMenu,
  onOpenFile,
  hideSections,
  emptyText,
  partialSides,
}: ChangeTreeProps) {
  const { t } = useTranslation();
  const scrollRef = useRef<HTMLDivElement | null>(null);

  const rows = useMemo(() => {
    if (!hideSections) return flattenRows(sections, expanded);
    const out: FlatRow[] = [];
    const walk = (node: ChangeTreeNode, depth: number) => {
      out.push({ id: node.id, node, section: null, depth, kind: node.isDir ? 'dir' : 'file' });
      if (node.isDir && expanded.has(node.id)) for (const child of node.children) walk(child, depth + 1);
    };
    for (const section of sections) for (const node of section.nodes) walk(node, 0);
    return out;
  }, [sections, expanded, hideSections]);

  const virtualize = rows.length > VIRTUALIZE_AFTER;

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => CHANGE_ROW_HEIGHT,
    overscan: 14,
    enabled: virtualize,
  });

  const toggleKeys = useCallback(
    (keys: string[]) => {
      const state = checkState(keys, selected);
      onSelectKeys(keys, !state.checked);
    },
    [onSelectKeys, selected],
  );

  // Roving highlight: ONE tab stop for the whole tree (the container), with the
  // row it points at carried by `aria-activedescendant`. DESIGN.md 2.9.3
  // 「Tab 在面板间移动焦点」 is only true if a tree of 300 files is one Tab press,
  // which the previous per-row `tabIndex={0}` was not; and it is the same shape
  // the repo chooser already uses, so the app has one keyboard idiom.
  //
  // `-1` means "nothing highlighted yet", not "row zero": the first arrow key
  // enters at the matching end (see `moveActiveRow`) rather than jumping to an
  // arbitrary top row. It resets when the listing is rebuilt, because a row index
  // is meaningless across a refresh — the path it pointed at may be committed.
  const [activeRow, setActiveRow] = useState(-1);
  const rowIds = useMemo(() => rows.map((row) => row.id), [rows]);
  useEffect(() => {
    setActiveRow((current) => (current >= rows.length ? -1 : current));
  }, [rowIds, rows.length]);

  const rowId = (index: number): string => `ag-change-row-${index}`;

  // Keep the highlighted row inside the scroll box. The virtualizer owns the
  // scroll position once it is enabled, so asking it is the only way that survives
  // a jump of a page — a `scrollIntoView` on a row that is not rendered has no
  // element to act on.
  useEffect(() => {
    if (activeRow < 0) return;
    if (virtualize) virtualizer.scrollToIndex(activeRow, { align: 'auto' });
    else scrollRef.current?.children[activeRow]?.scrollIntoView({ block: 'nearest' });
  }, [activeRow, virtualize, virtualizer]);

  /**
   * Point the tree's single tab stop at the row the pointer just touched, without
   * stealing focus from whatever the user was typing.
   *
   * The mouse keeps its own model: clicking a row already selects or opens it, and
   * after a click the next arrow key should continue from *that* row. Moving real
   * DOM focus would instead blur the commit message the instant a user clicks a
   * file to look at it — so `preventDefault` is deliberately absent and only the
   * highlight follows the pointer. The container is focused only when the click
   * already targets it or a row, which is the case in every branch here.
   */
  const claimRowFocus = (event: React.MouseEvent, index: number) => {
    setActiveRow(index);
    if (event.currentTarget instanceof HTMLElement) {
      const tree = scrollRef.current;
      // `contains` guard: a click inside a menu or dialog rendered into the tree
      // subtree must not drag focus back into the list.
      if (tree && !tree.contains(document.activeElement) && event.button === 0) tree.focus({ preventScroll: true });
    }
  };

  const onTreeKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {    // A dialog, menu or the palette owns the key while it is open; the tree must
    // not answer a keystroke that is already being handled above it.
    if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
    const step =
      event.key === 'ArrowDown'
        ? 'down'
        : event.key === 'ArrowUp'
          ? 'up'
          : event.key === 'PageDown'
            ? 'page-down'
            : event.key === 'PageUp'
              ? 'page-up'
              : null;
    if (step) {
      const next = moveActiveRow(rows, expanded, activeRow, step, viewportRows(scrollRef.current?.clientHeight ?? 0, CHANGE_ROW_HEIGHT));
      if (next === null) return;
      event.preventDefault();
      setActiveRow(next);
      return;
    }
    if (event.key === 'Home' || event.key === 'End') {
      const next = rowFromEdge(rows, expanded, event.key === 'Home' ? 'first-navigable' : 'last-navigable');
      if (next === null) return;
      event.preventDefault();
      setActiveRow(next);
      return;
    }
    const current = activeRow >= 0 && activeRow < rows.length ? rows[activeRow] : undefined;
    if (event.key === 'Escape') {
      // 「Esc 逐层退出」: collapse the nearest open layer only while there is one.
      // With nothing left to close the key bubbles, so a dialog behind the tree
      // still dismisses — swallowing it here would trap the user in the pane.
      if (activeRow < 0) return;
      const target = collapseTargetRow(rows, expanded, activeRow);
      if (target === null) return;
      event.preventDefault();
      onToggleExpand(rows[target].id);
      setActiveRow(target);
      return;
    }
    if (!current) return;
    const info = treeRowInfo(current, expanded);
    const key =
      event.key === 'Enter'
        ? 'enter'
        : event.key === ' ' || event.key === 'Spacebar'
          ? 'space'
          : event.key === 'ArrowRight'
            ? 'expand'
            : event.key === 'ArrowLeft'
              ? 'collapse'
              : null;
    if (key === null) return;
    const action = activateRow(info, key);
    // `null` = this tree has no answer for the key. Leave it un-prevented so the
    // keystroke keeps travelling (Right into the diff pane, Left back out) instead
    // of turning the tree into a keyboard dead end.
    if (action === null) return;
    event.preventDefault();
    const node = current.node;
    if (action === 'toggle') onToggleExpand(current.id);
    else if (action === 'open' && node) onOpenFile?.(node);
    else if (action === 'check') {
      if (current.kind === 'section' && current.section) toggleKeys(current.section.keys);
      else if (node) toggleKeys(collectKeys(node));
    }
  };

  const renderRow = (row: FlatRow, index: number, style?: React.CSSProperties): ReactNode => {
    // The highlight target for `aria-activedescendant`. Every navigable row needs
    // an addressable id or a screen reader announces nothing as the keys move.
    const domId = rowId(index);
    const isActive = activeRow === index;
    // Only windowing needs stated positions (the UA computes them for a full DOM); `tree` supports no rowcount, so the positions ride the treeitems as set membership.
    const setMembership = virtualize
      ? { 'aria-setsize': rows.length, 'aria-posinset': index + 1 }
      : {};
    if (row.kind === 'section' && row.section) {
      const section = row.section;
      const state = checkState(section.keys, selected);
      const isOpen = expanded.has(`section:${section.id}`);
      const fileLabel = t('commit.fileCount', { count: section.count });
      return (
        <div
          key={row.id}
          id={domId}
          className={`ag-change-row is-section ${isActive ? 'is-active' : ''}`}
          style={style}
          role="treeitem"
          aria-level={1}
          aria-expanded={isOpen}
          {...setMembership}
          onClick={() => onToggleExpand(`section:${section.id}`)}
          onMouseDown={(event) => claimRowFocus(event, index)}
        >
          {section.keys.length === 0 ? (
            // The Ignored section has nothing to stage: an inert checkbox here
            // would clear the whole commit scope on a single click.
            <span className="ag-row-check" aria-hidden="true" />
          ) : (
            <span className="ag-row-check" onClick={(event) => event.stopPropagation()}>
              <Checkbox
                checked={state.checked}
                indeterminate={state.indeterminate}
                onChange={() => toggleKeys(section.keys)}
                aria-label={t(sectionLabelKey(section.kind))}
              />
            </span>
          )}
          <span className="ag-row-icon is-folder">
            <FolderOutlined />
          </span>
          <span className="ag-row-name">{t(sectionLabelKey(section.kind))}</span>
          {section.kind !== 'ignored' || section.count > 0 ? (
            // An empty Ignored section carries a note that explains itself (loading,
            // failure, nothing ignored); a "0 files" counter would only add noise.
            <span className="ag-row-count">{fileLabel}</span>
          ) : null}
        </div>
      );
    }

    if (row.kind === 'note' && row.note) {
      // Truncation footnote: the engine caps the listing, and a silently short
      // list would read as "nothing else is ignored".
      return (
        <div
          key={row.id}
          className="ag-change-row is-note"
          style={{ ...style, paddingLeft: rowIndent(row.depth) }}
          role="note"
        >
          <span className="ag-row-icon">
            <ExclamationCircleOutlined />
          </span>
          <span className="ag-row-name">{row.note}</span>
        </div>
      );
    }

    if (nodeIsIgnored(row)) {
      const node = row.node!;
      const rule = node.ignore;
      // Provenance in the tooltip: "why is this file invisible to git" is the
      // whole reason the view exists (DESIGN.md 2.11.1).
      const hints = [node.path];
      if (rule?.pattern) {
        hints.push(t('commit.ignoredByPattern', { pattern: rule.pattern }));
        if (rule.file) {
          hints.push(t('commit.ignoredInFile', { file: rule.line ? `${rule.file}:${rule.line}` : rule.file }));
        }
      } else if (node.directory) {
        hints.push(t('commit.ignoredDirectoryHint'));
      }
      return (
        <div
          key={row.id}
          id={domId}
          className={`ag-change-row is-file is-ignored ${isActive ? 'is-active' : ''}`}
          style={{ ...style, paddingLeft: rowIndent(row.depth) }}
          role="treeitem"
          aria-level={row.depth + 1}
          aria-selectable={false}
          {...setMembership}
          title={hints.join(ROW_HINT_SEPARATOR)}
          onContextMenu={(event) => {
            event.preventDefault();
            event.stopPropagation();
            onRowContextMenu(event, node, node.section);
          }}
        >
          <span className={`ag-row-icon ${node.directory ? 'is-folder' : ''}`}>
            {node.directory ? <FolderOutlined /> : <FileKindIcon path={node.path} />}
          </span>
          <span className="ag-row-name">{node.name}</span>
        </div>
      );
    }

    const node = row.node;
    if (!node) return null;
    if (node.isDir) {
      const keys = collectKeys(node);
      const state = checkState(keys, selected);
      const isOpen = expanded.has(node.id);
      return (
        <div
          key={row.id}
          id={domId}
          className={`ag-change-row is-dir ${isActive ? 'is-active' : ''}`}
          style={{ ...style, paddingLeft: rowIndent(row.depth) }}
          role="treeitem"
          aria-level={row.depth + 1}
          aria-selected={isActive}
          aria-expanded={isOpen}
          {...setMembership}
          title={node.path}
          onClick={() => onToggleExpand(node.id)}
          onMouseDown={(event) => claimRowFocus(event, index)}
          onContextMenu={(event) => {
            event.preventDefault();
            event.stopPropagation();
            onRowContextMenu(event, node, node.section);
          }}
        >
          <span className="ag-row-check" onClick={(event) => event.stopPropagation()}>
            <Checkbox
              checked={state.checked}
              indeterminate={state.indeterminate}
              onChange={() => toggleKeys(keys)}
              aria-label={node.name}
            />
          </span>
          <span className={`ag-row-icon is-folder ${node.children.length > 0 ? 'has-changes' : ''}`}>
            <FolderOutlined />
          </span>
          <span className="ag-row-name">
            {node.pathEllipsis ? middleEllipsisPath(node.name) : node.name}
          </span>
          <span className="ag-row-count">{t('commit.fileCount', { count: node.fileCount })}</span>
          <span className="ag-row-path">{node.path}</span>
        </div>
      );
    }

    const isSelected = node.key ? selected.has(node.key) : false;
    // Field-driven rename source (see `renameSourceOf`): absent/null renders
    // the row exactly as a non-rename row — no placeholder arrow.
    const renameOld = renameSourceOf(node);
    // Field-driven unmerged state, same posture: absent (every non-conflict row, and
    // the lane that reports conflicts as a bare path set) contributes no qualifier
    // rather than a guessed one. Tooltip-only by decision: the row already carries a
    // badge plus optional counts, and a seventh text column in a 12px row would take
    // width from the path — while the Merge Conflicts group above the tree prints the
    // same words visibly, so the tree only has to answer "which of the seven is this".
    const conflictHints =
      node.kind === 'conflict' && node.conflictState
        ? [t(conflictStateLabelKey(node.conflictState)), t(conflictStateHintKey(node.conflictState))]
        : [];
    // Render-time Map lookup (never node-construction state): see the
    // `partialSides` prop doc. A miss (or the whole prop being absent, as in
    // RollbackDialog) means "nothing hidden on the other side" — no badge.
    const partial = partialSides?.get(node.path);
    const partialLines = partial ? partialBadgeText(partial) : [];
    const partialHint = partial
      ? partialLines.length > 0
        ? partialLines.map((line) => t(line.key, line.options)).join(ROW_HINT_SEPARATOR)
        : // Both halves count-less (e.g. binary): no numbers to show, so reuse
          // the existing section titles — "Staged · Unstaged" says "rows on
          // both sides" with zero new copy and stays honest.
          `${t('commit.sectionStaged')}${ROW_HINT_SEPARATOR}${t('commit.sectionUnstaged')}`
      : '';
    // Tooltip order is the same for every row: whatever qualifies the row first
    // (rename source, then unmerged state), then the full path last — the chip
    // truncates to a basename, so the path is the one thing always missing from view.
    const titleHints = [
      ...(renameOld ? [t('commit.renameFrom', { oldPath: renameOld })] : []),
      ...conflictHints,
      node.path,
    ];
    return (
      <div
        key={row.id}
        id={domId}
        className={`ag-change-row is-file ${isSelected ? 'is-selected' : ''} ${isActive ? 'is-active' : ''}`}
        style={{ ...style, paddingLeft: rowIndent(row.depth) }}
        role="treeitem"
        aria-level={row.depth + 1}
        aria-selected={isSelected}
        {...setMembership}
        title={titleHints.join(ROW_HINT_SEPARATOR)}
        // The row itself is no longer a tab stop: the tree is (one Tab per pane,
        // DESIGN.md 2.9.3 「Tab 在面板间移动焦点」), and this row is reachable
        // through `aria-activedescendant` the moment the arrow keys land on it.
        // Enter/Space/direction are handled once on the container instead of per
        // row, so there is exactly one place that decides what a key means.
        onMouseDown={(event) => claimRowFocus(event, index)}
        onClick={() => node.key && onSelectKeys([node.key], !isSelected)}
        onDoubleClick={() => onOpenFile?.(node)}
        onContextMenu={(event) => {
          event.preventDefault();
          event.stopPropagation();
          onRowContextMenu(event, node, node.section);
        }}
      >
        <span className="ag-row-check" onClick={(event) => event.stopPropagation()}>
          <Checkbox
            checked={isSelected}
            onChange={() => node.key && onSelectKeys([node.key], !isSelected)}
            aria-label={node.path}
          />
        </span>
        <span className="ag-row-icon">
          <FileKindIcon path={node.path} />
        </span>
        {/* The rename chip REPLACES the plain name span instead of preceding it:
            `.ag-row-name` is `flex: 1` (zero basis), so a shrinkable sibling in
            front of it would steal the whole width and collapse the NEW name to
            nothing — the wrapper takes the slot instead and lets the old side
            yield first inside it (CSS `.ag-change-rename`). Old side is the
            basename: this row shows basenames, and the tooltip carries both
            full paths. */}
        {/* D231: both name slots wear the row's status class, so app.css can
            colour them like the badge — same mapping as the detail tree (D230),
            same rule group (app.css). Directory and ignored rows above stay
            plain: a directory has no status, and an ignored path has none to tell. */}
        {renameOld ? (
          <span className="ag-change-rename">
            <span className="ag-change-rename-old">{baseName(renameOld)}</span>
            <span className="ag-change-rename-arrow" aria-hidden="true">
              {RENAME_ARROW}
            </span>
            <span className={`ag-change-rename-new ${node.kind ? badgeClass(node.kind) : ''}`}>{node.name}</span>
          </span>
        ) : (
          <span className={`ag-row-name ${node.kind ? badgeClass(node.kind) : ''}`}>
            {node.pathEllipsis ? middleEllipsisPath(node.name) : node.name}
          </span>
        )}
        {node.kind ? (
          <StatusBadge
            badge={CHANGE_BADGE[node.kind]}
            className={badgeClass(node.kind)}
            title={t(`status.${node.kind === 'type_changed' ? 'typeChanged' : node.kind}`)}
          />
        ) : null}
        {/* Partial-staging marker (TASK-dual-counts §2.2): this file has a row
            on the OTHER stage too, i.e. part of the change on screen will not
            be in this commit. File rows only — directory/group rows already
            say "partially selected subtree" through the checkbox's
            `indeterminate` state (changeTree.ts `checkState`: hit>0 &&
            hit<keys.length), and stacking a second "partial" signal on the
            same row would force the user to disambiguate two widgets claiming
            near-identical meanings. File rows are the real gap: their checkbox
            is strictly checked/unchecked and cannot express "half of me lives
            elsewhere". Product judgment pinned here per brief §2.2.

            Glyph "½": literally "half", and Latin-1 Supplement is in every
            monospace coding font's core coverage (unlike U+25D0 "◐"). Colour
            is never the only channel: `is-modified` (existing token class,
            zero new CSS) tints it, the `title` tooltip spells out both
            sides' numbers, and the same sentence goes into `aria-label`
            (role="img" inside StatusBadge makes it stick) so assistive tech
            reads it without hovering. `ag-change-partial` is a styling hook
            only — app.css is another agent's this round, so the badge is
            fully presentable via existing classes and the main session can
            optionally add `.ag-change-partial { … }` later. */}
        {partial ? (
          <StatusBadge
            badge={PARTIAL_BADGE_GLYPH}
            className="is-modified ag-change-partial"
            title={partialHint}
            ariaLabel={partialHint}
          />
        ) : null}
        {/* No new copy needed: `+N`/`-N` are numerals, not text. When the
            engine has no honest number (binary file, untracked row, or a read
            lane without counts) both fields stay absent and NOTHING renders —
            `+0 -0` reads as "this file does not change", turning missing data
            into a false statement (the same posture ApplyPatchDialog takes
            for binary patch files). */}
        {node.adds == null && node.dels == null ? null : (
          <span className="ag-change-stat">
            <span className="is-add">+{node.adds ?? 0}</span>
            <span className="is-del">-{node.dels ?? 0}</span>
          </span>
        )}
      </div>
    );
  };

  const content =
    rows.length === 0 ? (
      <div className="ag-tree-empty">{emptyText ?? t('commit.empty')}</div>
    ) : virtualize ? (
      <div className="ag-tree-virtual" style={{ height: virtualizer.getTotalSize() }}>
        {virtualizer.getVirtualItems().map((virtualRow) => {
          const row = rows[virtualRow.index];
          return renderRow(row, virtualRow.index, {
            position: 'absolute',
            top: 0,
            left: 0,
            width: '100%',
            height: virtualRow.size,
            transform: `translateY(${virtualRow.start}px)`,
          });
        })}
      </div>
    ) : (
      rows.map((row, index) => renderRow(row, index))
    );

  return (
    <div
      className="ag-change-tree"
      ref={scrollRef}
      role="tree"
      // `aria-selected` on the container is the activedescendant contract: the
      // screen reader reads the row the highlight points at, not this element.
      aria-label={t('commit.title')}
      aria-activedescendant={activeRow >= 0 && activeRow < rows.length ? rowId(activeRow) : undefined}
      tabIndex={0}
      onKeyDown={onTreeKeyDown}
      onContextMenu={(event) => {
        event.preventDefault();
        onBackgroundContextMenu?.(event);
      }}
    >
      {content}
    </div>
  );
}

/** Default expanded set: every directory/section, mirroring IDEA's first paint. */
export function initialExpanded(sections: ChangeSection[]): Set<string> {
  return new Set(allNodeIds(sections));
}
