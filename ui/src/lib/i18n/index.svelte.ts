import pl from '../../../locales/pl.json';
import en from '../../../locales/en.json';
import { interpolate, lookup, type Dictionary, type Params } from './translate';

export const LOCALES = ['pl', 'en'] as const;
export type Locale = (typeof LOCALES)[number];

const dictionaries: Record<Locale, Dictionary> = { pl, en };

let current = $state<Locale>('pl');

export function getLocale(): Locale {
  return current;
}

export function setLocale(locale: Locale): void {
  current = locale;
  if (typeof document !== 'undefined') document.documentElement.lang = locale;
}

/** Translates `key` in the current locale, falling back to Polish, then to the key itself. */
/** Is there a text for this key (in the current language or Polish)? */
export function hasText(key: string): boolean {
  return (lookup(dictionaries[current], key) ?? lookup(dictionaries.pl, key)) !== undefined;
}

export function t(key: string, params?: Params): string {
  const text = lookup(dictionaries[current], key) ?? lookup(dictionaries.pl, key);
  if (text === undefined) {
    if (import.meta.env.DEV) console.warn(`[i18n] missing key: ${key}`);
    return key;
  }
  return interpolate(text, params);
}
