import { describe, expect, it } from 'vitest';
import { fitSize, imageFiles, outputType } from './images';

describe('fitSize', () => {
  it('keeps small images', () => {
    expect(fitSize(800, 600)).toEqual({ width: 800, height: 600 });
  });

  it('scales the long edge to 1024', () => {
    expect(fitSize(4000, 3000)).toEqual({ width: 1024, height: 768 });
    expect(fitSize(1080, 2400)).toEqual({ width: 461, height: 1024 });
  });

  it('never gives a zero side', () => {
    expect(fitSize(10000, 1)).toEqual({ width: 1024, height: 1 });
  });
});

describe('imageFiles', () => {
  it('keeps only images', () => {
    const png = new File(['x'], 'a.png', { type: 'image/png' });
    const txt = new File(['x'], 'a.txt', { type: 'text/plain' });
    expect(imageFiles([png, txt])).toEqual([png]);
    expect(imageFiles(null)).toEqual([]);
  });
});

describe('outputType', () => {
  it('keeps PNG, turns the rest into JPEG', () => {
    expect(outputType('image/png')).toBe('image/png');
    expect(outputType('image/webp')).toBe('image/jpeg');
    expect(outputType('image/heic')).toBe('image/jpeg');
  });
});
