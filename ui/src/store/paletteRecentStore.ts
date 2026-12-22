import { create } from 'zustand';
import { readString, writeString } from '../lib/storage';

/**
 * Recently executed palette commands (DESIGN.md 2.9.3 「匹配」: 近期使用置顶).
 * Records *executions*, not visits — a command merely scrolled past or opened
 * and closed is not "recently used". The palette pins these to the top while
 * the query is empty; with a query typed the user is searching, and a pinned
 * command that is a worse match than position one would fight the ranking.
 */

/** Namespaced like every other persisted key in the app (appStore.ts `ai-git.*`). */
const STORAGE_KEY = 'ai-git.paletteRecent';

/**
 * Same bound as appStore's recent repositories (appStore.ts:85 `MAX_RECENT =
 * 10`): the pinned block shares the list's first screen, and beyond a screen
 * of history a "recent" entry is indistinguishable from the full registry.
 */
export const MAX_RECENT = 10;

/** Field separator inside the persisted payload; ids and timestamps never contain it. */
const FIELD_SEPARATOR = '\t';

interface RecentEntry {
  id: string;
  /** Date.now() at execution — order, not display, but kept for debuggability. */
  at: number;
}

interface PaletteRecentState {
  /** Most recent first. */
  entries: RecentEntry[];
  /** Record an execution; re-executing an id moves it to the front. */
  record: (id: string) => void;
  clear: () => void;
}

/**
 * One entry per line, `id<TAB>at`. Line format (not JSON) so a hand-corrupted
 * line fails its own parse instead of poisoning the whole payload: parsing is
 * per line, malformed lines are dropped, and a wholly unparseable payload is
 * the same empty list a first run has. Never throws.
 */
function parse(raw: string): RecentEntry[] {
  const entries: RecentEntry[] = [];
  const seen = new Set<string>();
  for (const line of raw.split('\n')) {
    const [id, at] = line.split(FIELD_SEPARATOR);
    if (!id || id === '' || seen.has(id)) continue;
    const timestamp = Number(at);
    if (!Number.isFinite(timestamp)) continue;
    seen.add(id);
    entries.push({ id, at: timestamp });
    if (entries.length >= MAX_RECENT) break;
  }
  return entries;
}

function serialize(entries: RecentEntry[]): string {
  return entries.map((entry) => `${entry.id}${FIELD_SEPARATOR}${entry.at}`).join('\n');
}

export const usePaletteRecentStore = create<PaletteRecentState>((set, get) => ({
  // Lazily parsed once at store creation; storage failures surface as the
  // empty list readString already swallows into ''.
  entries: parse(readString(STORAGE_KEY, '')),
  record: (id) => {
    const next = [{ id, at: Date.now() }, ...get().entries.filter((entry) => entry.id !== id)].slice(0, MAX_RECENT);
    set({ entries: next });
    writeString(STORAGE_KEY, serialize(next));
  },
  clear: () => {
    set({ entries: [] });
    writeString(STORAGE_KEY, '');
  },
}));

/**
 * id -> pin position (0 = most recent) for the empty-query ordering. A Map,
 * not a sorted id array, because the component's comparator asks "where does
 * this id rank, if anywhere?" per command and needs the miss to be free.
 */
export function pinOrder(entries: readonly RecentEntry[]): ReadonlyMap<string, number> {
  const order = new Map<string, number>();
  entries.forEach((entry, index) => order.set(entry.id, index));
  return order;
}
