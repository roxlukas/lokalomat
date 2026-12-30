// Sonda's own texts (ADR 0056) with the app UI's lookup helpers.
import pl from '../../locales/pl.json';
import en from '../../locales/en.json';
import { interpolate, lookup, type Dictionary, type Params } from '@ui/lib/i18n/translate';

export type Locale = 'pl' | 'en';

const dictionaries: Record<Locale, Dictionary> = { pl, en };
let current: Locale = 'pl';

/** Polish for Polish systems, English for everything else. */
export function systemLocale(language: string): Locale {
  return language.toLowerCase().startsWith('pl') ? 'pl' : 'en';
}

export function setLocale(locale: Locale): void {
  current = locale;
  if (typeof document !== 'undefined') document.documentElement.lang = locale;
}

export function getLocale(): Locale {
  return current;
}

/** Translates `key`, falling back to Polish, then to the key itself. */
export function t(key: string, params?: Params): string {
  const text = lookup(dictionaries[current], key) ?? lookup(dictionaries.pl, key);
  return text === undefined ? key : interpolate(text, params);
}
