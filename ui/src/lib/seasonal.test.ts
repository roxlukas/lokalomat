import { describe, expect, it } from 'vitest';
import { easterSunday, occasionFor } from './seasonal';
import { FRAME_MS } from './seasonalEdge';

const on = (y: number, m: number, d: number) => occasionFor(new Date(y, m - 1, d, 12));

describe('easterSunday', () => {
  it('matches known dates', () => {
    const iso = (d: Date) => `${d.getFullYear()}-${d.getMonth() + 1}-${d.getDate()}`;
    expect(iso(easterSunday(2024))).toBe('2024-3-31');
    expect(iso(easterSunday(2025))).toBe('2025-4-20');
    expect(iso(easterSunday(2026))).toBe('2026-4-5');
    expect(iso(easterSunday(2027))).toBe('2027-3-28');
    expect(iso(easterSunday(2038))).toBe('2038-4-25');
  });
});

describe('occasionFor', () => {
  it('follows whole months for the seasons', () => {
    expect(on(2026, 12, 1)).toBe('winter');
    expect(on(2027, 2, 28)).toBe('winter');
    expect(on(2027, 3, 1)).toBe('spring');
    expect(on(2027, 5, 31)).toBe('spring');
    expect(on(2027, 6, 1)).toBe('summer');
    expect(on(2027, 8, 31)).toBe('summer');
    expect(on(2027, 9, 1)).toBe('autumn');
    expect(on(2027, 11, 30)).toBe('autumn');
  });

  it('puts holidays before the season', () => {
    expect(on(2026, 12, 19)).toBe('winter');
    expect(on(2026, 12, 20)).toBe('christmas');
    expect(on(2026, 12, 26)).toBe('christmas');
    expect(on(2026, 12, 27)).toBe('winter');
    expect(on(2026, 12, 31)).toBe('newyear');
    expect(on(2027, 1, 1)).toBe('newyear');
    expect(on(2027, 1, 2)).toBe('winter');
    expect(on(2026, 11, 10)).toBe('autumn');
    expect(on(2026, 11, 11)).toBe('independence');
  });

  it('covers Maundy Thursday to Easter Monday', () => {
    expect(on(2027, 3, 24)).toBe('spring');
    expect(on(2027, 3, 25)).toBe('easter');
    expect(on(2027, 3, 29)).toBe('easter');
    expect(on(2027, 3, 30)).toBe('spring');
  });
});

describe('frame rate', () => {
  it('draws at most 10 frames per second', () => {
    expect(FRAME_MS).toBeGreaterThanOrEqual(100);
  });
});
