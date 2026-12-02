import { beforeEach, describe, expect, it } from 'vitest';
import {
  AUTO_PHONE_PARAMS,
  engineKey,
  isSchema,
  parseTokenIds,
  phoneStyleOf,
  readPhoneParams,
  toWire,
  withPhoneStyle,
  withPhoneValue,
  writePhoneParams,
} from './localParams';

/** In-memory storage: the tests run without a browser. */
const store = new Map<string, string>();
const localStorage = {
  getItem: (k: string) => store.get(k) ?? null,
  setItem: (k: string, v: string) => void store.set(k, v),
  clear: () => store.clear(),
};
(globalThis as { localStorage?: unknown }).localStorage = localStorage;

describe('phone Inspector values (ADR 0047)', () => {
  beforeEach(() => localStorage.clear());

  it('starts on Auto and Basic balanced', () => {
    expect(readPhoneParams()).toEqual(AUTO_PHONE_PARAMS);
    expect(phoneStyleOf(AUTO_PHONE_PARAMS)).toBe('balanced');
  });

  it('keeps saved values and fills newer ones with Auto', () => {
    localStorage.setItem('lokalsi.mobile.local.params', JSON.stringify({ temperature: 0.3 }));
    const p = readPhoneParams();
    expect(p.temperature).toBe(0.3);
    expect(p.backend).toBe('cpu');
    writePhoneParams({ ...p, top_k: 20 });
    expect(readPhoneParams().top_k).toBe(20);
  });

  it('a Basic style sets the temperature and clears hand-set sampling', () => {
    const custom = { ...AUTO_PHONE_PARAMS, top_k: 10, system_prompt: 'x', max_tokens: 500 };
    expect(phoneStyleOf(custom)).toBeNull();
    const precise = withPhoneStyle(custom, 'precise');
    expect(precise.temperature).toBe(0.2);
    expect(precise.top_k).toBeNull();
    expect(precise.system_prompt).toBe('x');
    expect(precise.max_tokens).toBe(500);
    expect(phoneStyleOf(precise)).toBe('precise');
  });

  it('clamps values to what LiteRT-LM accepts', () => {
    expect(withPhoneValue(AUTO_PHONE_PARAMS, 'top_k', 0).top_k).toBe(1);
    expect(withPhoneValue(AUTO_PHONE_PARAMS, 'repetition_penalty', 0.5).repetition_penalty).toBe(1);
    expect(withPhoneValue(AUTO_PHONE_PARAMS, 'top_p', 1.7).top_p).toBe(1);
    expect(withPhoneValue(AUTO_PHONE_PARAMS, 'context_tokens', 99_999, 8192).context_tokens).toBe(8192);
    expect(withPhoneValue(AUTO_PHONE_PARAMS, 'temperature', 0.333).temperature).toBe(0.33);
    expect(withPhoneValue({ ...AUTO_PHONE_PARAMS, seed: 5 }, 'seed', null).seed).toBeNull();
  });

  it('only backend, threads and context need a reload', () => {
    const base = engineKey(AUTO_PHONE_PARAMS);
    expect(engineKey({ ...AUTO_PHONE_PARAMS, temperature: 1 })).toBe(base);
    expect(engineKey({ ...AUTO_PHONE_PARAMS, backend: 'gpu' })).not.toBe(base);
    expect(engineKey({ ...AUTO_PHONE_PARAMS, context_tokens: 2048 })).not.toBe(base);
  });

  it('sends the plugin its own names and drops empty text', () => {
    const w = toWire({
      ...AUTO_PHONE_PARAMS,
      top_k: 20,
      max_tokens: 300,
      suppress_tokens: [],
      json_schema: '  ',
      thinking: 'off',
      thinking_budget: 100,
    });
    expect(w.topK).toBe(20);
    expect(w.maxOutputTokens).toBe(300);
    expect(w.suppressTokens).toBeNull();
    expect(w.jsonSchema).toBeNull();
    expect(w.thinking).toBe('off');
    expect(w.thinkingBudget).toBeNull();
  });

  it('reads token ids and JSON schemas', () => {
    expect(parseTokenIds('12, 345 12;x -1 3.5 7')).toEqual([12, 345, 7]);
    expect(isSchema('{"type":"object"}')).toBe(true);
    expect(isSchema('[1]')).toBe(false);
    expect(isSchema('{')).toBe(false);
  });
});
