import { describe, expect, it } from 'vitest';
import { boardSource } from './serverBoard';

describe('boardSource', () => {
  it('names the program or the phone a model answers', () => {
    expect(boardSource({ status: 'generating', key: 'curl', client: 'program' })).toEqual({
      text: 'server.board.from',
      vars: { key: 'curl' },
    });
    expect(boardSource({ status: 'prompt_processing', key: 'Pixel 8a', client: 'phone' })).toEqual({
      text: 'server.board.fromPhoneNamed',
      vars: { name: 'Pixel 8a' },
    });
  });

  it('says it is a phone also without its name', () => {
    expect(boardSource({ status: 'generating', key: null, client: 'phone' })).toEqual({ text: 'server.board.fromPhone' });
  });

  it('names the chat on this computer', () => {
    expect(boardSource({ status: 'generating', key: null, client: 'desktop' })).toEqual({ text: 'server.board.fromChat' });
  });

  it('is silent when the model does not work for anybody', () => {
    expect(boardSource({ status: 'ready', key: null, client: null })).toBeNull();
    expect(boardSource({ status: 'loading', key: null, client: null })).toBeNull();
  });
});
