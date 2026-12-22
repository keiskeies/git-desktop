import { readJson, writeJson } from './storage';

/**
 * Commit-message drafts, persisted per repository (DESIGN.md 2.13.3 提交信息草稿).
 *
 * The store is keyed by repository *path*, not by a session counter, because the
 * point of the store is to survive the session: after a crash or an exit there is
 * no engine and no session, only the folder the user will re-open. The canonical
 * path is the engine's id (`RepoId::new(display_path(canonical))` in
 * core/src/app/router.rs), so the same checkout produces the same key across a
 * restart -- the property a draft store needs and a monotonic id would not give.
 *
 * Writes are debounced (2.13.3 fixes the interval at 500ms) and additionally
 * flushed when the page is hidden or unloaded. A keystroke that is never persisted
 * cannot be recovered, which is the entire requirement; the lifecycle hooks exist
 * because a debounce timer does not outlive the process.
 */

/** 2.13.3: 输入 500ms 防抖保存. */
export const DRAFT_SAVE_DEBOUNCE_MS = 500;

const DRAFTS_KEY = 'ai-git.drafts';

/** Bumped whenever the stored shape changes; mismatched stores are discarded. */
export const DRAFT_SCHEMA_VERSION = 1;

interface DraftEntry {
  message: string;
  /** Epoch ms of the last write, for diagnostics and future expiry rules. */
  updatedAt: number;
}

interface DraftStore {
  version: number;
  drafts: Record<string, DraftEntry>;
}

const EMPTY: DraftStore = { version: DRAFT_SCHEMA_VERSION, drafts: {} };

let cache: DraftStore | null = null;
/** Repositories with a scheduled write, and the message that write will store. */
const pending = new Map<string, { message: string; timer: number }>();
const listeners = new Set<() => void>();
let lifecycleBound = false;

function load(): DraftStore {
  if (cache) return cache;
  const stored = readJson<Partial<DraftStore>>(DRAFTS_KEY, EMPTY);
  const drafts: Record<string, DraftEntry> = {};
  // A store written by a newer build is discarded rather than re-serialised:
  // keeping it verbatim would carry fields this build does not understand, and
  // rewriting it would silently drop them.
  if (stored.version === DRAFT_SCHEMA_VERSION && stored.drafts && typeof stored.drafts === 'object') {
    for (const [path, entry] of Object.entries(stored.drafts)) {
      if (typeof entry?.message === 'string') {
        drafts[path] = {
          message: entry.message,
          updatedAt: typeof entry.updatedAt === 'number' ? entry.updatedAt : 0,
        };
      }
    }
  }
  cache = { version: DRAFT_SCHEMA_VERSION, drafts };
  return cache;
}

function persist(): void {
  if (!cache) return;
  writeJson(DRAFTS_KEY, cache);
}

/**
 * Bind the lifecycle flush once, lazily. Registering during module import would
 * run in the pre-paint bootstrap on every start; the listeners only matter once a
 * draft actually exists.
 */
function bindLifecycle(): void {
  if (lifecycleBound || typeof window === 'undefined') return;
  lifecycleBound = true;
  const flush = () => flushAll();
  window.addEventListener('pagehide', flush);
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) flush();
  });
}

/** The persisted message for a repository, or '' when there is no draft. */
export function readDraft(repoId: string): string {
  return load().drafts[repoId]?.message ?? '';
}

/**
 * Whether a draft is on disk (or about to be) for a repository -- the
 * 「有草稿」 tab marker (2.13.3).
 *
 * A pending write counts: the marker appears the moment the user types instead of
 * 500ms after their first pause, which would make the tab blink while they write.
 */
export function hasDraft(repoId: string): boolean {
  const scheduled = pending.get(repoId);
  if (scheduled) return scheduled.message !== '';
  return (load().drafts[repoId]?.message ?? '') !== '';
}

/**
 * Schedule a save. An empty message is written immediately rather than debounced:
 * clearing a draft is a deliberate act, and a crash inside the debounce window
 * would silently resurrect text the user deleted.
 */
export function scheduleDraftSave(repoId: string, message: string): void {
  bindLifecycle();
  const scheduled = pending.get(repoId);
  if (scheduled) window.clearTimeout(scheduled.timer);
  pending.delete(repoId);
  if (!message) {
    writeEntry(repoId, '');
    emit();
    return;
  }
  if ((load().drafts[repoId]?.message ?? '') === message) return;
  pending.set(repoId, {
    message,
    timer: window.setTimeout(() => {
      // Read the message back from the queue: this callback may be running after
      // the user typed further, and those keystrokes re-armed the timer with a new
      // message. Writing what this closure captured would store an older draft.
      const entry = pending.get(repoId);
      pending.delete(repoId);
      writeEntry(repoId, entry?.message ?? message);
      emit();
    }, DRAFT_SAVE_DEBOUNCE_MS),
  });
  emit();
}

/**
 * Write a pending message now, bypassing the debounce. Used when a tab closes, so
 * the in-flight keystrokes of a repository the user is leaving are not lost with
 * the session (closing a tab keeps the draft; only a commit clears it).
 */
export function flushDraft(repoId: string): void {
  const scheduled = pending.get(repoId);
  if (!scheduled) return;
  window.clearTimeout(scheduled.timer);
  pending.delete(repoId);
  writeEntry(repoId, scheduled.message);
  emit();
}

function writeEntry(repoId: string, message: string): void {
  const store = load();
  if (!message) {
    if (!(repoId in store.drafts)) return;
    delete store.drafts[repoId];
  } else {
    store.drafts[repoId] = { message, updatedAt: Date.now() };
  }
  persist();
}

function flushAll(): void {
  for (const [repoId, entry] of [...pending]) {
    window.clearTimeout(entry.timer);
    writeEntry(repoId, entry.message);
  }
  pending.clear();
  emit();
}

/**
 * Subscribe to persistence changes. The tab strip derives its marker partly from
 * disk state, and a flush from a lifecycle hook happens outside any store action,
 * so the marker cannot be driven by store updates alone.
 */
export function subscribeDrafts(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function emit(): void {
  for (const listener of [...listeners]) listener();
}
