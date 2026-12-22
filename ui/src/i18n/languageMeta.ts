/**
 * The single locale table: every supported UI language in ONE row (code, endonym,
 * Rust `LanguageMode` wire value, antd locale module). i18n wiring (index.ts,
 * resources.ts), the settings Select, the title-bar rotate and the language menu
 * all read this table, so adding a locale is one row plus its copy files —
 * never a second hand-maintained list that can drift (DESIGN.md 4.9).
 *
 * `mode` must match the serde snake_case spelling in core/src/settings.rs
 * (`LanguageMode`); check-bindings pins the TS union, this table pins the values
 * the UI actually sends.
 */
import type { Locale } from 'antd/es/locale';
import antd_deDE from 'antd/es/locale/de_DE.js';
import antd_enUS from 'antd/es/locale/en_US.js';
import antd_esES from 'antd/es/locale/es_ES.js';
import antd_frFR from 'antd/es/locale/fr_FR.js';
import antd_jaJP from 'antd/es/locale/ja_JP.js';
import antd_koKR from 'antd/es/locale/ko_KR.js';
import antd_ruRU from 'antd/es/locale/ru_RU.js';
import antd_zhCN from 'antd/es/locale/zh_CN.js';
import antd_zhTW from 'antd/es/locale/zh_TW.js';
import type { LanguageMode } from '../api/types';

export interface LanguageMeta {
  /** BCP-47 code used as the i18next language and `document.documentElement.lang`. */
  code: string;
  /** The language's own name, shown un-translated — the user's anchor when the UI text is unreadable. */
  endonym: string;
  /** The Rust `LanguageMode` wire value this locale serialises to. */
  mode: LanguageMode;
  /** antd component locale for ConfigProvider (Modal/Pagination built-in copy). */
  antd: Locale;
}

/** Declaration order IS the settings dropdown order and the title-bar rotate order. */
export const LANGUAGES: readonly LanguageMeta[] = [
  { code: 'en-US', endonym: 'English', mode: 'en_us', antd: antd_enUS },
  { code: 'zh-CN', endonym: '简体中文', mode: 'zh_cn', antd: antd_zhCN },
  { code: 'zh-TW', endonym: '繁體中文', mode: 'zh_tw', antd: antd_zhTW },
  { code: 'ja-JP', endonym: '日本語', mode: 'ja_jp', antd: antd_jaJP },
  { code: 'ko-KR', endonym: '한국어', mode: 'ko_kr', antd: antd_koKR },
  { code: 'de-DE', endonym: 'Deutsch', mode: 'de_de', antd: antd_deDE },
  { code: 'fr-FR', endonym: 'Français', mode: 'fr_fr', antd: antd_frFR },
  { code: 'es-ES', endonym: 'Español', mode: 'es_es', antd: antd_esES },
  { code: 'ru-RU', endonym: 'Русский', mode: 'ru_ru', antd: antd_ruRU },
] as const;

export const LANGUAGE_CODES = LANGUAGES.map((entry) => entry.code) as [string, ...string[]];

const byCode = new Map(LANGUAGES.map((entry) => [entry.code, entry]));
const byMode = new Map<LanguageMode, LanguageMeta>(LANGUAGES.map((entry) => [entry.mode, entry]));

export function languageMeta(code: string): LanguageMeta | undefined {
  return byCode.get(code);
}

export function languageForMode(mode: LanguageMode): LanguageMeta | undefined {
  return byMode.get(mode);
}

/**
 * Navigator language -> best supported code. Exact lower-case match first
 * (navigator zh-CN vs zh-TW must NOT collapse), then primary-subtag match
 * (`ja` -> ja-JP, `de-AT` -> de-DE), else English. A `zh`-only navigator gets
 * zh-CN, matching the app's historical Simplified default.
 */
export function matchNavigatorLanguage(navLanguage: string): string {
  const lower = navLanguage.toLowerCase();
  const exact = LANGUAGES.find((entry) => entry.code.toLowerCase() === lower);
  if (exact) return exact.code;
  const primary = lower.split(/[-_]/)[0];
  const primaryOnly = LANGUAGES.find((entry) => entry.code.toLowerCase().split('-')[0] === primary);
  if (primaryOnly && primary !== 'zh') return primaryOnly.code;
  if (primary === 'zh') {
    // zh-TW/HK/MO prefer Traditional; plain zh (or zh-CN/SG) stays Simplified.
    return /-(tw|hk|mo)/.test(lower) ? 'zh-TW' : 'zh-CN';
  }
  return 'en-US';
}
