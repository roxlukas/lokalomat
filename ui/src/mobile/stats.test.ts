import { describe, expect, it } from 'vitest';
import { decimal, viewStats } from './stats';

describe('viewStats', () => {
  it('uses the runtime numbers when there are some', () => {
    const v = viewStats({
      chunks: 160,
      firstMs: 1300,
      totalMs: 14_800,
      peakPssMb: 3287,
      memory: { totalMb: 7644, availMb: 2000 },
      backend: 'gpu',
      bench: { prefillTokens: 13, decodeTokens: 166, prefillTps: 35, decodeTps: 12.2, ttftS: 1.211, maxTokens: 4000, contextTokens: 179 },
    });
    expect(v.decodeTps).toBe(12.2);
    expect(v.prefillTps).toBe(35);
    expect(v.firstS).toBe(1.211);
    expect(v.totalS).toBe(14.8);
    expect([v.inTokens, v.outTokens, v.contextUsed, v.contextMax]).toEqual([13, 166, 179, 4000]);
    expect(v.memoryPct).toBe(43);
    expect(v.memoryGb).toBeCloseTo(3.21, 2);
    expect(v.backend).toBe('gpu');
  });

  it('estimates from the stream without them', () => {
    const v = viewStats({ chunks: 101, firstMs: 1000, totalMs: 11_000, peakPssMb: 0 }, 4096);
    expect(v.decodeTps).toBe(10);
    expect(v.prefillTps).toBeNull();
    expect(v.firstS).toBe(1);
    expect(v.inTokens).toBeNull();
    expect(v.outTokens).toBe(101);
    expect(v.contextUsed).toBeNull();
    expect(v.contextMax).toBe(4096);
    expect(v.memoryGb).toBeNull();
    expect(v.backend).toBeNull();
  });
});

describe('decimal', () => {
  it('follows the locale', () => {
    expect(decimal(12.25, 'pl')).toBe('12,3');
    expect(decimal(12.25, 'en')).toBe('12.3');
    expect(decimal(35, 'pl')).toBe('35');
  });
});
