import { readJson, writeJson } from './storage';

/**
 * Session document: the repository tabs and the active tab of the previous run
 * (DESIGN.md 2.13.3 启动恢复).
 *
 * Only what 2.13.3 leaves unassigned elsewhere lives here. The panel layout,
 * theme, language, scale and density already have their own persisted keys
 * (2.13.1 外观 + 5.2) and the window position/size belongs to the OS window
 * (tauri-plugin-window-state), so duplicating them here would create a second
 * source of truth that can disagree with the first.
 *
 * Repositories are stored as paths rather than engine ids because a session id
 * only exists while the engine holds the repository: after a restart there is
 * nothing to look up. The canonical form of the path *is* the id
 * (`RepoId::new(display_path(canonical))`), so re-opening converges on the same
 * id a live session would have had, and a path whose spelling drifted still
 * dedupes to the tab the engine returns.
 */

/** Bumped whenever the stored shape changes; older documents are discarded. */
export const SESSION_SCHEMA_VERSION = 1;

const SESSION_KEY = 'ai-git.session';

export interface SessionTab {
  path: string;
  name: string;
  /**
   * When this tab was last brought to the front, epoch ms. Persisted so a session
   * larger than the restore limit can be trimmed by recency (see
   * `pickRestoreTabs`) instead of by strip position, which carries no meaning
   * about what the user cares about.
   */
  lastActive: number;
}

export interface SessionDocument {
  version: number;
  /** Strip order, left to right. */
  tabs: SessionTab[];
  /** Path of the tab that was active, or null when the strip was empty. */
  activePath: string | null;
}

const EMPTY: SessionDocument = { version: SESSION_SCHEMA_VERSION, tabs: [], activePath: null };

function isTab(value: unknown): value is SessionTab {
  if (typeof value !== 'object' || value === null) return false;
  const tab = value as Partial<SessionTab>;
  return typeof tab.path === 'string' && tab.path.length > 0;
}

/**
 * Reads the previous session, or an empty document. A document written by a
 * newer build is discarded rather than guessed at: the tabs it describes may
 * depend on behaviour this build does not have, and silently opening the wrong
 * repositories is worse than opening none.
 */
export function readSession(): SessionDocument {
  const stored = readJson<Partial<SessionDocument>>(SESSION_KEY, EMPTY);
  if (stored.version !== SESSION_SCHEMA_VERSION) return EMPTY;
  const rawTabs = Array.isArray(stored.tabs) ? stored.tabs : [];
  const tabs: SessionTab[] = [];
  const seen = new Set<string>();
  for (const entry of rawTabs) {
    if (!isTab(entry) || seen.has(entry.path)) continue;
    seen.add(entry.path);
    tabs.push({
      path: entry.path,
      // An entry written by an earlier build may lack a display name; deriving it
      // from the path keeps the tab labelled instead of blank.
      name: typeof entry.name === 'string' && entry.name ? entry.name : nameFromPath(entry.path),
      lastActive: typeof entry.lastActive === 'number' ? entry.lastActive : 0,
    });
  }
  const activePath =
    typeof stored.activePath === 'string' && seen.has(stored.activePath) ? stored.activePath : null;
  return { version: SESSION_SCHEMA_VERSION, tabs, activePath };
}

export function writeSession(document: SessionDocument): void {
  writeJson(SESSION_KEY, document);
}

export function clearSession(): void {
  writeSession(EMPTY);
}

/**
 * The subset of a session worth reopening when there are more tabs than the
 * configured limit (DESIGN.md 2.13.1 行为, mirrors the diff-tab limit whose stated
 * purpose is avoiding startup jank).
 *
 * The active tab always survives: it is the repository the user was looking at,
 * and a restore that drops it makes startup *slower* than doing nothing. The
 * remaining budget goes to the most recently active tabs, because those are the
 * ones the user was switching between. The result keeps the original strip
 * order, so a trimmed session still looks like the strip it came from.
 */
export function pickRestoreTabs(
  document: SessionDocument,
  limit: number,
): SessionTab[] {
  if (limit <= 0) return [];
  if (document.tabs.length <= limit) return document.tabs;
  const keep = new Set<string>();
  if (document.activePath) keep.add(document.activePath);
  const byRecency = document.tabs
    .filter((tab) => tab.path !== document.activePath)
    .sort((a, b) => b.lastActive - a.lastActive);
  for (const tab of byRecency) {
    if (keep.size >= limit) break;
    keep.add(tab.path);
  }
  return document.tabs.filter((tab) => keep.has(tab.path));
}

function nameFromPath(path: string): string {
  const trimmed = path.replace(/[\\/]+$/, '');
  const index = Math.max(trimmed.lastIndexOf('/'), trimmed.lastIndexOf('\\'));
  return index >= 0 ? trimmed.slice(index + 1) : trimmed;
}
