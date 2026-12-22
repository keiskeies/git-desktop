import { useId, useMemo, useState } from 'react';
import { Checkbox, Input, Modal, Spin } from 'antd';
import { SearchOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type { BranchTreeDto } from '../../api/types';
import { PATH_LIST_CONFIRM_WIDTH } from '../../lib/dialogWidth';
import { localRefKey, remoteRefKey, tagRefKey } from '../../lib/logRefSelect';
import { EmptyState } from '../common/Ui';

/**
 * The `Select…` multi-select behind the Branch ⌄ bar (DESIGN.md 2.4.2
 * 「多选对话框」, wireframe DESIGN.md 5.5): every ref tip the log can be asked to
 * start from — local branches, per-remote branches, tags — in one editable
 * draft.
 *
 * Why OK confirms (确定才生效) instead of apply-immediately.
 *
 * The menu rows apply immediately because one row IS one question: each flip
 * maps to exactly one `questionKey` change and the log answers it once. A dialog
 * is the opposite shape — its whole purpose is to assemble N tips across several
 * clicks and hand them over as ONE question. Applying immediately would
 * (a) fire a full engine re-fetch and a list reset per click, N times for one
 * intent, and (b) replace the visible log after every click, so the combination
 * being assembled is never on screen while it is being assembled. Cancel would
 * then have to undo N user-ordered toggles, which requires a snapshot of the
 * pre-dialog selection — a temp state either way, but one written into the store
 * on every click, so cancel cannot discard it. The draft below therefore stays
 * inside the dialog: seeded from `selectedRefs` at mount, discarded on
 * cancel (the parent unmounts this component — `destroyOnHidden` alone would not
 * clear it, because the state lives here, not in the Modal body), and written
 * back on OK through the same `clearBranches`/`toggleBranch` primitives the menu
 * rows use. The store is never half-applied, so the draft is the dialog's
 * answer, not a second source of truth.
 *
 * Returning to 「follow HEAD」 needs no special control: uncheck everything and
 * press OK — the empty selection already means `followsHead` (CommitListPane's
 * `starts` falls back to HEAD), and the footer hint says so while the draft is
 * empty.
 */

/**
 * One selectable ref. `refKey` is the string the store keys the selection by
 * (see `lib/logRefSelect`) — the same string the Branch ⌄ menu rows toggle —
 * and the ONLY identity here: the oid would be a second, wrong one, because
 * two refs sharing one tip are two rows with two independent checks.
 */
export interface SelectTipOption {
  refKey: string;
  /** Display name; remote tips carry their qualified `remote/name` form. */
  label: string;
}

/** One collapsible dialog section. Copy is carried as keys so tests pin the key, not the prose. */
export interface SelectTipGroup {
  /** Stable identity: 'local', `remote:<name>`, 'tags'. Doubles as the collapse key. */
  key: string;
  titleKey: 'log.local' | 'log.remote' | 'log.tags';
  /** Set for remote groups; the header renders `t(titleKey): remote`. */
  remote?: string;
  options: SelectTipOption[];
}

/**
 * Groups in tree order — local, then each remote group as the engine listed it,
 * then tags. Deliberately not re-sorted: the branch tree is already deterministic
 * (D52 ③ forbids the list order jumping between refreshes), and re-sorting here
 * would fork that order in a second place.
 *
 * Keys come from `lib/logRefSelect` rather than the dto's oid fields, so a dialog
 * row and the menu row of the same ref always toggle the SAME string — and two
 * refs sharing one tip (a branch and its synced remote) stay two options.
 */
export function buildSelectGroups(tree: BranchTreeDto | null): SelectTipGroup[] {
  if (!tree) return [];
  const groups: SelectTipGroup[] = [];
  if (tree.local.length > 0) {
    groups.push({
      key: 'local',
      titleKey: 'log.local',
      options: tree.local.map((branch) => ({ refKey: localRefKey(branch.name), label: branch.name })),
    });
  }
  for (const group of tree.remotes) {
    if (group.branches.length === 0) continue;
    groups.push({
      key: `remote:${group.remote}`,
      titleKey: 'log.remote',
      remote: group.remote,
      options: group.branches.map((branch) => ({
        refKey: remoteRefKey(group.remote, branch.name),
        label: `${group.remote}/${branch.name}`,
      })),
    });
  }
  if (tree.tags.length > 0) {
    groups.push({
      key: 'tags',
      titleKey: 'log.tags',
      options: tree.tags.map((tag) => ({ refKey: tagRefKey(tag.name), label: tag.name })),
    });
  }
  return groups;
}

/**
 * Search box semantics: trimmed, case-insensitive substring over the display
 * label — the same law as BranchPane's `matchesBranch`, so the rail filter and
 * this dialog never disagree about what 「origin/dev」 finds. Explicitly NOT
 * rev-parse: no prefix disambiguation, no `refs/heads/` resolution; a tip whose
 * name does not contain the query does not appear, full stop. Remote options
 * match on their qualified label, which is what makes `origin/dev` hit the
 * remote group and miss a same-named local branch.
 *
 * Groups left with no matching option are dropped, so a hit-less section cannot
 * render as an empty header.
 */
export function filterSelectGroups(groups: SelectTipGroup[], query: string): SelectTipGroup[] {
  const needle = query.trim().toLowerCase();
  if (needle === '') return groups;
  return groups
    .map((group) => ({ ...group, options: group.options.filter((option) => option.label.toLowerCase().includes(needle)) }))
    .filter((group) => group.options.length > 0);
}

/**
 * The law of the whole draft, the batch form of `toggleBranch`'s append-and-
 * dedupe — over REF KEYS, which is what the store selection is made of. Existing
 * pins keep their first-picked order (the order the store gave them); keys added
 * inside the dialog append in click order; anything the user unchecked is gone —
 * including pins whose ref has since vanished from the tree and therefore has no
 * row that could be unchecked (keeping them would let OK carry state the screen
 * never showed). Under the ref keys this drop is precisely "the ref was
 * deleted": a ref that merely MOVED still has its row, its key is unchanged, and
 * the pin survives OK to be re-resolved against the new tip. Empty result means
 * 「follow HEAD」.
 */
export function mergeSelection(existing: readonly string[], picked: readonly string[]): string[] {
  const pickedSet = new Set(picked);
  const merged = existing.filter((key) => pickedSet.has(key));
  const seen = new Set(merged);
  for (const key of picked) {
    if (!seen.has(key)) {
      seen.add(key);
      merged.push(key);
    }
  }
  return merged;
}

export interface BranchSelectDialogProps {
  tree: BranchTreeDto | null;
  /** The live store selection (ref keys); the draft starts from it and OK merges into it. */
  selected: readonly string[];
  /** Called on OK with the confirmed ref keys, before the dialog closes. */
  onApply: (refKeys: string[]) => void;
  onClose: () => void;
}

export function BranchSelectDialog({ tree, selected, onApply, onClose }: BranchSelectDialogProps) {
  const { t } = useTranslation();
  const listId = useId();
  const groups = useMemo(() => buildSelectGroups(tree), [tree]);
  // The draft seed: the live selection restricted to refs that have a row. Pins
  // with no row cannot survive OK (see `mergeSelection`). Computed from the tree
  // rather than captured at mount, because the tree can still be loading when
  // the dialog opens — the draft then follows the seed until the first click
  // materializes it, so a late-arriving tree seeds correctly without an effect.
  const seed = useMemo(() => {
    const visible = new Set(groups.flatMap((group) => group.options.map((option) => option.refKey)));
    return selected.filter((key) => visible.has(key));
  }, [groups, selected]);
  // `null` = nothing edited yet. Cancel simply never reads it back into the
  // store; the component is mounted per opening, so unmount discards the draft.
  const [edited, setEdited] = useState<string[] | null>(null);
  const picked = edited ?? seed;
  const [query, setQuery] = useState('');
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});
  const shown = useMemo(() => filterSelectGroups(groups, query), [groups, query]);
  const checked = useMemo(() => new Set(picked), [picked]);
  const loading = tree === null;

  // Same law as `toggleBranch`: second click removes, order of first picks holds.
  const toggle = (refKey: string) =>
    setEdited((current) => {
      const base = current ?? seed;
      return base.includes(refKey) ? base.filter((value) => value !== refKey) : [...base, refKey];
    });

  return (
    <Modal
      open
      title={t('log.selectTitle')}
      onCancel={onClose}
      onOk={() => {
        onApply(mergeSelection(selected, picked));
        onClose();
      }}
      okText={t('context.ok')}
      cancelText={t('context.cancel')}
      // While the tree has not loaded there is nothing to select and no honest
      // answer to give — an OK that would clear the selection is not one.
      okButtonProps={{ disabled: loading }}
      width={PATH_LIST_CONFIRM_WIDTH}
      destroyOnHidden
    >
      <div className="ag-branch-select-search">
        <Input
          autoFocus
          allowClear
          prefix={<SearchOutlined />}
          placeholder={t('log.branchSearch')}
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          spellCheck={false}
        />
      </div>
      {loading ? (
        <div className="ag-dialog-loading">
          <Spin size="small" /> <span>{t('common.loading')}</span>
        </div>
      ) : shown.length > 0 ? (
        <div className="ag-branch-select-list">
          {shown.map((group) => {
            const isCollapsed = collapsed[group.key] ?? false;
            // `useId` can contain ':' (React's format); ids referenced by
            // aria-controls must survive a CSS selector, so only word chars stay.
            const optionListId = `${listId}-${group.key.replace(/[^A-Za-z0-9_-]/g, '-')}`;
            return (
              <div key={group.key} className={`ag-branch-select-group ${isCollapsed ? 'is-collapsed' : ''}`}>
                <button
                  type="button"
                  className="ag-branch-select-group-head"
                  aria-expanded={!isCollapsed}
                  aria-controls={optionListId}
                  onClick={() => setCollapsed((current) => ({ ...current, [group.key]: !isCollapsed }))}
                >
                  <span className="ag-branch-select-caret" aria-hidden="true">
                    ▾
                  </span>
                  <span className="ag-branch-select-group-title">{group.remote ? `${t(group.titleKey)}: ${group.remote}` : t(group.titleKey)}</span>
                  <span className="ag-branch-select-group-count">{group.options.length}</span>
                </button>
                {!isCollapsed ? (
                  <div id={optionListId}>
                    {group.options.map((option) => (
                      // The Checkbox renders its own <label>; the option name is its
                      // child, so the row is one accessible checkbox — clicking the
                      // name toggles, Tab reaches it, Space checks it.
                      <Checkbox
                        key={option.refKey}
                        className="ag-branch-select-item"
                        checked={checked.has(option.refKey)}
                        onChange={() => toggle(option.refKey)}
                      >
                        <span className="ag-branch-select-name" title={option.label}>
                          {option.label}
                        </span>
                      </Checkbox>
                    ))}
                  </div>
                ) : null}
              </div>
            );
          })}
        </div>
      ) : (
        <EmptyState compact title={query.trim() === '' ? t('log.noBranches') : t('log.selectNoMatch')} />
      )}
      {/* The draft's own tally: the footer must answer 「what will OK do?」.
          Zero checked is a real answer, so it is named instead of hidden. */}
      <div className="ag-branch-select-hint">
        {picked.length > 0 ? t('log.selectedCount', { count: picked.length }) : t('log.selectFollowHint')}
      </div>
    </Modal>
  );
}
