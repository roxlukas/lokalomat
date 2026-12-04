import { describe, expect, it } from 'vitest';
import type { Turn } from './api';
import { imagesToSend, usedImages, withImages, withoutImages } from './images';

const user = (content: string, images?: string[]): Turn => ({ role: 'user', content, images });
const answer = (content: string): Turn => ({ role: 'assistant', content });

describe('imagesToSend', () => {
  it('sends the newest images first, up to the limit', () => {
    const turns = [user('a', ['1', '2']), answer('x'), user('b', ['3']), answer('y'), user('c', ['4', '5'])];
    expect([...imagesToSend(turns, 3)]).toEqual([
      [4, ['4', '5']],
      [2, ['3']],
    ]);
    expect(imagesToSend(turns, 4).get(0)).toEqual(['2']);
  });

  it('ignores turns without images', () => {
    expect(imagesToSend([user('a'), answer('b')]).size).toBe(0);
  });
});

describe('usedImages', () => {
  it('lists stored files, not inline images', () => {
    const chats = [{ messages: [user('a', ['f1.png', 'data:image/png;base64,AA'])] }, { messages: [user('b', ['f1.png', 'f2.jpg'])] }];
    expect(usedImages(chats).sort()).toEqual(['f1.png', 'f2.jpg']);
  });
});

describe('withImages', () => {
  it('puts the images on the right wire turn after a system note', async () => {
    const turns = [user('a', ['data:image/png;base64,AA']), answer('b')];
    const wire = await withImages(
      [{ role: 'system', content: 'note' }, { role: 'user', content: 'a' }, { role: 'assistant', content: 'b' }],
      turns,
      1,
    );
    expect(wire[1]).toEqual({ role: 'user', content: 'a', images: ['data:image/png;base64,AA'] });
    expect(wire[0]!.images).toBeUndefined();
  });
});

describe('withoutImages', () => {
  it('drops the images and keeps the text', () => {
    expect(withoutImages([user('a', ['f.png']), answer('b')])).toEqual([{ role: 'user', content: 'a' }, answer('b')]);
  });
});
