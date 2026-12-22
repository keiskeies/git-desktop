import { useEffect, useRef, useState, type KeyboardEvent } from 'react';
import {
  FolderOpenOutlined,
  NodeCollapseOutlined,
  NodeExpandOutlined,
  PlusOutlined,
  SettingOutlined,
  SwapOutlined,
  TagOutlined,
} from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { edgeFor, edgeIndex, rowStepFor, stepList } from '../../lib/listNav';
import { BRANCH_RAIL_TAIL_IDS, type BranchRailItem, type BranchRailItemId } from '../../lib/branchRail';
import { IconButton } from '../common/Ui';

/**
 * The branch pane's left action rail (DESIGN.md 2.4.1 「左侧竖排操作栏」).
 *
 * The *what* is `lib/branchRail.ts` — this file is only the keyboard and the
 * icons. It renders exactly the items it is given, in the order it is given
 * them, so the product decisions stay testable as data.
 *
 * Keyboard: WAI-ARIA toolbar pattern (roving tabindex), not the `useListNav`
 * container pattern — deliberately. `useListNav` answers for *lists*: one tab
 * stop plus `aria-activedescendant`, because a 300-row list cannot be 300 tab
 * stops. A toolbar is six buttons with native Enter/Space semantics already
 * built in; replacing them with a highlight would mean reimplementing activation
 * to get less accessibility back. The invariant DESIGN.md 2.12.8 states —
 * 「Tab 在面板间移动焦点」 — holds under both patterns: a roving toolbar is also
 * exactly one tab stop, and the arrow arithmetic is the shared `listNav` one
 * (clamp, never wrap; `null` = let the key travel), so the keys *feel* identical
 * across the app even though the focus model differs by surface kind.
 *
 * Disabled members are skipped, per the toolbar pattern: focus that lands on a
 * greyed icon is a key press wasted, and the tooltip already states the reason.
 */
export interface BranchRailProps {
  items: BranchRailItem[];
  /** Which glyph the collapse entry wears right now; the verb is decided upstream. */
  collapseExpanded: boolean;
  /** Anchor element id the compare picker opens from; kept out of this file's business. */
  onActivate: (id: BranchRailItemId, anchor: HTMLElement | null) => void;
}

/** The `id` half of `buildBranchRail`'s items maps 1:1 onto these glyphs. */
function iconFor(id: BranchRailItemId, collapseExpanded: boolean) {
  switch (id) {
    case 'newBranch':
      return <PlusOutlined />;
    case 'newTag':
      return <TagOutlined />;
    case 'compare':
      return <SwapOutlined />;
    case 'reveal':
      return <FolderOpenOutlined />;
    case 'collapse':
      return collapseExpanded ? <NodeCollapseOutlined /> : <NodeExpandOutlined />;
    case 'options':
      // 分支面板选项菜单（spec 4.4 · DESIGN.md D187）仍用齿轮形：换掉的是行为，
      // 不是图标位（同一个 tail 组、同一个 24px 位置）。
      return <SettingOutlined />;
  }
}

/** Stable id so the compare picker (a menu, which needs an anchor rect) can find the button. */
export const BRANCH_RAIL_COMPARE_ID = 'ag-branch-rail-compare';

export function BranchRail({ items, collapseExpanded, onActivate }: BranchRailProps) {
  const { t } = useTranslation();
  const containerRef = useRef<HTMLDivElement | null>(null);
  const [active, setActive] = useState(0);

  const isDestination = (index: number): boolean => !(items[index]?.disabled ?? true);

  // The roving slot must itself stay focusable: a refresh can disable the branch
  // the focus rested on (e.g. the last compare target was checked out elsewhere),
  // and a tabIndex=0 on a disabled button silently swallows the Tab press.
  useEffect(() => {
    setActive((current) => (isDestination(current) ? current : (edgeIndex(items.length, isDestination, 'first') ?? 0)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [items]);

  /** The buttons in DOM order — the only source that knows what is actually focusable. */
  const buttons = (): HTMLButtonElement[] =>
    Array.from(containerRef.current?.querySelectorAll<HTMLButtonElement>('button.ag-icon-btn') ?? []);

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
    // The strip never scrolls (six icons, always all visible), so a page of a
    // toolbar *is* the whole strip: Page keys land on the ends, matching Home/End,
    // which is what the shared clamping in `stepList` yields for pageRows = count.
    const step = rowStepFor(event.key, items.length);
    let next: number | null = null;
    if (step !== null) next = stepList(items.length, isDestination, active, step);
    else {
      const edge = edgeFor(event.key);
      if (edge !== null) next = edgeIndex(items.length, isDestination, edge);
    }
    if (next === null) return;
    event.preventDefault();
    setActive(next);
    buttons()[next]?.focus();
  };

  const iconNode = (item: BranchRailItem, index: number) => (
    <IconButton
      key={item.id}
      id={item.id === 'compare' ? BRANCH_RAIL_COMPARE_ID : undefined}
      className="ag-branch-rail-btn"
      title={t(item.labelKey)}
      hint={item.disabled && item.hintKey ? t(item.hintKey) : undefined}
      icon={iconFor(item.id, collapseExpanded)}
      disabled={item.disabled}
      // Roving tabindex: exactly one member answers Tab, and it follows the focus
      // whatever put it there (Tab, arrow, pointer). A disabled member is
      // unfocusable regardless, so it carries no claim on the slot.
      tabIndex={item.disabled ? undefined : index === active ? 0 : -1}
      onFocus={() => setActive(index)}
      onClick={(event) => onActivate(item.id, event.currentTarget)}
    />
  );

  const indexOf = new Map(items.map((item, index) => [item.id, index]));
  const tail = BRANCH_RAIL_TAIL_IDS.filter((id) => indexOf.has(id));
  const tailSet = new Set(tail);

  return (
    <div
      ref={containerRef}
      className="ag-branch-rail"
      role="toolbar"
      aria-orientation="vertical"
      aria-label={t('branch.railAria')}
      onKeyDown={onKeyDown}
    >
      {items.filter((item) => !tailSet.has(item.id)).map((item) => iconNode(item, indexOf.get(item.id)!))}
      {/* A flex child, not a CSS trick on the button itself: `margin-top: auto`
          has to land on a direct child of the column to open the gap. The flat
          DOM order (main group, then tail) is what the arrow-key index assumes —
          branchRail.test.ts pins that the tail ids sort last. */}
      {tail.length > 0 && (
        <div className="ag-branch-rail-tail">
          {tail.map((id) => {
            const index = indexOf.get(id)!;
            return iconNode(items[index], index);
          })}
        </div>
      )}
    </div>
  );
}
