import { create } from 'zustand';
import { api, toApiError } from '../api/commands';
import {
  defaultSettings,
  type AppearanceSettings,
  type DiffSettings,
  type PartialDiffSettings,
  type RepositoryOverrides,
  type Settings,
} from '../api/types';
import { selectActiveRepo, useAppStore } from './appStore';
import type { AppLanguage } from '../i18n';
import { detectLanguage, isAvailableLanguage } from '../i18n';
import { languageForMode } from '../i18n/languageMeta';
import { applyUiScale } from '../lib/scale';
import {
  bootstrapAppearanceScope,
  effectiveAppearance,
  isDiffBlockEmpty,
  isOverrideEmpty,
  normalizeOverrideNulls,
  type DiffOverrideKey,
} from '../lib/settingsScope';
import { readSession } from '../lib/session';

/**
 * Settings document (DESIGN.md 2.13.1). `settings.json` is the single source of
 * truth; localStorage holds a cache for the first paint of theme/language.
 *
 * The active repository's effective view (2.13.1 作用域) is resolved through
 * `../lib/settingsScope` -- the one place overrides merge -- and the result is
 * pushed into the app store here, so every surface paints from one authority.
 * The Rust side of the same merge is `Settings::effective` in
 * core/src/settings.rs; the two are deliberately mirrored.
 */
interface SettingsState {
  settings: Settings;
  loaded: boolean;
  loading: boolean;
  saving: boolean;
  error: string | null;
  /**
   * The refusal's `{{context}}`, kept beside `error` rather than folded into it.
   *
   * The engine sends the size pair as context (`read_settings_document` in
   * src-tauri/src/main.rs answers the over-cap refusal with 「2.4 MB > 1 MB」), and the
   * copy that carries it is the one sentence that tells the user whether their file is
   * 1.2 MB or 4 GB — which is exactly the difference between editing it by hand and
   * restoring a backup. A key alone would render the placeholder verbatim, so a
   * surface that prints `error` has to have this too or it prints a lie.
   */
  errorContext: string | null;
  /**
   * The error the user dismissed the document banner for, or `null`.
   *
   * Keyed by the error rather than a boolean so a *new* answer re-asks: a session
   * that dismissed "this file is too large" must not also stay quiet when the file
   * turns out to carry a newer schema, or the dismissal hides a different problem.
   * Session-scoped and never persisted — the document this banner reports as
   * unreadable is not somewhere a dismissal can be written.
   */
  bannerDismissedFor: string | null;
  /**
   * The *write* refusal a debounced save answered, kept apart from `error`.
   *
   * `error`/`errorContext` belong to the document-read refusal: the banner and the
   * write guard read that pair to decide whether the file is unreadable. Folding
   * an autosave failure into it would make the banner accuse the document of being
   * unreadable (and change `loaded`'s meaning); the dialog still needs to show the
   * failure and offer a retry, which is what this pair is for.
   */
  saveError: string | null;
  saveErrorContext: string | null;
  /** Re-send the current document after an autosave failure. */
  retrySave: () => Promise<boolean>;
  /**
   * The settings dialog's 取消: cancel the debounce, restore `baseline` in memory
   * and in the running appearance, and write it back when a debounced save may
   * already have reached disk. Never writes while the startup read failed.
   * Resolves whether the document on disk is the baseline again.
   */
  cancelChanges: (baseline: Settings) => Promise<boolean>;
  load: () => Promise<void>;
  /**
   * Re-read the live document and put it back in force (the banner's 重试).
   *
   * `settings_reload` rather than `load` because the engine has to change too: after
   * a refused startup read it runs on defaults, with the protected-branch list empty
   * — a force push the user's own settings forbid goes through — and a UI-only
   * refresh would leave the banner's promise false. Returns whether the document was
   * recovered, which is also what tells the banner to hide.
   */
  reload: () => Promise<boolean>;
  /** Acknowledge the banner for the error it is showing. */
  dismissBanner: () => void;
  patch: (updater: (current: Settings) => Settings) => void;
  patchAppearance: (patch: Partial<AppearanceSettings>) => void;
  /**
   * Viewer options (2.13.1 Diff); the diff viewer writes through here. When
   * the active repository carries a diff override block the edit lands in the
   * block -- the toolbar must change what the user is actually looking at --
   * and until such a block exists the edit stays global.
   */
  patchDiff: (patch: Partial<DiffSettings>) => void;
  /** The settings key of the active tab (2.13.1: repository path = RepoId). */
  activeRepositoryRoot: () => string | null;
  /** Writes scalar override keys for `repository`; `undefined` removes the key (恢复全局). */
  patchRepositoryOverride: (repository: string, patch: Partial<RepositoryOverrides>) => void;
  /** Writes one field of the repository's diff override block; `undefined` removes the key. */
  patchRepositoryDiffOverride: (repository: string, patch: Partial<PartialDiffSettings>) => void;
  /** Drops every preference override of `repository`, keeping its trust decision (2.13.2). */
  clearRepositoryOverrides: (repository: string) => void;
  /**
   * Re-pushes the active repository's effective appearance (2.13.1 作用域: the
   * per-repository theme/zoom apply while its tab is active). App.tsx calls
   * this when the active tab changes.
   */
  syncAppearanceForScope: (repository: string | null) => void;
  replace: (settings: Settings) => void;
  /**
   * The only writer of the settings document.
   *
   * Refuses while the startup read failed, for the reason `scheduleSave` already
   * applies: the in-memory document is then the built-in defaults plus whatever this
   * session touched, and writing it replaces a file that exists but could not be read —
   * destroying the trust list and the protected-branch list the banner has just told the
   * user are intact. Two callers reach this without meaning to: `trustStore.accept` and
   * `revoke` save a single trust flag after their patch (whose scheduled save *is*
   * guarded), and 「不再提醒」 in the EOL dialog does the same for one checkbox. All three
   * already handle `false`, so the refusal costs them nothing and keeps the banner
   * honest.
   *
   * `replaceUnreadable` is the one way past the guard, and it means "the user chose to
   * put this document in place knowing the file will be overwritten" — the settings
   * dialog's Save after a confirmation. Nothing else should pass it: a side-effect write
   * of one field is never such a choice.
   */
  save: (options?: { replaceUnreadable?: boolean }) => Promise<boolean>;
  resetToDefaults: () => void;
}

let saveTimer: number | null = null;

/**
 * Which *offer* of a document the store is on: bumped by every patch that
 * schedules a write and by 取消. A write answers the offer it was made for;
 * when the epoch has moved on, its late answer must not overwrite the state
 * the newer document owns (its error, or the cleared state after 取消).
 */
let saveEpoch = 0;

/**
 * One writer in flight at a time. `settings_save` is last-write-wins on the
 * engine side, so two debounced/imediate writes must not race: the earlier
 * request's answer could arrive after the later one and put its refusal on
 * a document that has already been saved. The chain keeps the order the user
 * produced, without changing the guards or the return values of `save()`.
 */
let saveChain: Promise<unknown> = Promise.resolve();

type SaveOutcome = { ok: true } | { ok: false; error: unknown };

function writeSettings(settings: Settings): Promise<SaveOutcome> {
  const run = saveChain.then(async (): Promise<SaveOutcome> => {
    try {
      await api.settingsSave(settings);
      return { ok: true };
    } catch (error) {
      return { ok: false, error };
    }
  });
  saveChain = run;
  return run;
}

function languageToApp(language: AppearanceSettings['language']): AppLanguage {
  // `system` and any mode whose catalog half has not shipped resolve through
  // detectLanguage, the same navigator ladder the first run uses — never a
  // silent collapse to English.
  if (language !== 'system') {
    const code = languageForMode(language)?.code;
    if (code && isAvailableLanguage(code)) return code;
  }
  return detectLanguage();
}

/**
 * Pushes appearance into the running UI (4.8 / 4.9) without a restart. Not
 * exported on purpose: only `applyEffectiveAppearance` may call it, so a raw
 * global appearance can no longer reach the UI past the repository scope.
 */
function applyAppearance(appearance: AppearanceSettings): void {
  const store = useAppStore.getState();
  store.setThemeMode(appearance.theme);
  store.setLanguage(languageToApp(appearance.language));
  store.setUiScale(appearance.uiScale);
  store.setDensity(appearance.density);
  // The font size is only pushed into the app store here: App.tsx owns
  // applying it to the CSS variables and the AntD theme, so the two surfaces
  // cannot drift apart by one of them being updated on its own.
  store.setFontSize(appearance.fontSize);
  // High contrast follows the same one-way channel (O6). The engine carries the
  // three-state stance (`ContrastMode`, settings.rs), so this mirror no longer
  // needs the "is it explicit?" guesswork the boolean era required: what the
  // engine says *is* the stance, and appStore.setContrastMode owns writing the
  // ai-git.contrast pre-paint cache from it.
  store.setContrastMode(appearance.contrast);
  applyUiScale(appearance.uiScale);
}

/**
 * The single place deciding what appearance the running UI wears: the settings
 * document resolved for the active repository through `effectiveAppearance`
 * (2.13.1 作用域), then pushed. Every change of look flows through here.
 */
function applyEffectiveAppearance(settings: Settings, repository: string | null): void {
  applyAppearance(effectiveAppearance(settings, repository));
}

function scheduleSave(getState: () => SettingsState): void {
  if (typeof window === 'undefined') return;
  saveEpoch += 1;
  if (saveTimer !== null) window.clearTimeout(saveTimer);
  saveTimer = window.setTimeout(() => {
    saveTimer = null;
    const { loaded, settings } = getState();
    // Never write defaults over a settings file we failed to read.
    if (!loaded) return;
    const epoch = saveEpoch;
    // An autosave failure is shown where the user can act on it instead of being
    // swallowed: `saveError` (not `error`, which is the document-read refusal the
    // banner and the write guard own) and the dialog's 重试 button both read it.
    void writeSettings(settings).then((outcome) => {
      if (epoch !== saveEpoch) return;
      if (outcome.ok) {
        useSettingsStore.setState({ saveError: null, saveErrorContext: null });
      } else {
        const refusal = refusalOf(outcome.error);
        useSettingsStore.setState({ saveError: refusal.error, saveErrorContext: refusal.errorContext });
      }
    });
  }, 600);
}

/**
 * The state name of "an immediate write was refused because the document is
 * unreadable", for the one case where the store has no refusal of its own to show.
 *
 * A leaf of the screen namespace rather than an engine key because nothing in the
 * engine produces it: the engine happily accepts the write — it is the shell's *read*
 * that failed, and this guards the write on this side of that boundary. `save()` only
 * reaches it when `error` is null, which means the read that failed did not leave a key
 * behind (a caller that reset the store, or a failed `reload` on a never-loaded store),
 * so there is no more specific sentence available.
 */
const SETTINGS_NOT_LOADED_KEY = 'settings.notLoaded';

/** The key + interpolation pair an engine refusal carries, in the shape the store keeps. */
function refusalOf(error: unknown): { error: string; errorContext: string | null } {
  const apiError = toApiError(error);
  return { error: apiError.messageKey, errorContext: apiError.context ?? null };
}

export const useSettingsStore = create<SettingsState>((set, get) => ({
  settings: defaultSettings(),
  loaded: false,
  loading: false,
  saving: false,
  error: null,
  errorContext: null,
  bannerDismissedFor: null,
  saveError: null,
  saveErrorContext: null,

  load: async () => {
    set({ loading: true, error: null, errorContext: null });
    try {
      const loaded = await api.settingsLoad();
      // Never adopt a payload the backend did not produce (e.g. a stub shell).
      if (!loaded || typeof loaded !== 'object' || typeof loaded.schemaVersion !== 'number') {
        throw { code: 'settings.invalid', messageKey: 'settings.invalid' };
      }
      // D238: JSON null on an override slot is serde writing an unset Option —
      // absent, not overridden. Normalize once here so every reader merges on the
      // Rust `if let Some` semantics.
      const normalized = normalizeOverrideNulls(loaded);
      set({ settings: normalized, loading: false, loaded: true, saveError: null, saveErrorContext: null });
      // Bootstrap resolves its own scope (2.13.3 × 2.13.1): the restored tab is
      // still a path when this first push happens -- the engine has not opened
      // it, so `activeRepositoryRoot()` is null here. Deriving the scope from
      // the session document makes the first post-load paint land on the
      // effective appearance instead of global-then-override. The gate mirrors
      // App.tsx's restore effect: with 会话恢复 off nothing will open the
      // session tab, so honoring its override would invent a scope.
      applyEffectiveAppearance(
        normalized,
        bootstrapAppearanceScope(
          normalized,
          get().activeRepositoryRoot(),
          loaded.behavior.restoreSession ? readSession().activePath : null,
        ),
      );
    } catch (error) {
      set({ loading: false, ...refusalOf(error) });
    }
  },

  reload: async () => {
    set({ loading: true, error: null, errorContext: null });
    try {
      const recovered = await api.settingsReload();
      // The same payload check `load` performs: this command answers with the
      // document that is now in force, and adopting something the backend did not
      // produce would push it into the engine as policy.
      if (!recovered || typeof recovered !== 'object' || typeof recovered.schemaVersion !== 'number') {
        throw { code: 'settings.invalid', messageKey: 'settings.invalid' };
      }
      // D238: the same null-is-absent normalization `load` performs.
      const normalized = normalizeOverrideNulls(recovered);
      set({ settings: normalized, loading: false, loaded: true, saveError: null, saveErrorContext: null });
      // The scoped appearance push `load` performs. It matters more on this path, not
      // less: the window has been wearing the default look because the document was
      // unreadable, and a retry that fixed the engine while leaving the theme and
      // zoom on defaults would keep half the promise.
      applyEffectiveAppearance(normalized, get().activeRepositoryRoot());
      return true;
    } catch (error) {
      // `loaded` stays false. The document is still unreadable, so the guard in
      // `scheduleSave` must go on refusing to write defaults over it.
      set({ loading: false, ...refusalOf(error) });
      return false;
    }
  },

  dismissBanner: () => {
    const shown = get().error;
    if (shown !== null) set({ bannerDismissedFor: shown });
  },

  patch: (updater) => {
    const next = updater(get().settings);
    set({ settings: next });
    applyEffectiveAppearance(next, get().activeRepositoryRoot());
    scheduleSave(get);
  },

  /**
   * Scope-aware write (2.13.1 作用域): the diff toolbar edits what the user is
   * actually looking at. While the active repository carries a diff override
   * block, the edit lands in the block; without a block the edit is global,
   * because the block -- not a single field -- is the unit a repository
   * deviates its diff rendering with (mirrors `PartialDiffSettings` in
   * core/src/settings.rs).
   */
  patchDiff: (patch) => {
    const root = get().activeRepositoryRoot();
    if (root && get().settings.repositories[root]?.diff !== undefined) {
      get().patchRepositoryDiffOverride(root, patch);
      return;
    }
    get().patch((current) => ({ ...current, diff: { ...current.diff, ...patch } }));
  },

  patchAppearance: (patch) => {
    get().patch((current) => ({ ...current, appearance: { ...current.appearance, ...patch } }));
  },

  activeRepositoryRoot: () => selectActiveRepo(useAppStore.getState())?.root ?? null,

  patchRepositoryOverride: (repository, patch) => {
    get().patch((current) => {
      const existing = current.repositories[repository];
      if (!existing && Object.values(patch).every((value) => value === undefined)) return current;
      const nextRecord: RepositoryOverrides = { ...existing };
      for (const key of Object.keys(patch) as (keyof RepositoryOverrides)[]) {
        const value = patch[key];
        if (value === undefined) {
          delete nextRecord[key];
        } else {
          Object.assign(nextRecord, { [key]: value });
        }
      }
      const { [repository]: _removed, ...rest } = current.repositories;
      // An all-`undefined` patch that started from no record must not save a
      // schedule; an emptied record disappears so the JSON stays honest.
      if (isOverrideEmpty(nextRecord) && nextRecord.trusted === undefined) {
        return { ...current, repositories: rest };
      }
      return { ...current, repositories: { ...rest, [repository]: nextRecord } };
    });
  },

  patchRepositoryDiffOverride: (repository, patch) => {
    get().patch((current) => {
      const existing = current.repositories[repository];
      const block: PartialDiffSettings = { ...existing?.diff };
      for (const key of Object.keys(patch) as DiffOverrideKey[]) {
        const value = patch[key];
        if (value === undefined) {
          delete block[key];
        } else {
          Object.assign(block, { [key]: value });
        }
      }
      const nextRecord: RepositoryOverrides = { ...existing };
      if (isDiffBlockEmpty(block)) {
        // An emptied block is dropped rather than stored all-undefined, so a
        // record only counts as overridden while it can still change something.
        delete nextRecord.diff;
      } else {
        nextRecord.diff = block;
      }
      if (!existing && isOverrideEmpty(nextRecord) && nextRecord.trusted === undefined) {
        // Restore-only patch on a repository with no record: nothing changed,
        // so nothing gets written and nothing gets scheduled for save.
        return current;
      }
      const { [repository]: _removed, ...rest } = current.repositories;
      if (isOverrideEmpty(nextRecord) && nextRecord.trusted === undefined) {
        return { ...current, repositories: rest };
      }
      return { ...current, repositories: { ...rest, [repository]: nextRecord } };
    });
  },

  clearRepositoryOverrides: (repository) => {
    get().patch((current) => {
      const trusted = current.repositories[repository]?.trusted;
      const { [repository]: _removed, ...rest } = current.repositories;
      // Trust is a security decision with its own row (2.13.2); the preference
      // reset keeps it and drops everything else.
      if (trusted === undefined) return { ...current, repositories: rest };
      return { ...current, repositories: { ...rest, [repository]: { trusted } } };
    });
  },

  syncAppearanceForScope: (repository) => {
    applyEffectiveAppearance(get().settings, repository);
  },

  replace: (settings) => {
    set({ settings });
    applyEffectiveAppearance(settings, get().activeRepositoryRoot());
  },

  retrySave: async () => {
    if (!get().loaded) {
      if (get().error === null) set({ error: SETTINGS_NOT_LOADED_KEY });
      return false;
    }
    const epoch = saveEpoch;
    const outcome = await writeSettings(get().settings);
    if (outcome.ok) {
      if (epoch === saveEpoch) set({ saveError: null, saveErrorContext: null, loaded: true });
      return true;
    }
    if (epoch === saveEpoch) {
      const refusal = refusalOf(outcome.error);
      set({ saveError: refusal.error, saveErrorContext: refusal.errorContext });
    }
    return false;
  },

  cancelChanges: async (baseline) => {
    // 取消 is a decision about the document, not just about the form: a debounced
    // write that already fired has put the edited value on disk. Cancel the
    // pending debounce, restore the baseline the dialog opened with, and write
    // that baseline back so the file agrees with what the screen went back to.
    saveEpoch += 1;
    if (saveTimer !== null && typeof window !== 'undefined') {
      window.clearTimeout(saveTimer);
      saveTimer = null;
    }
    set({ settings: baseline, saveError: null, saveErrorContext: null });
    applyEffectiveAppearance(baseline, get().activeRepositoryRoot());
    // The startup read failed: the baseline in the dialog is the defaults, and
    // writing those over a document that could not be read is the one thing the
    // guard exists to prevent. Roll back memory and the look only.
    if (!get().loaded) return false;
    const epoch = saveEpoch;
    const outcome = await writeSettings(baseline);
    if (outcome.ok) {
      if (epoch === saveEpoch) set({ saveError: null, saveErrorContext: null });
      return true;
    }
    if (epoch === saveEpoch) {
      const refusal = refusalOf(outcome.error);
      set({ saveError: refusal.error, saveErrorContext: refusal.errorContext });
    }
    return false;
  },

  save: async (options) => {
    // The guard, not a warning: `loaded === false` means the document on disk is
    // present but unreadable, and what this would write is defaults. `scheduleSave`
    // refuses for the same reason — the difference is that a scheduled write has no
    // user waiting for an answer, while this one does, so it returns false and lets the
    // caller show the refusal instead of swallowing it.
    if (!get().loaded && options?.replaceUnreadable !== true) {
      // The load's own refusal stays on screen. Overwriting it with a invented
      // "cannot write" would hide the one sentence that says *why* nothing can be
      // written, and `set` merges, so leaving `errorContext` out keeps its sizes
      // beside the key they explain.
      if (get().error === null) set({ error: SETTINGS_NOT_LOADED_KEY });
      return false;
    }
    set({ saving: true, error: null, errorContext: null, saveError: null, saveErrorContext: null });
    const outcome = await writeSettings(get().settings);
    if (outcome.ok) {
      set({ saving: false, loaded: true });
      applyEffectiveAppearance(get().settings, get().activeRepositoryRoot());
      return true;
    }
    set({ saving: false, ...refusalOf(outcome.error) });
    return false;
  },

  resetToDefaults: () => {
    const defaults = defaultSettings();
    set({ settings: defaults });
    // Defaults carry no overrides, but the look must still be decided the one
    // scoped way -- this line used to push the raw global defaults.
    applyEffectiveAppearance(defaults, get().activeRepositoryRoot());
  },
}));
