import { useEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { App as AntApp, Input, Modal } from 'antd';
import { useTranslation } from 'react-i18next';
import { cachedInitials } from '../../i18n/pinyinInitials';
import { resolvePaletteCommands } from '../../lib/commandRegistry';
import type { PaletteCommandId, PaletteContext, ResolvedPaletteCommand } from '../../lib/commandRegistry';
import { guardedClose, guardedRepoClose } from '../../lib/editClose';
import { EXCLUDE_ADDRESS, ROOT_GITIGNORE_ADDRESS } from '../../lib/ignoreAddress';
import { tabScope } from '../../lib/stageScope';
import { isDetachedWindow } from '../../lib/windowRole';
import { matches } from '../../lib/paletteMatch';
import type { MatchRange } from '../../lib/paletteMatch';
import { useAppStore } from '../../store/appStore';
import { useDiffStore } from '../../store/diffStore';
import { useLogStore } from '../../store/logStore';
import { pinOrder, usePaletteRecentStore } from '../../store/paletteRecentStore';
import { useSettingsStore } from '../../store/settingsStore';
import { useUiStore } from '../../store/uiStore';
import { nextLanguage } from '../../i18n';

/** The registry entry with titles/reasons resolved for this render (see lib/commandRegistry), plus this component's executor. */
type PaletteCommand = ResolvedPaletteCommand & { run: () => void };

interface PaletteRow {
  command: PaletteCommand;
  /** Hit ranges into `command.label`; empty when nothing can be highlighted. */
  ranges: readonly MatchRange[];
  /** True when the row is pinned by recency (empty-query mode only). */
  pinned: boolean;
}

/**
 * Virtual scrolling is deliberately NOT used (DESIGN.md 2.9.3 lists it as an
 * option; this records why it stays off): the command registry
 * (lib/commandRegistry.ts) is a static, audited table — 42 entries, one per
 * user-facing action, guarded by a test that pins the count — so the list can
 * only grow if someone edits that file and its test together, whereas the
 * tree that DOES virtualize (ChangeTree.tsx `VIRTUALIZE_AFTER = 200`) faces
 * thousands of paths. The palette list scrolls at 320px ≈ ten 32px rows;
 * mounting all 42 rows costs less than windowing bookkeeping. If the registry
 * ever becomes dynamic (DESIGN.md 2.12.8 merges it with the context-menu
 * host), `@tanstack/react-virtual` (already a dependency) with the same
 * threshold is the escape hatch — the `[data-index]` scroll effect below is
 * what its scroller would replace.
 */
const PALETTE_VIRTUALIZE_THRESHOLD = 200;

/**
 * Split `label` around `ranges` (ascending, non-overlapping, whole characters
 * per range — see paletteMatch.MatchRange) and wrap each hit in `<mark>`.
 */
function highlightLabel(label: string, ranges: readonly MatchRange[]): ReactNode {
  if (ranges.length === 0) return label;
  const parts: ReactNode[] = [];
  let cursor = 0;
  ranges.forEach((range, index) => {
    if (range.start > cursor) parts.push(label.slice(cursor, range.start));
    parts.push(
      <mark key={index} className="ag-palette-hit">
        {label.slice(range.start, range.end)}
      </mark>,
    );
    cursor = range.end;
  });
  if (cursor < label.length) parts.push(label.slice(cursor));
  return parts;
}

export interface CommandPaletteProps {
  open: boolean;
  onClose: () => void;
  /**
   * Re-open the palette — required by the palette's own `open-palette` command.
   * `runCommand` closes the palette before running, so the executor cannot open
   * it from inside; the opener lives in App, which owns the visibility state.
   */
  onRequestOpen: () => void;
}

export function CommandPalette({ open, onClose, onRequestOpen }: CommandPaletteProps) {
  const { t } = useTranslation();
  // The close rows below need the same dialog host and toast surface the shell chord
  // uses (lib/editClose takes both as inputs so the guard stays free of AntD). The
  // palette already renders its own confirm `Modal` for the destructive-restart flow,
  // but that one is declarative JSX owned by this component's state; the guard needs
  // the imperative `modal.confirm` from the `AntApp` provider, which is what every
  // other guard call site in the shell passes.
  const { message, modal } = AntApp.useApp();
  const [query, setQuery] = useState('');
  const [active, setActive] = useState(0);
  const listRef = useRef<HTMLDivElement | null>(null);

  const activeRepoId = useAppStore((state) => state.activeRepoId);
  const activeTabId = useAppStore((state) => state.activeTabId);
  const language = useAppStore((state) => state.language);
  const setLanguage = useAppStore((state) => state.setLanguage);
  const resetLayout = useAppStore((state) => state.resetLayout);
  const refreshActive = useAppStore((state) => state.refreshActive);
  const closeTab = useAppStore((state) => state.closeTab);
  const setGroupMode = useAppStore((state) => state.setGroupMode);
  const showIgnored = useAppStore((state) => state.showIgnored);
  const setShowIgnored = useAppStore((state) => state.setShowIgnored);
  const patchAppearance = useSettingsStore((state) => state.patchAppearance);
  const openDialog = useUiStore((state) => state.openDialog);
  const activeDiffId = useDiffStore((state) => state.activeTabId);
  // The tab object itself, not just its id: `compare-three-way` opens the editor
  // on the file the viewer is showing, and a palette command that cannot name
  // its own target is a guard (`needsThreeWay`) pointing at nothing. `find`
  // returns the store's own object or null, so the selector stays reference-stable.
  const activeDiffTab = useDiffStore((state) => state.tabs.find((tab) => tab.id === state.activeTabId) ?? null);
  const closeDiff = useDiffStore((state) => state.closeTab);
  const setLogTab = useLogStore((state) => state.setTab);
  const recentEntries = usePaletteRecentStore((state) => state.entries);
  const recordRecent = usePaletteRecentStore((state) => state.record);

  const commands = useMemo<PaletteCommand[]>(() => {
    // The registry answers availability (DESIGN.md 2.9.3 技术); this component
    // supplies the executors it deliberately does not store — a `run` closure
    // here is what would force lib/commandRegistry to import every store.
    // `Record<PaletteCommandId, ...>` is the compiler's proof that every
    // registry entry has exactly one executor.
    const ctx: PaletteContext = {
      hasRepo: Boolean(activeRepoId),
      hasActiveDiff: Boolean(activeDiffId),
      showIgnored,
      // `tabScope`, not `stageScope(tab.kind)`: the worktree tab is the one scope
      // the header can re-aim, and the kind alone reports the HEAD scope for a
      // tab aimed at a tag. That arm would unlock 「比较三方并暂存」 on a tab whose
      // middle column writes an index the comparison on screen does not address
      // (lib/stageScope `OFF_BASELINE_SCOPE.threeWayStagable`).
      threeWayStagable: activeDiffTab ? tabScope(activeDiffTab).threeWayStagable : false,
      hunkWritable: activeDiffTab ? tabScope(activeDiffTab).hunkWritable : false,
      hunkDirection: activeDiffTab ? tabScope(activeDiffTab).direction : null,
      // Read once per render from the module-level cache (lib/windowRole), so this
      // is not a bridge call in a memo path. The registry needs it because the
      // pane's refusals are about *which surfaces this window mounts* — a fact no
      // boolean in this record implies.
      detached: isDetachedWindow(),
    };
    const dispatch = (name: string) => window.dispatchEvent(new CustomEvent(name));
    const executors: Record<PaletteCommandId, () => void> = {
      open: () => dispatch('ag:open-repo'),
      clone: () => openDialog({ kind: 'clone' }),
      init: () => openDialog({ kind: 'initRepo' }),
      fetch: () => openDialog({ kind: 'update' }),
      'fetch-all': () => dispatch('ag:fetch-all'),
      pull: () => openDialog({ kind: 'update' }),
      push: () => openDialog({ kind: 'push' }),
      refresh: () => void refreshActive(),
      rollback: () => dispatch('ag:open-rollback'),
      stash: () => openDialog({ kind: 'stash' }),
      'worktree-add': () => openDialog({ kind: 'worktreeAdd' }),
      'new-branch': () => openDialog({ kind: 'newBranch' }),
      'new-tag': () => openDialog({ kind: 'createTag' }),
      remotes: () => openDialog({ kind: 'remotes' }),
      'op-history': () => openDialog({ kind: 'operationHistory' }),
      'show-reflog': () => openDialog({ kind: 'reflog' }),
      'apply-patch': () => openDialog({ kind: 'applyPatch' }),
      // Gap ④: each command names its file, so no address is guessed here — the
      // constants are the same spellings `lib/ignoreAddress` routes rows to, and
      // the dialog's title shows the file it opened for confirmation.
      'edit-gitignore': () => openDialog({ kind: 'ignoreFile', address: ROOT_GITIGNORE_ADDRESS, originPath: null }),
      'edit-exclude': () => openDialog({ kind: 'ignoreFile', address: EXCLUDE_ADDRESS, originPath: null }),
      'git-console': () => openDialog({ kind: 'gitConsole' }),
      'interactive-rebase': () => dispatch('ag:interactive-rebase'),
      // §5.4. Same shape as focus-search: the dialog is mounted by the log pane,
      // so bring that pane on screen first and dispatch on the next frame.
      'goto-ref': () => {
        setLogTab('log');
        dispatch('ag:show-log');
        requestAnimationFrame(() => dispatch('ag:goto-ref'));
      },
      'stage-hunks': () => dispatch('ag:stage-included-hunks'),
      // Guarded by `needsThreeWay`, so the tab exists and its scope writes the
      // index whenever this runs; the `?.` only keeps the compiler honest about
      // the one state the guard cannot express (id set, tab gone).
      'compare-three-way': () => activeDiffTab && openDialog({ kind: 'threeWayStage', path: activeDiffTab.path }),
      'toggle-blame': () => dispatch('ag:toggle-blame'),
      'task-center': () => dispatch('ag:open-task-center'),
      expand: () => dispatch('ag:expand-all'),
      collapse: () => dispatch('ag:collapse-all'),
      'group-dir': () => setGroupMode('directory'),
      'group-module': () => setGroupMode('module'),
      'focus-commit': () => {
        dispatch('ag:focus-commit');
      },
      'focus-search': () => {
        setLogTab('log');
        dispatch('ag:show-log');
        requestAnimationFrame(() => dispatch('ag:focus-log-search'));
      },
      'toggle-ignored': () => setShowIgnored(!showIgnored),
      'reset-layout': resetLayout,
      settings: () => openDialog({ kind: 'settings' }),
      'theme-light': () => patchAppearance({ theme: 'light' }),
      'theme-dark': () => patchAppearance({ theme: 'dark' }),
      'theme-system': () => patchAppearance({ theme: 'system' }),
      language: () => setLanguage(nextLanguage(language)),
      'log-tab': () => {
        setLogTab('log');
        dispatch('ag:show-log');
      },
      'worktree-tab': () => {
        setLogTab('worktree');
        dispatch('ag:show-worktree');
      },
      'submodule-tab': () => {
        setLogTab('submodule');
        dispatch('ag:show-submodule');
      },
      'lfs-tab': () => {
        setLogTab('lfs');
        dispatch('ag:show-lfs');
      },
      // Row ⑨ (DESIGN.md 2.3) makes both close rows data-loss paths: the diff tab can
      // hold text the disk does not have, and the repository row goes through
      // `appStore.closeTab`, which releases the engine session. The palette runs its
      // command and closes itself before `run` fires, so a guard dialog opened from
      // here is the only answer the user gets — which is why the refusal toasts
      // through `message` rather than dying with the dismissed list (lib/editClose).
      'close-diff': () => {
        if (!activeDiffId) return;
        guardedClose({
          request: 'palette-close-tab',
          subjectId: activeDiffId,
          ids: [activeDiffId],
          modal,
          notify: message,
          translate: t,
          onConfirmed: (ids) => {
            for (const id of ids) closeDiff(id);
          },
        });
      },
      'close-repo': () => {
        // Keyed on the tab, not the repository: a tab whose path could not be
        // opened is still a tab the user wants out of the strip (5.10).
        if (!activeTabId) return;
        // `activeRepoId` is the selected tab's engine id and null for an invalid tab
        // (appStore `withSelection`) — an invalid tab has no session, so it cannot
        // hold an editor and the guard lets it close, which matches the chord's
        // reasoning in App.tsx. Repository closes are refused, never prompted: one
        // yes over unseen files would also destroy the session that makes a later
        // reload possible (lib/editGuard `REPOSITORY_REQUESTS`).
        if (
          guardedRepoClose({
            request: 'repo-close',
            scopeRepo: activeRepoId,
            notify: message,
            translate: t,
          })
        ) {
          void closeTab(activeTabId);
        }
      },
      // runCommand has already closed the palette when these run. `open-palette`
      // therefore goes through the App-owned opener (the close-then-run order
      // is the contract every other executor relies on); without it the command
      // would be a no-op that quietly dismisses the list.
      'open-palette': () => onRequestOpen(),
      // Same click the Ctrl+O hub row performs (lib/shortcuts `commit-options`):
      // one element, one behaviour, whichever surface started it.
      'open-commit-options': () => document.getElementById('ag-commit-options')?.click(),
    };
    // Labels resolve per render through `t`, so a language switch retitles the
    // list; runCommand below looks the executor up by id at press time.
    return resolvePaletteCommands(ctx, t).map((command) => Object.assign(command, { run: executors[command.id] }));
  }, [
    t,
    activeRepoId,
    showIgnored,
    setShowIgnored,
    refreshActive,
    setGroupMode,
    resetLayout,
    patchAppearance,
    openDialog,
    language,
    setLanguage,
    setLogTab,
    activeDiffId,
    activeDiffTab,
    closeDiff,
    activeTabId,
    closeTab,
    // The close executors ask the guard through these two hosts; the memo must not
    // outlive them any more than it outlives `closeTab` (a stale host here is a
    // dialog bound to a dead provider, and the two are memo-stable so this costs
    // the 44-command rebuild nothing outside a real change).
    modal,
    message,
    onRequestOpen,
  ]);

  const rows = useMemo<PaletteRow[]>(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) {
      // Recency pinning is empty-query-only (DESIGN.md 2.9.3 近期使用置顶):
      // with a query typed, the ranking answers the search, and pinning a
      // worse match above a better one would fight it.
      const pins = pinOrder(recentEntries);
      const ordered = [...commands];
      // Stable sort (guaranteed since ES2019): commands without a pin share
      // the sentinel rank and therefore keep registry order.
      ordered.sort((a, b) => (pins.get(a.id) ?? Number.MAX_SAFE_INTEGER) - (pins.get(b.id) ?? Number.MAX_SAFE_INTEGER));
      return ordered.map((command) => ({ command, ranges: [], pinned: pins.has(command.id) }));
    }
    const hits: { command: PaletteCommand; rank: number; ranges: readonly MatchRange[] }[] = [];
    for (const command of commands) {
      const match = matches(needle, command.label, cachedInitials(command.label), command.id);
      if (!match) continue;
      // An initials hit or an id-only hit has no honest label span to mark.
      hits.push({ command, rank: match.rank, ranges: match.fromLabel ? match.ranges : [] });
    }
    // Stable again: same-rank commands keep registry order, so the authoring
    // order above doubles as the tie-break priority list.
    hits.sort((a, b) => a.rank - b.rank);
    return hits.map((hit) => ({ command: hit.command, ranges: hit.ranges, pinned: false }));
  }, [commands, query, recentEntries]);

  useEffect(() => {
    if (import.meta.env.DEV && rows.length > PALETTE_VIRTUALIZE_THRESHOLD) {
      console.warn('[palette] registry outgrew the plain-list threshold — see PALETTE_VIRTUALIZE_THRESHOLD');
    }
  }, [rows.length]);

  useEffect(() => {
    if (open) {
      setQuery('');
      setActive(0);
    }
  }, [open]);

  useEffect(() => {
    setActive((current) => Math.min(current, Math.max(0, rows.length - 1)));
  }, [rows.length]);

  useEffect(() => {
    const node = listRef.current?.querySelector(`[data-index="${active}"]`);
    node?.scrollIntoView({ block: 'nearest' });
  }, [active]);

  const runCommand = (command: PaletteCommand | undefined) => {
    if (!command || command.reason) return;
    recordRecent(command.id);
    onClose();
    command.run();
  };

  const move = (direction: 1 | -1) => {
    if (rows.length === 0) return;
    let next = active;
    for (let step = 0; step < rows.length; step += 1) {
      next = (next + direction + rows.length) % rows.length;
      if (!rows[next]?.command.reason) break;
    }
    setActive(next);
  };

  return (
    <Modal
      open={open}
      onCancel={onClose}
      footer={null}
      closable={false}
      width={540}
      className="ag-palette-modal"
      styles={{ body: { padding: 0 } }}
      style={{ top: 96 }}
    >
      <Input
        size="large"
        variant="borderless"
        autoFocus
        value={query}
        placeholder={t('palette.placeholder')}
        onChange={(event) => setQuery(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === 'ArrowDown') {
            event.preventDefault();
            move(1);
          } else if (event.key === 'ArrowUp') {
            event.preventDefault();
            move(-1);
          } else if (event.key === 'Enter') {
            event.preventDefault();
            runCommand(rows[active]?.command);
          }
        }}
      />
      <div className="ag-palette-list" ref={listRef}>
        {rows.length === 0 ? (
          <div className="ag-palette-empty">{t('palette.noResults')}</div>
        ) : (
          rows.map((row, index) => (
            <button
              key={row.command.id}
              type="button"
              data-index={index}
              className={`ag-palette-item ${index === active ? 'is-active' : ''} ${
                row.command.reason ? 'is-disabled' : ''
              }`}
              aria-disabled={row.command.reason ? true : undefined}
              title={row.command.reason}
              onMouseEnter={() => setActive(index)}
              onClick={() => runCommand(row.command)}
            >
              <span className="ag-palette-label">
                {/* Wrapper span: `.ag-palette-label` is inline-flex with a gap, so
                    the fragment runs need one inline box or every slice would be
                    its own gapped flex item. */}
                <span>{highlightLabel(row.command.label, row.ranges)}</span>
                {row.pinned ? <span className="ag-palette-pinned">{t('palette.recentBadge')}</span> : null}
                {row.command.reason ? <span className="ag-menu-hint"> ({row.command.reason})</span> : null}
              </span>
              {row.command.shortcut ? <kbd>{row.command.shortcut}</kbd> : null}
            </button>
          ))
        )}
      </div>
      <div className="ag-palette-footer">
        {rows.some((row) => row.pinned) ? t('palette.recentHint') : t('palette.title')}
      </div>
    </Modal>
  );
}
