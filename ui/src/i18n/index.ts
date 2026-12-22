import i18n from 'i18next';
import { initReactI18next } from 'react-i18next';
import { resources, type AppLanguage } from './resources';
import { engineMessages } from './engineMessages';
import { matchNavigatorLanguage } from './languageMeta';
export type { AppLanguage } from './resources';
import { readString, writeString } from '../lib/storage';

const LANGUAGE_KEY = 'ai-git.language';

/** Deep-merge engine error copy under the screen copy; screen copy wins. */
function withEngineMessages(base: Record<string, unknown>, engine: Record<string, unknown>): Record<string, unknown> {
  const merged: Record<string, unknown> = { ...base };
  for (const [key, value] of Object.entries(engine)) {
    const existing = merged[key];
    merged[key] =
      existing && typeof existing === 'object' && !Array.isArray(existing) && typeof value === 'object' && value !== null
        ? withEngineMessages(existing as Record<string, unknown>, value as Record<string, unknown>)
        : existing ?? value;
  }
  return merged;
}

/**
 * The locales actually shipped, straight from the catalog. Everything below
 * (detect, supportedLngs, rotate) keys off this list, so growing the catalog in
 * resources.ts is the only edit — no second language list to keep in step.
 */
export const availableLanguages = Object.keys(resources) as AppLanguage[];

/** Runtime guard for codes coming from settings/engine/palette casts. */
export function isAvailableLanguage(code: string): code is AppLanguage {
  return availableLanguages.includes(code as AppLanguage);
}

export function detectLanguage(): AppLanguage {
  const stored = readString(LANGUAGE_KEY, '');
  if (availableLanguages.includes(stored as AppLanguage)) return stored as AppLanguage;
  const nav = typeof navigator !== 'undefined' ? navigator.language : 'en-US';
  const match = matchNavigatorLanguage(nav);
  // A table row whose catalog half has not shipped yet must not strand the user
  // on a language with no copy; fall back to English like the table's own rule.
  return availableLanguages.includes(match as AppLanguage) ? (match as AppLanguage) : 'en-US';
}

export const initialLanguage = detectLanguage();

const mergedResources = Object.fromEntries(
  availableLanguages.map((code) => [
    code,
    {
      translation: withEngineMessages(
        resources[code].translation as unknown as Record<string, unknown>,
        (engineMessages as Record<string, unknown>)[code] as Record<string, unknown> ?? {},
      ),
    },
  ]),
);

void i18n.use(initReactI18next).init({
  resources: mergedResources,
  lng: initialLanguage,
  fallbackLng: 'en-US',
  supportedLngs: availableLanguages,
  interpolation: { escapeValue: false },
  returnNull: false,
});

export function changeLanguage(language: AppLanguage): void {
  writeString(LANGUAGE_KEY, language);
  void i18n.changeLanguage(language);
  if (typeof document !== 'undefined') document.documentElement.lang = language;
}

/** The title-bar toggle cycles the shipped catalog in resources.ts order. */
export function nextLanguage(current: AppLanguage): AppLanguage {
  const index = availableLanguages.indexOf(current);
  return availableLanguages[(index + 1) % availableLanguages.length];
}

export { i18n };