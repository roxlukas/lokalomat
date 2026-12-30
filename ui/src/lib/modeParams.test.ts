import { describe, expect, it } from 'vitest';
import type { Job } from './ipc';
import { IMAGE_SEED_MAX, canTranslate, cleanSd, imageDefaults, imageFamily, integerOrNull, lastImageSeed, randomSeed, sdSupports, stepOrNull } from './modeParams';

function job(id: number, kind: Job['kind'], seed?: unknown): Job {
  return {
    id,
    kind,
    status: 'done',
    progress: null,
    model_id: null,
    variant_id: null,
    model_name: '',
    engine: '',
    params: seed === undefined ? {} : { seed },
    inputs: {},
    outputs: {},
    text: '',
    error: null,
    created_at: 0,
    started_at: null,
    finished_at: null,
    duration_ms: null,
  };
}

describe('lastImageSeed', () => {
  it('takes the newest image job, ignoring other kinds and missing seeds', () => {
    const list = [job(1, 'image', 11), job(3, 'image', 33), job(4, 'tts', 44), job(2, 'image', 22), job(5, 'image')];
    expect(lastImageSeed(list)).toBe(33);
  });

  it('is null without an image job', () => {
    expect(lastImageSeed([])).toBeNull();
    expect(lastImageSeed([job(1, 'tts', 5)])).toBeNull();
  });
});

describe('randomSeed', () => {
  it('stays within the range', () => {
    for (let i = 0; i < 200; i++) {
      const s = randomSeed(10);
      expect(Number.isInteger(s) && s >= 0 && s <= 10).toBe(true);
    }
    expect(randomSeed()).toBeLessThanOrEqual(IMAGE_SEED_MAX);
  });
});

describe('number fields', () => {
  it('empty or invalid means Auto, the rest is clamped', () => {
    expect(integerOrNull('', 1, 150)).toBeNull();
    expect(integerOrNull('abc', 1, 150)).toBeNull();
    expect(integerOrNull('0', 1, 150)).toBe(1);
    expect(integerOrNull('999', 1, 150)).toBe(150);
    expect(integerOrNull('7.6', 1, 150)).toBe(8);
    expect(stepOrNull('4.3', 0, 30, 0.5)).toBe(4.5);
    expect(stepOrNull('45', 0, 30, 0.5)).toBe(30);
    expect(stepOrNull('', 0, 30, 0.5)).toBeNull();
  });
});

describe('canTranslate', () => {
  it('the turbo model only transcribes', () => {
    expect(canTranslate('whisper-large-v3-turbo')).toBe(false);
    expect(canTranslate('whisper-small')).toBe(true);
    expect(canTranslate(undefined)).toBe(true);
  });
});

describe('stable-diffusion.cpp options (ADR 0052)', () => {
  it('knows the families', () => {
    expect(imageFamily('sdxl-base-1.0')).toBe('sdxl');
    expect(imageFamily('sd-1.5')).toBe('sd');
    expect(imageFamily('sd3.5-medium')).toBe('sd3');
    expect(imageFamily('flux2-klein-4b')).toBe('flux');
    expect(imageFamily('z-image-turbo')).toBe('zimage');
    expect(imageFamily(undefined)).toBe('other');
  });

  it('shows only the options a family uses', () => {
    expect(sdSupports('sdxl').clipSkip).toBe(true);
    expect(sdSupports('sdxl').flowShift).toBe(false);
    expect(sdSupports('sdxl').cacheModes).not.toContain('easycache');
    expect(sdSupports('flux').guidance).toBe(true);
    expect(sdSupports('flux').clipSkip).toBe(false);
    expect(sdSupports('sd3').slg).toBe(true);
  });

  it('drops empty fields', () => {
    expect(cleanSd({})).toBeUndefined();
    expect(cleanSd({ hires: false, sampler: '', circular: undefined })).toBeUndefined();
    expect(cleanSd({ sampler: 'euler', sageAttn: false, offload: false, hires: true })).toEqual({ sampler: 'euler', offload: false, hires: true });
  });

  it('mirrors the model defaults', () => {
    expect(imageDefaults('z-image-turbo')).toEqual({ steps: 8, cfg: 1 });
    expect(imageDefaults('unknown')).toEqual({ steps: 20, cfg: 7 });
  });
});
