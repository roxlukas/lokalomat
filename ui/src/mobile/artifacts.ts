/**
 * Artifacts (ADR 0049): documents the model on the phone makes with the tool
 * `artifact_create(title, type, content)`. The answer's text keeps a marker where
 * each one was made; the page shows a chip there that opens the document on the
 * full screen. Artifacts stay with the chat on the phone only.
 */
import { renderMarkdown } from '../lib/markdown';
import type { Artifact, Turn } from './api';

/** The only tool the model on the phone has. */
export const ARTIFACT_TOOL = 'artifact_create';

export type ArtifactFormat = 'html' | 'md' | 'pdf';

const MARKER = /⟦artifact:(\d+)⟧/g;

/** Text put into the answer where artifact number `index` was made. */
export function marker(index: number): string {
  return `\n\n⟦artifact:${index}⟧\n\n`;
}

export type Segment = { kind: 'text'; text: string } | { kind: 'artifact'; index: number; artifact: Artifact };

/** The answer cut into text and artifact chips; a marker without its artifact stays out. */
export function segments(content: string, artifacts: Artifact[] = []): Segment[] {
  const out: Segment[] = [];
  let last = 0;
  for (const m of content.matchAll(MARKER)) {
    const before = content.slice(last, m.index);
    if (before.trim()) out.push({ kind: 'text', text: before });
    const index = Number(m[1]);
    const artifact = artifacts[index];
    if (artifact) out.push({ kind: 'artifact', index, artifact });
    last = m.index + m[0].length;
  }
  const rest = content.slice(last);
  if (rest.trim()) out.push({ kind: 'text', text: rest });
  return out;
}

/** The answer as plain text: each marker becomes a short note with the artifact's title. */
export function plainText(content: string, artifacts: Artifact[] = []): string {
  return content
    .replace(MARKER, (_, i: string) => {
      const a = artifacts[Number(i)];
      return a ? `[${a.type.toUpperCase()}: ${a.title}]` : '';
    })
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

/** Turns as the model (or the computer) gets them: plain text, no artifact data. */
export function plainTurns(messages: Turn[]): Turn[] {
  return messages.map((m) => ({ role: m.role, content: m.artifacts?.length ? plainText(m.content, m.artifacts) : m.content.replace(MARKER, '') }));
}

/** The `artifact` event of the plugin, checked: anything else is dropped. */
export function parseArtifact(value: unknown): Artifact | null {
  if (!value || typeof value !== 'object') return null;
  const v = value as Record<string, unknown>;
  if (typeof v.title !== 'string' || typeof v.content !== 'string') return null;
  if (v.type !== 'html' && v.type !== 'md') return null;
  return { title: v.title.trim() || 'Dokument', type: v.type, content: v.content };
}

/** Styles of a Markdown artifact: a white page with margins, like a document. */
export const DOCUMENT_CSS = `
  body { margin: 0; background: #fff; color: #1a1a1a; font: 16px/1.6 system-ui, sans-serif; }
  main { max-width: 46rem; margin: 0 auto; padding: 2rem 1.5rem 3rem; }
  h1, h2, h3 { line-height: 1.25; }
  pre { overflow-x: auto; padding: .75rem; background: #f4f4f5; border-radius: 6px; }
  code { font-family: ui-monospace, monospace; font-size: .92em; }
  table { border-collapse: collapse; }
  th, td { border: 1px solid #d4d4d8; padding: .35rem .6rem; text-align: left; }
  blockquote { margin: 0; padding-left: 1rem; border-left: 3px solid #d4d4d8; color: #52525b; }
  img { max-width: 100%; }
`;

function escapeHtml(text: string): string {
  return text.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c] ?? c);
}

/** A whole HTML page: an HTML artifact as it is, a Markdown one rendered (sanitised). */
export function toHtml(a: Artifact): string {
  if (a.type === 'html') return a.content;
  return `<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${escapeHtml(a.title)}</title>
<style>${DOCUMENT_CSS}</style>
</head>
<body><main>
${renderMarkdown(a.content)}
</main></body>
</html>
`;
}

/** Markdown: a Markdown artifact as it is, an HTML one converted. */
export function toMarkdown(a: Artifact): string {
  return a.type === 'md' ? a.content : htmlToMarkdown(a.content);
}

/** The file name for a download: the title in plain letters, then the extension. */
export function fileName(a: Artifact, format: ArtifactFormat): string {
  const stem =
    a.title
      .replace(/[łŁ]/g, (c) => (c === 'ł' ? 'l' : 'L'))
      .normalize('NFD')
      .replace(/\p{M}/gu, '')
      .replace(/[^A-Za-z0-9]+/g, '-')
      .replace(/^-+|-+$/g, '')
      .slice(0, 60) || 'dokument';
  return `${stem}.${format}`;
}

/** Simple HTML → Markdown for the download: text, headings, lists, links, code, tables. */
export function htmlToMarkdown(html: string): string {
  const doc = new DOMParser().parseFromString(html, 'text/html');
  const title = doc.querySelector('title')?.textContent?.trim();
  const body = blocks(doc.body)
    .split('\n')
    // Spaces left between blocks: an empty line stays empty, one space before text goes.
    .map((l) => (l.trim() ? l.replace(/^ (?=\S)/, '') : ''))
    .join('\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
  return (title && !body.startsWith('# ') ? `# ${title}\n\n${body}` : body) + '\n';
}

const SKIP = new Set(['SCRIPT', 'STYLE', 'HEAD', 'NOSCRIPT', 'TEMPLATE', 'SVG', 'CANVAS', 'IFRAME']);

function blocks(node: Node): string {
  let out = '';
  for (const child of Array.from(node.childNodes)) out += block(child);
  return out;
}

function block(node: Node): string {
  if (node.nodeType === Node.TEXT_NODE) return collapse(node.textContent ?? '');
  if (node.nodeType !== Node.ELEMENT_NODE) return '';
  const el = node as Element;
  const tag = el.tagName;
  if (SKIP.has(tag)) return '';
  const heading = /^H([1-6])$/.exec(tag);
  if (heading) return `\n\n${'#'.repeat(Number(heading[1]))} ${children(el).trim()}\n\n`;
  switch (tag) {
    case 'P':
      return `\n\n${children(el).trim()}\n\n`;
    case 'BR':
      return '  \n';
    case 'HR':
      return '\n\n---\n\n';
    case 'PRE': {
      const lang = /language-(\w+)/.exec(el.querySelector('code')?.className ?? '')?.[1] ?? '';
      return `\n\n\`\`\`${lang}\n${(el.textContent ?? '').replace(/\n$/, '')}\n\`\`\`\n\n`;
    }
    case 'BLOCKQUOTE':
      return `\n\n${blocks(el)
        .trim()
        .split('\n')
        .map((l) => `> ${l}`.trimEnd())
        .join('\n')}\n\n`;
    case 'UL':
    case 'OL':
      return `\n\n${list(el, 0)}\n\n`;
    case 'TABLE':
      return `\n\n${table(el)}\n\n`;
    case 'DIV':
    case 'SECTION':
    case 'ARTICLE':
    case 'MAIN':
    case 'HEADER':
    case 'FOOTER':
    case 'NAV':
    case 'ASIDE':
    case 'BODY':
    case 'FIGURE':
      return `\n\n${blocks(el)}\n\n`;
    default:
      return inline(el);
  }
}

function list(el: Element, depth: number): string {
  const ordered = el.tagName === 'OL';
  const lines: string[] = [];
  let n = 1;
  for (const li of Array.from(el.children)) {
    if (li.tagName !== 'LI') continue;
    const nested: string[] = [];
    let text = '';
    for (const c of Array.from(li.childNodes)) {
      if (c.nodeType === Node.ELEMENT_NODE && ['UL', 'OL'].includes((c as Element).tagName)) nested.push(list(c as Element, depth + 1));
      else text += c.nodeType === Node.ELEMENT_NODE ? inline(c as Element) : collapse(c.textContent ?? '');
    }
    lines.push(`${'  '.repeat(depth)}${ordered ? `${n++}.` : '-'} ${text.trim()}`);
    lines.push(...nested);
  }
  return lines.join('\n');
}

function table(el: Element): string {
  const rows = Array.from(el.querySelectorAll('tr')).map((tr) =>
    Array.from(tr.children).map((c) => children(c).trim().replace(/\|/g, '\\|')),
  );
  if (rows.length === 0) return '';
  const width = Math.max(...rows.map((r) => r.length));
  const line = (r: string[]) => `| ${Array.from({ length: width }, (_, i) => r[i] ?? '').join(' | ')} |`;
  const [head, ...rest] = rows;
  return [line(head ?? []), `|${' --- |'.repeat(width)}`, ...rest.map(line)].join('\n');
}

function inline(node: Node): string {
  if (node.nodeType === Node.TEXT_NODE) return collapse(node.textContent ?? '');
  if (node.nodeType !== Node.ELEMENT_NODE) return '';
  const el = node as Element;
  if (SKIP.has(el.tagName)) return '';
  const inner = () => children(el);
  switch (el.tagName) {
    case 'STRONG':
    case 'B':
      return wrap(inner(), '**');
    case 'EM':
    case 'I':
      return wrap(inner(), '*');
    case 'DEL':
    case 'S':
      return wrap(inner(), '~~');
    case 'CODE':
      return `\`${el.textContent ?? ''}\``;
    case 'BR':
      return '  \n';
    case 'A': {
      const href = el.getAttribute('href');
      const text = inner().trim();
      return href && !href.startsWith('javascript:') ? `[${text || href}](${href})` : text;
    }
    case 'IMG': {
      const src = el.getAttribute('src');
      return src ? `![${el.getAttribute('alt') ?? ''}](${src})` : '';
    }
    default:
      return ['P', 'DIV', 'UL', 'OL', 'TABLE', 'PRE', 'BLOCKQUOTE', 'H1', 'H2', 'H3', 'H4', 'H5', 'H6'].includes(el.tagName)
        ? block(el)
        : inner();
  }
}

/** The inline text inside `el`. */
function children(el: Element): string {
  return Array.from(el.childNodes).map(inline).join('');
}

function wrap(text: string, mark: string): string {
  const t = text.trim();
  return t ? `${mark}${t}${mark}` : '';
}

function collapse(text: string): string {
  return text.replace(/\s+/g, ' ');
}
