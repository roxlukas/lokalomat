import { describe, expect, it } from 'vitest';
import { COMPANY_LINKS, GUIDES, guideForModel, guidesShown } from './guides';
import type { Fit, ModelView } from './ipc';

function model(id: string, fits: Fit[], modality = 'llm') {
  return { id, modality, variants: fits.map((fit) => ({ fit: { fit } })) } as unknown as ModelView;
}

describe('guides', () => {
  it('offers the graphics card guide only when no version of the model runs', () => {
    expect(guideForModel(model('big', ['wont_run', 'wont_run']))).toBe('gpu');
    expect(guideForModel(model('big', ['wont_run', 'offload']))).toBeNull();
    expect(guideForModel(model('unknown', []))).toBeNull();
  });

  it('knows Bielik and the coding models', () => {
    expect(guideForModel(model('bielik-11b-v3.2', ['fits']))).toBe('bielik');
    expect(guideForModel(model('qwen3-coder-30b-a3b', ['tight']))).toBe('coding');
    expect(guideForModel(model('qwen3.5-4b', ['fits']))).toBeNull();
  });

  it('gives one guide: a Bielik that does not fit gets the graphics card one', () => {
    expect(guideForModel(model('bielik-11b-v3.2', ['wont_run']))).toBe('gpu');
  });

  it('shows in Polish only, and never when switched off', () => {
    expect(guidesShown('pl', true)).toBe(true);
    expect(guidesShown('pl', false)).toBe(false);
    expect(guidesShown('en', true)).toBe(false);
  });

  it('links carry no tracking parameters', () => {
    for (const url of [...Object.values(GUIDES), ...COMPANY_LINKS.map((l) => l.url)]) {
      expect(url).toMatch(/^https:\/\/(aitransformation|agentsclub)\.pl/);
      expect(url).not.toContain('?');
    }
  });
});
