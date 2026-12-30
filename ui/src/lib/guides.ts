import type { ModelView } from './ipc';

/**
 * Guides on aitransformation.pl (ADR 0076). A link stands only where the guide
 * answers what the user is looking at; no pop-ups, no tracking parameters.
 * The guides are in Polish, so they show in the Polish UI only.
 */
export const GUIDES = {
  gpu: 'https://aitransformation.pl/karta-graficzna-do-ai.html',
  company: 'https://aitransformation.pl/lokalne-ai-w-firmie.html',
  bielik: 'https://aitransformation.pl/bielik-w-firmie.html',
  coding: 'https://aitransformation.pl/lokalny-model-do-kodowania.html',
} as const;

export type GuideId = keyof typeof GUIDES;

/** Links of the "O nas" view. */
export const COMPANY_LINKS = [
  { id: 'deployments', url: 'https://aitransformation.pl' },
  { id: 'hardware', url: 'https://aitransformation.pl/sklep/' },
  { id: 'training', url: 'https://aitransformation.pl/#szkolenia' },
  { id: 'club', url: 'https://agentsclub.pl' },
] as const;

/** Show the guide links? The user can switch them off in Settings. */
export function guidesShown(locale: string, enabled: boolean): boolean {
  return locale === 'pl' && enabled;
}

/** The guide for a model, at most one: a model that does not fit comes first. */
export function guideForModel(model: Pick<ModelView, 'id' | 'modality' | 'variants'>): GuideId | null {
  const fits = model.variants.map((v) => v.fit?.fit).filter(Boolean);
  if (fits.length && fits.every((f) => f === 'wont_run')) return 'gpu';
  if (model.modality !== 'llm') return null;
  if (/bielik/i.test(model.id)) return 'bielik';
  if (/coder|codestral|devstral/i.test(model.id)) return 'coding';
  return null;
}
