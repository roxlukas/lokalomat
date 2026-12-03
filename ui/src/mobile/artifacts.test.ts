// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import type { Artifact } from './api';
import { fileName, htmlToMarkdown, marker, parseArtifact, plainText, plainTurns, segments, toHtml, toMarkdown } from './artifacts';

const md: Artifact = { title: 'Plan dnia', type: 'md', content: '# Plan\n\n- kawa\n- praca' };
const html: Artifact = { title: 'Strona', type: 'html', content: '<html><head><title>Strona</title></head><body><h1>Hej</h1><p>Tekst <b>gruby</b></p></body></html>' };

describe('artifact markers', () => {
  it('cuts an answer into text and chips', () => {
    const content = `Oto plan.${marker(0)}Gotowe.`;
    expect(segments(content, [md])).toEqual([
      { kind: 'text', text: 'Oto plan.\n\n' },
      { kind: 'artifact', index: 0, artifact: md },
      { kind: 'text', text: '\n\nGotowe.' },
    ]);
  });

  it('drops a marker without its artifact', () => {
    expect(segments(`a${marker(3)}b`, [md]).map((s) => s.kind)).toEqual(['text', 'text']);
  });

  it('gives the model plain text with the titles', () => {
    expect(plainText(`Oto plan.${marker(0)}Gotowe.`, [md])).toBe('Oto plan.\n\n[MD: Plan dnia]\n\nGotowe.');
    expect(plainTurns([{ role: 'assistant', content: `x${marker(0)}`, artifacts: [html] }])).toEqual([
      { role: 'assistant', content: 'x\n\n[HTML: Strona]' },
    ]);
  });
});

describe('parseArtifact', () => {
  it('accepts html and md only', () => {
    expect(parseArtifact({ title: ' T ', type: 'md', content: 'x' })).toEqual({ title: 'T', type: 'md', content: 'x' });
    expect(parseArtifact({ title: 'T', type: 'pdf', content: 'x' })).toBeNull();
    expect(parseArtifact({ title: 1, type: 'md', content: 'x' })).toBeNull();
    expect(parseArtifact(null)).toBeNull();
  });
});

describe('conversions', () => {
  it('renders Markdown into a sanitised page', () => {
    const page = toHtml({ ...md, content: '# Hi\n\n<script>alert(1)</script>' });
    expect(page).toContain('<h1');
    expect(page).not.toContain('<script>');
    expect(page).toContain('<title>Plan dnia</title>');
  });

  it('keeps an HTML artifact as it is', () => {
    expect(toHtml(html)).toBe(html.content);
    expect(toMarkdown(md)).toBe(md.content);
  });

  it('converts HTML to Markdown', () => {
    expect(htmlToMarkdown(html.content)).toBe('# Hej\n\nTekst **gruby**\n');
    expect(
      htmlToMarkdown(
        '<ul><li>a<ul><li>b</li></ul></li></ul><ol><li>x</li></ol><pre><code class="language-js">let a;\n</code></pre><a href="https://e.pl">link</a>',
      ),
    ).toBe('- a\n  - b\n\n1. x\n\n```js\nlet a;\n```\n\n[link](https://e.pl)\n');
    expect(htmlToMarkdown('<table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>')).toBe(
      '| A | B |\n| --- | --- |\n| 1 | 2 |\n',
    );
    expect(htmlToMarkdown('<p>x</p><script>bad()</script><style>p{}</style>')).toBe('x\n');
  });

  it('names files in plain letters', () => {
    expect(fileName({ ...md, title: 'Żółta łódź: plan!' }, 'pdf')).toBe('Zolta-lodz-plan.pdf');
    expect(fileName({ ...md, title: '???' }, 'md')).toBe('dokument.md');
  });
});
