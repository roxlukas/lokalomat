import { describe, expect, it } from 'vitest';
import pl from '../../locales/pl.json';
import en from '../../locales/en.json';
import { flattenKeys, lookup } from '@ui/lib/i18n/translate';
import { setLocale, systemLocale, t } from './i18n';
import { SAMPLE_REPORT } from './mock';
import { missingModes, reportText, runsHere, speedText, verdictTone, type Report } from './report';

describe('locales', () => {
  it('pl and en define exactly the same keys', () => {
    expect(flattenKeys(en)).toEqual(flattenKeys(pl));
  });

  it('texts stay short', () => {
    for (const dict of [pl, en]) {
      for (const key of flattenKeys(dict)) {
        const text = lookup(dict, key)!;
        expect(text.trim(), key).toBeTruthy();
        expect(text.length, key).toBeLessThanOrEqual(90);
      }
    }
  });

  it('placeholders match between languages', () => {
    const names = (s: string | undefined) => [...(s ?? '').matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
    for (const key of flattenKeys(pl)) {
      expect(names(lookup(en, key)), key).toEqual(names(lookup(pl, key)));
    }
  });

  it('every verdict, mode, reason and overall the core sends has a text', () => {
    const codes = {
      verdict: ['runs', 'slow', 'wont_run'],
      overall: ['runs_well', 'runs', 'wont_run', 'unsupported'],
      mode: ['chat', 'agents', 'images', 'transcription', 'speech', 'music'],
      reason: ['on_gpu', 'partly_on_gpu', 'on_cpu', 'not_enough_memory', 'gpu_memory_too_small', 'needs_gpu', 'weak_gpu', 'no_avx2', 'slow_cpu', 'unsupported'],
      warning: ['low_disk', 'gpu_busy', 'estimated'],
      unit: ['tokens_per_second', 'realtime', 'seconds_per_image'],
    };
    for (const [group, list] of Object.entries(codes)) {
      for (const code of list) expect(lookup(pl, `${group}.${code}`), `${group}.${code}`).toBeTruthy();
    }
  });

  it('picks Polish only for Polish systems', () => {
    expect(systemLocale('pl-PL')).toBe('pl');
    expect(systemLocale('en-US')).toBe('en');
    expect(systemLocale('de')).toBe('en');
  });
});

describe('report', () => {
  it('shows the download button only when chat runs', () => {
    expect(runsHere('runs_well')).toBe(true);
    expect(runsHere('runs')).toBe(true);
    expect(runsHere('wont_run')).toBe(false);
    expect(runsHere('unsupported')).toBe(false);
  });

  it('lists the modes that do not run', () => {
    expect(missingModes(SAMPLE_REPORT)).toEqual(['images', 'music']);
  });

  it('colours verdicts', () => {
    expect(verdictTone('runs')).toBe('ok');
    expect(verdictTone('slow')).toBe('warn');
    expect(verdictTone('wont_run')).toBe('error');
  });

  it('formats speeds', () => {
    setLocale('pl');
    expect(speedText({ speed: 'fast', value: 84.12, unit: 'tokens_per_second', device: 'gpu' }, t)).toBe('84.1 tok/s');
    expect(speedText(undefined, t)).toBeNull();
  });

  it('copies a plain-text report without personal data', () => {
    setLocale('pl');
    const text = reportText(SAMPLE_REPORT, t, '0.2.13');
    expect(text).toContain('Lokalomat Sonda 0.2.13');
    expect(text).toContain('Lubito pójdzie na tym komputerze.');
    expect(text).toContain('Nie pójdzie: Obrazy, Piosenki.');
    expect(text).toContain('Czat: pójdzie – Na procesorze. [Qwen3.5 4B Q4_K_M, 9.80 tok/s]');
    expect(text).toContain('AMD Ryzen 5 7430U');
    expect(text).not.toMatch(/[A-Z]:\\/);
  });

  it('writes warnings and the "too weak" line', () => {
    setLocale('en');
    const r: Report = {
      ...structuredClone(SAMPLE_REPORT),
      overall: 'wont_run',
      warnings: [{ kind: 'low_disk', free_gb: 7 }, { kind: 'estimated' }],
    };
    const text = reportText(r, t, '1.0');
    expect(text).toContain("This computer is too weak for Lubito.");
    expect(text).not.toContain("Won't run:");
    expect(text).toContain('! Only 7 GB left on the disk; models need more.');
    setLocale('pl');
  });
});
