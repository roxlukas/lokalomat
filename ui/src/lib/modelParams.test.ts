import { describe, expect, it } from 'vitest';
import { AUTO_MODEL_PARAMS, type ModelParams } from './ipc';
import {
  fromPreset,
  GPU_LAYERS_ALL,
  gpuFromSlider,
  gpuSliderValue,
  isAuto,
  parseCount,
  parseSchema,
  sameValues,
  styleOf,
  withStop,
  withStyle,
  withValue,
} from './modelParams';

describe('response style', () => {
  it('maps Basic styles to a temperature and back', () => {
    expect(withStyle(AUTO_MODEL_PARAMS, 'precise')).toEqual({ ...AUTO_MODEL_PARAMS, temperature: 0.2 });
    expect(withStyle({ ...AUTO_MODEL_PARAMS, top_k: 40 }, 'balanced')).toEqual(AUTO_MODEL_PARAMS);
    expect(styleOf(withStyle(AUTO_MODEL_PARAMS, 'creative'))).toBe('creative');
    expect(styleOf(AUTO_MODEL_PARAMS)).toBe('balanced');
  });

  it('is unknown for values set by hand in Expert', () => {
    expect(styleOf({ ...AUTO_MODEL_PARAMS, temperature: 0.6 })).toBeNull();
    expect(styleOf({ ...AUTO_MODEL_PARAMS, temperature: 0.2, top_p: 0.9 })).toBeNull();
  });
});

describe('withValue', () => {
  it('clamps, rounds and clears', () => {
    expect(withValue(AUTO_MODEL_PARAMS, 'temperature', 3)).toMatchObject({ temperature: 2 });
    expect(withValue(AUTO_MODEL_PARAMS, 'top_p', 0.9000001)).toMatchObject({ top_p: 0.9 });
    expect(withValue(AUTO_MODEL_PARAMS, 'top_k', 40.4)).toMatchObject({ top_k: 40 });
    expect(withValue({ ...AUTO_MODEL_PARAMS, top_k: 40 }, 'top_k', null)).toEqual(AUTO_MODEL_PARAMS);
    expect(isAuto(withValue(AUTO_MODEL_PARAMS, 'temperature', Number.NaN))).toBe(true);
  });
});

describe('ADR 0044 values', () => {
  it('keeps the draft range ordered', () => {
    const p = withValue({ ...AUTO_MODEL_PARAMS, draft_max: 4 }, 'draft_min', 8);
    expect([p.draft_min, p.draft_max]).toEqual([8, 8]);
    const q = withValue({ ...AUTO_MODEL_PARAMS, draft_min: 10 }, 'draft_max', 6);
    expect([q.draft_min, q.draft_max]).toEqual([6, 6]);
    expect(withValue(AUTO_MODEL_PARAMS, 'presence_penalty', -5).presence_penalty).toBe(-2);
  });

  it('a Basic style clears hand-set sampling but keeps the rest', () => {
    const set = { ...AUTO_MODEL_PARAMS, min_p: 0.1, system_prompt: 'Krótko.', stop: ['###'] };
    expect(styleOf(set)).toBeNull();
    const styled = withStyle(set, 'precise');
    expect(styled.min_p).toBeNull();
    expect(styled.system_prompt).toBe('Krótko.');
    expect(styled.stop).toEqual(['###']);
  });

  it('compares values without the preset and applies presets', () => {
    const preset = { id: 3, name: 'Kod', params: { ...AUTO_MODEL_PARAMS, temperature: 0.2 } };
    const applied = fromPreset(preset);
    expect(applied.preset_id).toBe(3);
    expect(sameValues(applied, preset.params)).toBe(true);
    expect(sameValues({ ...applied, top_k: 20 }, preset.params)).toBe(false);
    expect(isAuto({ ...AUTO_MODEL_PARAMS, preset_id: 3 })).toBe(false);
    // Older stored presets lack the newer fields.
    expect(sameValues({ ...AUTO_MODEL_PARAMS }, { temperature: null } as unknown as ModelParams)).toBe(true);
  });

  it('adds stop strings once', () => {
    let p = withStop(AUTO_MODEL_PARAMS, '###');
    p = withStop(p, '###');
    p = withStop(p, '   ');
    expect(p.stop).toEqual(['###']);
  });

  it('parses a JSON schema object', () => {
    expect(parseSchema('  ')).toBeNull();
    expect(parseSchema('{"type":"object"}')).toEqual({ type: 'object' });
    expect(() => parseSchema('[1]')).toThrow();
    expect(() => parseSchema('{oops')).toThrow();
  });

  it('parses counts within limits', () => {
    expect(parseCount('512.4', 1, 1000)).toBe(512);
    expect(parseCount('0', 1, 1000)).toBe(1);
    expect(parseCount('', 1, 1000)).toBeNull();
    expect(parseCount('abc', 1, 1000)).toBeNull();
  });
});

describe('GPU layers', () => {
  it('a Basic style keeps the GPU setting', () => {
    expect(withStyle({ ...AUTO_MODEL_PARAMS, gpu_layers: 0 }, 'creative').gpu_layers).toBe(0);
    expect(styleOf({ ...AUTO_MODEL_PARAMS, gpu_layers: 10 })).toBe('balanced');
    expect(isAuto({ ...AUTO_MODEL_PARAMS, gpu_layers: 0 })).toBe(false);
  });

  it('maps the slider top to all layers', () => {
    expect(gpuFromSlider(36, 36)).toBe(GPU_LAYERS_ALL);
    expect(gpuFromSlider(12.4, 36)).toBe(12);
    expect(gpuFromSlider(0, 36)).toBe(0);
    expect(gpuSliderValue(GPU_LAYERS_ALL, 36)).toBe(36);
    expect(gpuSliderValue(null, 36)).toBe(36);
    expect(gpuSliderValue(8, 36)).toBe(8);
  });
});
