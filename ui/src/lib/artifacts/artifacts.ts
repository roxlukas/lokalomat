/**
 * Artifacts (ADR 0049, 0050): documents the model on the phone makes with
 * `artifact_create` and changes with `artifact_edit`. Each answer keeps the snapshots
 * it made (`id` + `version`); its text keeps a marker where each one goes, and the page
 * shows a chip there that opens the document on the full screen. Artifacts stay with
 * the chat on the phone only.
 */
import { renderMarkdown } from '../markdown';
import type { ToolUse } from '../toolUse';

/** One version of a document the model made (ADR 0049–0051). */
export interface Artifact {
  title: string;
  type: 'html' | 'md';
  content: string;
  /** Number of the document in its chat; versions of one document share it. */
  id?: number;
  /** 1 when made, +1 with each `artifact_edit`. */
  version?: number;
}

/** A chat turn as far as documents go (the phone's `Turn`, the computer's message). */
export interface Turn {
  role: 'user' | 'assistant' | 'system';
  content: string;
  artifacts?: Artifact[];
  /** Tools the answer used (ADR 0071). */
  tools?: ToolUse[];
}

/** How the viewer saves files on this device; without them, a browser download / print. */
export interface ArtifactActions {
  saveText?: (fileName: string, text: string) => Promise<boolean>;
  printPdf?: (title: string, html: string) => Promise<void>;
  describe?: (e: unknown) => string;
  /**
   * Runs an HTML page with its scripts in a sealed player outside the app (ADR 0073) and
   * returns once the player has closed. Without it the page is shown without scripts only.
   */
  run?: (title: string, html: string) => Promise<void>;
  /** Closes the player. */
  stop?: () => Promise<void>;
}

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

/** `[MD #1 v2: Plan]`: how the model sees a document in the chat. */
export function label(a: Artifact): string {
  const id = a.id ? ` #${a.id}${(a.version ?? 1) > 1 ? ` v${a.version}` : ''}` : '';
  return `[${a.type.toUpperCase()}${id}: ${a.title}]`;
}

/** The answer as plain text: each marker becomes a short note with the artifact's title. */
export function plainText(content: string, artifacts: Artifact[] = []): string {
  return content
    .replace(MARKER, (_, i: string) => {
      const a = artifacts[Number(i)];
      return a ? label(a) : '';
    })
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

/** Turns as the model (or the computer) gets them: plain text, no artifact data. */
export function plainTurns(messages: Turn[]): Turn[] {
  return messages.map((m) => {
    const text = m.artifacts?.length ? plainText(m.content, m.artifacts) : m.content.replace(MARKER, '');
    return { role: m.role, content: [text, ...toolLabels(m, !text.trim())].filter(Boolean).join('\n\n') };
  });
}

/**
 * `[IMG: a red fox]` for each picture an answer made (ADR 0071), as on the computer. An
 * answer without any text says at least which tools it used: a turn must not be empty.
 */
function toolLabels(m: Turn, empty: boolean): string[] {
  const pictures = (m.tools ?? []).filter((u) => u.name === 'image_create' && u.state === 'done').map((u) => `[IMG: ${u.detail ?? ''}]`);
  return pictures.length || !empty ? pictures : (m.tools ?? []).map((u) => `[${u.name}]`);
}

/**
 * Every snapshot in the chat, oldest first, each with an `id` and `version`. Chats from
 * before ADR 0050 have none: each of their documents gets its own number, version 1.
 */
export function allArtifacts(turns: Turn[]): Artifact[] {
  const out: Artifact[] = [];
  let ordinal = 0;
  for (const t of turns) {
    for (const a of t.artifacts ?? []) {
      ordinal += 1;
      out.push({ ...a, id: a.id ?? ordinal, version: a.version ?? 1 });
    }
  }
  return out;
}

/** The newest version of each document, by id. */
export function latestArtifacts(turns: Turn[]): Map<number, Artifact> {
  const map = new Map<number, Artifact>();
  for (const a of allArtifacts(turns)) {
    const old = map.get(a.id as number);
    if (!old || (a.version ?? 1) >= (old.version ?? 1)) map.set(a.id as number, a);
  }
  return map;
}

/** The number for a new document. */
export function nextArtifactId(turns: Turn[]): number {
  return Math.max(0, ...allArtifacts(turns).map((a) => a.id ?? 0)) + 1;
}

/**
 * The document the model means: a number (`1`, `"#1"`), a title, or with only one
 * document in the chat, that one.
 */
export function findArtifact(turns: Turn[], ref: unknown): Artifact | null {
  const latest = latestArtifacts(turns);
  const text = String(ref ?? '').trim();
  const n = Number(text.replace(/^#/, ''));
  if (text && Number.isInteger(n) && latest.has(n)) return latest.get(n) ?? null;
  const byTitle = [...latest.values()].filter((a) => a.title.toLowerCase() === text.toLowerCase());
  if (byTitle.length === 1) return byTitle[0] ?? null;
  return latest.size === 1 ? ([...latest.values()][0] ?? null) : null;
}

/**
 * `artifact_edit`: replaces `oldText` with `newText` once. Small models drop spaces and
 * line breaks, so when the exact text is not there, runs of white space match any white
 * space. Several matches are an error: the model must give more of the text.
 */
export function replaceOnce(content: string, oldText: string, newText: string): { content: string } | { error: string } {
  if (!oldText) return { error: 'old_text is empty' };
  const exact = count(content, oldText);
  if (exact === 1) return { content: content.replace(oldText, () => newText) };
  if (exact > 1) return { error: `old_text occurs ${exact} times; give a longer, unique part of the text` };
  const words = oldText.trim().split(/\s+/).filter(Boolean);
  if (words.length === 0) return { error: 'old_text is empty' };
  const loose = new RegExp(words.map(escapeRegExp).join('\\s+'), 'g');
  const found = [...content.matchAll(loose)];
  if (found.length === 1 && found[0]?.index !== undefined) {
    const at = found[0].index;
    return { content: content.slice(0, at) + newText + content.slice(at + found[0][0].length) };
  }
  if (found.length > 1) return { error: `old_text occurs ${found.length} times; give a longer, unique part of the text` };
  return { error: 'old_text is not in the document; copy it exactly from the document' };
}

function count(text: string, part: string): number {
  let n = 0;
  for (let at = text.indexOf(part); at !== -1; at = text.indexOf(part, at + part.length)) n += 1;
  return n;
}

function escapeRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

/** The most of one document the model gets to read before an edit. */
export const MAX_FOCUS_CHARS = 12_000;

/**
 * For the system instruction: the document the user is most likely talking about, so the
 * model can edit it (`artifact_edit` needs the exact text). Only one, to spare the context.
 */
export function focusNote(turns: Turn[], focusId: number | null): string {
  const latest = latestArtifacts(turns);
  if (latest.size === 0) return '';
  const a = (focusId !== null ? latest.get(focusId) : undefined) ?? [...latest.values()].at(-1);
  if (!a) return '';
  const cut = a.content.length > MAX_FOCUS_CHARS;
  const others = [...latest.values()].filter((x) => x.id !== a.id).map(label);
  return [
    `Documents in this chat: ${[label(a), ...others].join(', ')}.`,
    `The current text of document #${a.id} "${a.title}" (${a.type}, version ${a.version})${cut ? ', cut short' : ''}:`,
    '<<<',
    a.content.slice(0, MAX_FOCUS_CHARS),
    '>>>',
  ].join('\n');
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

/** All versions of `a`'s document in `all`, oldest first; empty without an id. */
export function versionsOf(all: Artifact[], a: Artifact): Artifact[] {
  if (!a.id) return [];
  return all.filter((x) => x.id === a.id).sort((x, y) => (x.version ?? 1) - (y.version ?? 1));
}
