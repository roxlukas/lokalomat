// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import { classify, dataUriBlob, sharedQuestion } from './share.svelte';
import { titleOf } from './chats.svelte';

describe('classify', () => {
  it('takes one URL as a link', () => {
    expect(classify(' https://example.com/a?b=1 ')).toEqual({ kind: 'url', url: 'https://example.com/a?b=1' });
  });

  it('takes "title + URL" from a browser as a link', () => {
    expect(classify('Nowy model Gemma – Blog https://blog.example.com/gemma.')).toEqual({ kind: 'url', url: 'https://blog.example.com/gemma' });
  });

  it('keeps a long text or one with two links as text', () => {
    const long = `${'słowo '.repeat(80)}https://example.com`;
    expect(classify(long)?.kind).toBe('text');
    expect(classify('https://a.pl i https://b.pl')?.kind).toBe('text');
    expect(classify('Zwykły tekst bez linku.')).toEqual({ kind: 'text', text: 'Zwykły tekst bez linku.' });
  });

  it('ignores an empty share', () => {
    expect(classify('   ')).toBeNull();
  });
});

describe('sharedQuestion', () => {
  it('reads the page and marks it as data; the chat shows the link', async () => {
    const q = await sharedQuestion({ kind: 'url', url: 'https://e.pl' }, 2000, async (url) => ({
      url,
      content_type: 'text/html',
      body: '<html><title>Strona</title><body><main><p>Treść strony.</p></main></body></html>',
      truncated: false,
    }));
    expect(q.label).toBe('https://e.pl');
    expect(q.text).toContain('Treść strony.');
    expect(q.text).toMatch(/<<<[\s\S]*>>>$/);
    expect(q.images).toEqual([]);
  });

  it('cuts a text to what fits the model', async () => {
    const q = await sharedQuestion({ kind: 'text', text: 'a'.repeat(5000) }, 1000);
    expect(q.text.length).toBeLessThan(1300);
    expect(q.label.length).toBeLessThan(500);
  });

  it('sends an image with the question', async () => {
    const q = await sharedQuestion({ kind: 'image', image: 'data:image/jpeg;base64,AA' }, 1000);
    expect(q.images).toEqual(['data:image/jpeg;base64,AA']);
    expect(q.label).toBe(q.text);
  });
});

describe('titleOf', () => {
  it('names a shared chat by what it shows, not by the prompt', () => {
    expect(titleOf([{ role: 'user', content: 'long prompt with the page', label: 'https://e.pl' }])).toBe('https://e.pl');
  });
});

describe('dataUriBlob', () => {
  it('decodes a base64 data URI without fetch', async () => {
    const blob = dataUriBlob('data:image/png;base64,AAEC');
    expect(blob.type).toBe('image/png');
    expect([...new Uint8Array(await blob.arrayBuffer())]).toEqual([0, 1, 2]);
  });
});
