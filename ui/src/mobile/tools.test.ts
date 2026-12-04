// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import type { Artifact, Turn } from './api';
import { allArtifacts, findArtifact, focusNote, label, replaceOnce } from '../lib/artifacts/artifacts';
import { chooseTools } from './local';
import { AUTO_PHONE_PARAMS } from './localParams';
import { documentType, pageToMarkdown, runTool, toolSpecs, webChars, type ToolContext, type WebPage } from './tools';

function chat(turns: Turn[] = []) {
  const made: Artifact[] = [];
  const ctx: ToolContext = {
    turns: () => [...turns, { role: 'assistant', content: '', artifacts: made }],
    addArtifact: (a) => made.push(a),
  };
  return { ctx, made };
}

const plan: Artifact = { id: 1, version: 1, title: 'Plan', type: 'md', content: '# Plan\n\n- kawa\n- praca' };

describe('tool specs', () => {
  it('describes each tool as JSON with its name', () => {
    const specs = toolSpecs(['artifact_create', 'artifact_edit', 'web_fetch']).map((s) => JSON.parse(s) as { name: string });
    expect(specs.map((s) => s.name)).toEqual(['artifact_create', 'artifact_edit', 'web_fetch']);
  });

  it('gives the web only with the globe on and no tools with a JSON schema', () => {
    expect(chooseTools(AUTO_PHONE_PARAMS, false)).toEqual(['artifact_create', 'artifact_edit']);
    expect(chooseTools(AUTO_PHONE_PARAMS, true)).toContain('web_fetch');
    expect(chooseTools({ ...AUTO_PHONE_PARAMS, artifacts: false }, true)).toEqual(['web_fetch']);
    expect(chooseTools({ ...AUTO_PHONE_PARAMS, json_schema: '{}' }, true)).toEqual([]);
  });

  it('gives no tools to a shared item: its summary shows in the chat, not as a document', () => {
    expect(chooseTools(AUTO_PHONE_PARAMS, true, true)).toEqual([]);
  });
});

describe('artifact_create', () => {
  it('numbers new documents and checks the arguments', async () => {
    const { ctx, made } = chat([{ role: 'assistant', content: 'x', artifacts: [plan] }]);
    const r = await runTool('artifact_create', JSON.stringify({ title: 'Lista', type: 'markdown', content: 'a' }), ctx);
    expect(r).toMatchObject({ status: 'created', id: 2, version: 1 });
    expect(made[0]).toMatchObject({ id: 2, version: 1, type: 'md' });
    expect(await runTool('artifact_create', JSON.stringify({ title: 'X', type: 'md', content: ' ' }), ctx)).toHaveProperty('error');
    expect(await runTool('artifact_create', 'not json', ctx)).toHaveProperty('error');
  });

  it('makes a new version when the title is the same', async () => {
    const { ctx, made } = chat([{ role: 'assistant', content: 'x', artifacts: [plan] }]);
    expect(await runTool('artifact_create', JSON.stringify({ title: 'plan', type: 'md', content: 'nowy' }), ctx)).toMatchObject({
      status: 'new version',
      id: 1,
      version: 2,
    });
    expect(made[0]?.content).toBe('nowy');
  });
});

describe('documentType', () => {
  it('reads the many ways small models write the type, else looks at the content', () => {
    expect(documentType('markdown', 'x')).toBe('md');
    expect(documentType('Markdown document', 'x')).toBe('md');
    expect(documentType('text/html', 'x')).toBe('html');
    expect(documentType('list', '<!DOCTYPE html><html></html>')).toBe('html');
    expect(documentType(undefined, '<div>a</div>')).toBe('html');
    expect(documentType('list', '# Lista\n\n- a')).toBe('md');
    expect(documentType('', '<pre>is not a page start</pre>')).toBe('md');
  });
});

describe('artifact_edit', () => {
  it('replaces one piece and makes version 2', async () => {
    const { ctx, made } = chat([{ role: 'assistant', content: 'x', artifacts: [plan] }]);
    const r = await runTool('artifact_edit', JSON.stringify({ id: '#1', old_text: '- kawa', new_text: '- herbata' }), ctx);
    expect(r).toMatchObject({ status: 'edited', id: 1, version: 2 });
    expect(made[0]?.content).toBe('# Plan\n\n- herbata\n- praca');
    // The next edit starts from version 2.
    const again = await runTool('artifact_edit', JSON.stringify({ id: 1, old_text: 'praca', new_text: 'sen' }), ctx);
    expect(again).toMatchObject({ version: 3 });
    expect(made[1]?.content).toContain('- herbata\n- sen');
  });

  it('tells the model what went wrong', async () => {
    const { ctx } = chat([{ role: 'assistant', content: 'x', artifacts: [plan] }]);
    expect(await runTool('artifact_edit', JSON.stringify({ id: 1, old_text: 'nie ma', new_text: 'x' }), ctx)).toMatchObject({
      error: expect.stringContaining('not in the document'),
    });
    expect(await runTool('artifact_edit', JSON.stringify({ id: 7, old_text: 'a', new_text: 'b' }), chat().ctx)).toMatchObject({
      error: expect.stringContaining('no documents'),
    });
  });
});

describe('replaceOnce', () => {
  it('matches exactly, then with loose white space, and refuses two matches', () => {
    expect(replaceOnce('a b c', 'b', 'x')).toEqual({ content: 'a x c' });
    expect(replaceOnce('jeden\n  dwa trzy', 'jeden dwa', 'X')).toEqual({ content: 'X trzy' });
    expect(replaceOnce('a a', 'a', 'x')).toHaveProperty('error');
    expect(replaceOnce('cena $5', '$5', '$6')).toEqual({ content: 'cena $6' });
  });
});

describe('documents in the chat', () => {
  const old: Turn = { role: 'assistant', content: 'x', artifacts: [{ title: 'Stary', type: 'html', content: '<p>a</p>' }] };
  const turns: Turn[] = [old, { role: 'assistant', content: 'y', artifacts: [{ ...plan, id: 2 }, { ...plan, id: 2, version: 2, content: 'v2' }] }];

  it('numbers documents from older chats and finds the newest version', () => {
    expect(allArtifacts(turns).map((a) => [a.id, a.version])).toEqual([
      [1, 1],
      [2, 1],
      [2, 2],
    ]);
    expect(findArtifact(turns, 2)?.content).toBe('v2');
    expect(findArtifact(turns, 'stary')?.id).toBe(1);
    expect(label({ ...plan, version: 3 })).toBe('[MD #1 v3: Plan]');
  });

  it('gives the model the text of the document in focus', () => {
    const note = focusNote(turns, null);
    expect(note).toContain('document #2 "Plan"');
    expect(note).toContain('v2');
    expect(focusNote(turns, 1)).toContain('<p>a</p>');
    expect(focusNote([], null)).toBe('');
  });
});

describe('web_fetch', () => {
  const page = (body: string, content_type = 'text/html'): WebPage => ({ url: 'https://e.pl/a/b', content_type, body, truncated: false });

  it('reads the main part of a page as Markdown with absolute links', () => {
    const md = pageToMarkdown(
      '<html><head><title>Strona</title></head><body><nav><a href="/">Menu</a></nav><main><h2>Tytuł</h2><p>Tekst <a href="../c">dalej</a> <a href="#top">góra</a></p><img src="x.png"></main><footer>stopka</footer></body></html>',
      'https://e.pl/a/b',
    );
    expect(md).toBe('# Strona\n\n## Tytuł\n\nTekst [dalej](https://e.pl/c) góra');
  });

  it('keeps the whole page when it is a list of article cards', () => {
    const md = pageToMarkdown('<body><h1>Firma</h1><article><h3>Jeden</h3></article><article><h3>Dwa</h3></article></body>', 'https://e.pl/');
    expect(md).toContain('# Firma');
    expect(md).toContain('### Dwa');
  });

  it('adds https, cuts long pages and passes errors to the model', async () => {
    let asked = '';
    const ctx: ToolContext = {
      turns: () => [],
      addArtifact: () => undefined,
      fetchPage: (url) => {
        asked = url;
        return Promise.resolve(page('x'.repeat(20_000), 'text/plain'));
      },
    };
    const r = await runTool('web_fetch', JSON.stringify({ url: 'e.pl' }), ctx);
    expect(asked).toBe('https://e.pl');
    expect(r).toMatchObject({ truncated: true });
    expect(String(r.content).length).toBeLessThan(8_100);
    const failing: ToolContext = { ...ctx, fetchPage: () => Promise.reject({ code: 'web_blocked', message: 'addresses in the local network are not allowed' }) };
    expect(await runTool('web_fetch', JSON.stringify({ url: 'http://192.168.1.1' }), failing)).toEqual({
      error: 'addresses in the local network are not allowed',
      code: 'web_blocked',
    });
  });
});

describe('webChars', () => {
  it('gives a page about a quarter of the context', () => {
    expect(webChars(null)).toBe(3686);
    expect(webChars(32_768)).toBe(8_000);
    expect(webChars(1024)).toBe(2_000);
  });
});
