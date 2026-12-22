/**
 * Which diff tabs hold an open inline editor, and which of them hold unsaved text
 * (DESIGN.md 2.3 row ⑨).
 *
 * The state lives here rather than inside `InlineEditSurface` for one reason: the
 * things that need the answer are not the panel. `DiffArea` needs it to render the
 * ✎ toggle and the dirty dot on a tab; `lib/editGuard` needs it to decide whether a
 * close may proceed; `App.tsx`'s `close-innermost` chord and the command palette
 * need it for lanes that can close a tab while the panel is unmounted or a different
 * tab is selected. Selection-shaped state that outlives the component which owns it
 * is exactly what the other stores in this directory are for — the same argument
 * `submoduleStore` makes for a selection that a tab switch must not cost.
 *
 * What is deliberately *not* stored: the text. The textarea owns the pending bytes,
 * because it is the only place they exist while the user types, and copying them
 * into a store would create a second source of truth for "what is on screen" — the
 * kind of drift that shows up as a save that writes different bytes than the user
 * read. The store keeps only the *fact* that they differ ({@link EditorEntry.dirty}),
 * which is what every one of the readers above actually asked about. Neither is the
 * staleness token stored: it addresses a specific read, and holding it where a
 * different tab could read it back is how a stale write gets attempted. It stays in
 * the panel that read it ({@link lib/inlineEdit.EditDocument.token}).
 *
 * No dialog and no IPC: `offerRecovery` needs `AntApp`'s context, so a store that
 * opened dialogs would only work when imported under the provider. The panel reports
 * failures; this file only answers questions.
 */
import { create } from 'zustand';
import { useAppStore } from './appStore';
import { useDiffStore } from './diffStore';
import type { CloseTargetTab } from '../lib/editGuard';

/** One diff tab with an editor open on it. */
export interface EditorEntry {
  /** The diff tab this editor belongs to — the key, and the only id a close needs. */
  tabId: string;
  repoId: string;
  /** Engine-canonical path, for the sentence that has to name the file. */
  path: string;
  /**
   * `path` normalized for comparison, not for display.
   *
   * Windows path comparison is case-insensitive and both separators work, and this
   * repo opens repositories on Windows first (DESIGN.md 4.11): two spellings of one
   * file are one file. Forward-slash plus lowercase is the form git itself uses
   * internally (`core/src/domain/eol.rs` normalizes the same way for the attribute
   * lookup), so the UI's comparison cannot be stricter than the engine's.
   */
  pathKey: string;
  /** The panel's text differs from what the last read or save produced. */
  dirty: boolean;
  /** A read or a write is in flight for this editor. */
  saving: boolean;
}

interface EditorState {
  /** Keyed by tab id: a tab is the unit every reader here thinks in. */
  editors: Record<string, EditorEntry>;
  /** Show an editor for `tabId`. Idempotent, so a re-render cannot reset a dirty panel. */
  open: (tabId: string, repoId: string, path: string) => void;
  /** Stop tracking `tabId` — called when its editor closes *or* when its tab closes. */
  close: (tabId: string) => void;
  setDirty: (tabId: string, dirty: boolean) => void;
  setSaving: (tabId: string, saving: boolean) => void;
  /** Forget every editor, whatever the reason. */
  reset: () => void;
}

/** Normalize a repo-relative path for comparison; see {@link EditorEntry.pathKey}. */
export function pathKeyOf(path: string): string {
  return path.replace(/\\/g, '/').toLowerCase();
}

export const useEditorStore = create<EditorState>((set, get) => ({
  editors: {},

  open: (tabId, repoId, path) => {
    const current = get().editors[tabId];
    // Same tab, same file: keep the entry, so a re-render or a re-click of ✎ cannot
    // clear a dirty flag the user has earned. `repoId` may legitimately change under
    // a stable tab id only through `closeTab` + re-open, and a tab whose identity
    // changed is addressed by a different id (diffStore `identityOf`), so the fields
    // below only ever re-write the same values here.
    if (current) {
      if (current.repoId === repoId && current.path === path) return;
      set((state) => ({
        editors: { ...state.editors, [tabId]: { ...current, repoId, path, pathKey: pathKeyOf(path) } },
      }));
      return;
    }
    set((state) => ({
      editors: {
        ...state.editors,
        [tabId]: { tabId, repoId, path, pathKey: pathKeyOf(path), dirty: false, saving: false },
      },
    }));
  },

  close: (tabId) => {
    if (!get().editors[tabId]) return;
    set((state) => {
      const { [tabId]: _dropped, ...rest } = state.editors;
      return { editors: rest };
    });
  },

  setDirty: (tabId, dirty) => {
    const current = get().editors[tabId];
    if (!current || current.dirty === dirty) return;
    set((state) => ({ editors: { ...state.editors, [tabId]: { ...current, dirty } } }));
  },

  setSaving: (tabId, saving) => {
    const current = get().editors[tabId];
    if (!current || current.saving === saving) return;
    set((state) => ({ editors: { ...state.editors, [tabId]: { ...current, saving } } }));
  },

  reset: () => set({ editors: {} }),
}));

/** The editor tracked for a tab, or null when no editor is open on it. */
export function editorOf(tabId: string | null): EditorEntry | null {
  if (!tabId) return null;
  return useEditorStore.getState().editors[tabId] ?? null;
}

/** Whether the tab holds unsaved text — the question every close lane asks. */
export function isEditorDirty(tabId: string | null): boolean {
  return editorOf(tabId)?.dirty === true;
}

/**
 * The dirty tabs, in diff-strip order, optionally limited to one repository.
 *
 * Strip order rather than insertion order because the discard prompt names files in
 * the order the user can see them (`lib/editGuard`'s `dirtyTabs`), and a list that
 * contradicts the strip reads as a bug at the worst possible moment. The strip is
 * the only place that order exists, which is why this reads `useDiffStore` instead
 * of sorting the record.
 *
 * Returned as {@link CloseTargetTab} rather than as entries on purpose: the guard
 * needs three fields and no more, so the store's internals (path key, saving flag)
 * cannot leak into a decision that destroys work.
 */
export function dirtyTabs(repoId?: string | null): CloseTargetTab[] {
  const editors = useEditorStore.getState().editors;
  const tabs = useDiffStore.getState().tabs;
  const out: CloseTargetTab[] = [];
  for (const tab of tabs) {
    if (repoId && tab.repoId !== repoId) continue;
    const entry = editors[tab.id];
    if (entry?.dirty) out.push({ id: tab.id, repoId: tab.repoId, path: entry.path });
  }
  return out;
}

/** Whether `repoId` has any unsaved editor — the repository-close refusal's test. */
export function hasDirtyEditor(repoId: string | null): boolean {
  if (!repoId) return false;
  return dirtyTabs(repoId).length > 0;
}

/**
 * Tab ids with an open editor, for surfaces that must not offer a second one.
 *
 * Not filtered on dirtiness: an open-but-clean editor is still an open editor, and a
 * toggle that only remembers dirty panels would appear to un-toggle itself.
 */
export function openEditorTabIds(repoId?: string | null): string[] {
  const editors = useEditorStore.getState().editors;
  return Object.values(editors)
    .filter((entry) => !repoId || entry.repoId === repoId)
    .map((entry) => entry.tabId);
}

/** The editor open on `repoId`/`path`, whatever tab it is — see {@link EditorEntry.pathKey}. */
export function editorForPath(repoId: string, path: string): EditorEntry | null {
  const key = pathKeyOf(path);
  for (const entry of Object.values(useEditorStore.getState().editors)) {
    if (entry.repoId === repoId && entry.pathKey === key) return entry;
  }
  return null;
}

/**
 * Whether an editor panel holds unsaved text for this path, in this repository,
 * in ANY tab.
 *
 * Path-scoped rather than tab-scoped like {@link isEditorDirty} because the
 * worktree-writing lanes address a file, not a tab: the same file can be open in two
 * diff tabs (one per baseline), and a revert started from the clean tab would
 * overwrite the bytes on disk that the other tab's buffer was edited against.
 * Checking only the active tab would therefore ask the wrong question.
 */
export function isPathEditorDirty(repoId: string, path: string): boolean {
  return editorForPath(repoId, path)?.dirty === true;
}

/**
 * Cleanup: drop the entries whose tab is gone.
 *
 * The diff store owns tab lifetime and has no idea an editor exists (`closeTab`,
 * `closeOthers`, `closeAll`, `closeRepo` and the restore path all remove tabs).
 * Rather than teach each of those lanes about this store — five edit points in a
 * file this feature must not need to touch — the entries follow the tabs, so a tab
 * that disappears cannot leave a dirty record behind. A stale dirty record is not
 * cosmetic: it would make the *next* tab to hold that id, or a repository close, ask
 * about a file that is no longer open.
 *
 * This is a cleanup of *tracking*, not a silent discard of work: by the time a tab is
 * removed the guard has already been asked (lib/editGuard), and the paths the diff
 * store can drop without asking are ones with no editor at all.
 */
let lastTabs = useDiffStore.getState().tabs;
useDiffStore.subscribe((state) => {
  if (state.tabs === lastTabs) return;
  lastTabs = state.tabs;
  const live = new Set(state.tabs.map((tab) => tab.id));
  const editors = useEditorStore.getState().editors;
  const stale = Object.keys(editors).filter((tabId) => !live.has(tabId));
  if (stale.length > 0) {
    useEditorStore.setState((current) => {
      const next = { ...current.editors };
      for (const tabId of stale) delete next[tabId];
      return { editors: next };
    });
  }
});

/**
 * Cleanup: drop the entries whose repository session is gone.
 *
 * `appStore.closeTab` releases the engine session and only then shrinks `repos`;
 * diffStore's own `closeRepo` normally removes the tabs in the same tick, but the
 * order between two independent stores is not something to depend on. Both cleanups
 * are idempotent and cheap, and the second one is what guarantees that a repository
 * whose tabs were closed through a lane that skipped the diff store cannot keep a
 * dirty record alive — which would otherwise block every later close of a
 * re-opened repository with a prompt about a file the user cannot see.
 */
let lastRepos = useAppStore.getState().repos;
useAppStore.subscribe((state) => {
  if (state.repos === lastRepos) return;
  lastRepos = state.repos;
  const live = new Set<string>();
  for (const tab of state.repos) if (tab.kind === 'open') live.add(tab.repoId);
  const editors = useEditorStore.getState().editors;
  const stale = Object.keys(editors).filter((tabId) => {
    const entry = editors[tabId];
    return entry !== undefined && !live.has(entry.repoId);
  });
  if (stale.length > 0) {
    useEditorStore.setState((current) => {
      const next = { ...current.editors };
      for (const tabId of stale) delete next[tabId];
      return { editors: next };
    });
  }
});
