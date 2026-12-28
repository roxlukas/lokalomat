/**
 * Tools of the model on the phone (ADR 0049, 0050). The page describes them to the
 * plugin and runs them when the model calls one (`toolCall` event → `tool_result`).
 * Results go back to the model as JSON; an `error` field lets it try again.
 */
import { invoke } from '@tauri-apps/api/core';
import type { Artifact, Turn } from './api';
import { findArtifact, htmlToMarkdown, latestArtifacts, nextArtifactId, replaceOnce } from '../lib/artifacts/artifacts';

export type ToolName = 'artifact_create' | 'artifact_edit' | 'web_fetch' | 'image_create';

/** Picture shapes the image mode knows (`ASPECTS` in `crates/engines/src/builtin.rs`). */
const ASPECTS = ['1:1', '3:4', '4:3', '16:9', '9:16'];
const MAX_TITLE = 120;
const MAX_CONTENT = 200_000;
/** The most of a web page the model gets: about 2–3 thousand tokens. */
export const MAX_WEB_CHARS = 8_000;

/**
 * How much of a page fits: about a quarter of the context window (a token is roughly
 * 3–4 characters), so the tool descriptions, the chat and the answer still fit.
 * LiteRT-LM's own window is 4096 tokens when the Inspector leaves it on Auto.
 */
export function webChars(contextTokens: number | null): number {
  return Math.max(2_000, Math.min(MAX_WEB_CHARS, Math.round((contextTokens ?? 4096) * 0.9)));
}

/** The start of a tool call the runtime did not take (the answer was cut): never shown. */
export const RAW_TOOL_CALL = '<|tool_call>';

const SPECS: Record<ToolName, object> = {
  artifact_create: {
    name: 'artifact_create',
    description:
      'Create a document the user can open, read and download: an HTML page or a Markdown document. ' +
      'Use it when the user asks for a page, document, report, letter, note, table or code file longer than a few lines. ' +
      'Do not paste the content in the answer. With the title of an existing document it makes a new version of it.',
    parameters: {
      type: 'object',
      properties: {
        title: { type: 'string', description: 'Short title of the document' },
        type: { type: 'string', enum: ['html', 'md'], description: '"html" for a complete HTML page, "md" for Markdown' },
        content: { type: 'string', description: 'The whole document' },
      },
      required: ['title', 'type', 'content'],
    },
  },
  artifact_edit: {
    name: 'artifact_edit',
    description:
      'Change a document made earlier in this chat: replace one piece of its text with new text. ' +
      'Copy old_text exactly from the current text of the document. Use it for small changes; ' +
      'to rewrite most of the document call artifact_create with the same title.',
    parameters: {
      type: 'object',
      properties: {
        id: { type: 'integer', description: 'Number of the document, e.g. 1 for [MD #1: …]' },
        old_text: { type: 'string', description: 'The exact text to replace; long enough to occur once' },
        new_text: { type: 'string', description: 'The text to put in its place; empty to delete' },
      },
      required: ['id', 'old_text', 'new_text'],
    },
  },
  web_fetch: {
    name: 'web_fetch',
    description:
      'Read a web page. Give its full address (https://…). Returns the text of the page as Markdown, ' +
      'cut to fit. Use it when the user gives a link or asks about something on a website.',
    parameters: {
      type: 'object',
      properties: { url: { type: 'string', description: 'Full address of the page' } },
      required: ['url'],
    },
  },
  image_create: {
    name: 'image_create',
    description:
      'Make a picture with the image model. Use it when the user asks for a picture, drawing, photo, logo or illustration. ' +
      'Describe the whole picture in the prompt, in English: subject, style, light, colours. One picture per call. ' +
      'To change a picture call it again with the whole new description.',
    parameters: {
      type: 'object',
      properties: {
        prompt: { type: 'string', description: 'What the picture shows, in English' },
        aspect: { type: 'string', enum: ASPECTS, description: 'Shape of the picture, width:height; 1:1 when it does not matter' },
      },
      required: ['prompt'],
    },
  },
};

/** The JSON descriptions the plugin hands to LiteRT-LM. */
export function toolSpecs(names: ToolName[]): string[] {
  return names.map((n) => JSON.stringify(SPECS[n]));
}

/** The same tools as OpenAI `tools`, for the computer's model (ADR 0051). */
export function openAiTools(names: ToolName[]): object[] {
  return names.map((n) => ({ type: 'function', function: SPECS[n] }));
}

/** One page from the phone's `web_fetch` command (`crates/phone-models/src/web.rs`). */
export interface WebPage {
  url: string;
  content_type: string;
  body: string;
  truncated: boolean;
}

export interface ToolContext {
  /** The chat so far, with what this answer already made. */
  turns: () => Turn[];
  /** A new document (or a new version of one) for the answer being written. */
  addArtifact: (a: Artifact) => void;
  /** The most characters of a page for the model (`webChars`); `MAX_WEB_CHARS` when not given. */
  webChars?: number;
  /** Reads a page; the app's `web_fetch` command by default. */
  fetchPage?: (url: string) => Promise<WebPage>;
  /** Makes a picture and puts it under the answer (`imageTool.ts`); not there = no such tool. */
  makeImage?: (prompt: string, aspect: string) => Promise<void>;
  /** Any other tool: the computer's MCP tools through the proxy (ADR 0051). */
  other?: (name: string, args: string) => Promise<Result>;
}

type Result = Record<string, unknown>;

/** Runs the tool the model called; never throws, a failure is an `error` for the model. */
export async function runTool(name: string, args: string, ctx: ToolContext): Promise<Result> {
  let p: Record<string, unknown>;
  try {
    const parsed: unknown = JSON.parse(args || '{}');
    if (!parsed || typeof parsed !== 'object') throw new Error('not an object');
    p = parsed as Record<string, unknown>;
  } catch {
    return { error: 'arguments must be a JSON object' };
  }
  try {
    switch (name) {
      case 'artifact_create':
        return create(p, ctx);
      case 'artifact_edit':
        return edit(p, ctx);
      case 'web_fetch':
        return await fetchTool(p, ctx);
      case 'image_create':
        return await picture(p, ctx);
      default:
        return ctx.other ? await ctx.other(name, args) : { error: `no tool named ${name}` };
    }
  } catch (e) {
    return { error: e instanceof Error ? e.message : String((e as { message?: unknown })?.message ?? e) };
  }
}

function create(p: Record<string, unknown>, ctx: ToolContext): Result {
  const title = String(p.title ?? '').trim().slice(0, MAX_TITLE);
  const content = typeof p.content === 'string' ? p.content : '';
  const type = documentType(p.type, content);
  if (!title) return { error: 'title is empty' };
  if (!content.trim()) return { error: 'content is empty' };
  if (content.length > MAX_CONTENT) return { error: `content is longer than ${MAX_CONTENT} characters` };
  // The same title and type again: a new version of that document, not a second one.
  const same = [...latestArtifacts(ctx.turns()).values()].find((a) => a.type === type && a.title.toLowerCase() === title.toLowerCase());
  const artifact: Artifact = same
    ? { title, type, content, id: same.id, version: (same.version ?? 1) + 1 }
    : { title, type, content, id: nextArtifactId(ctx.turns()), version: 1 };
  ctx.addArtifact(artifact);
  return {
    status: same ? 'new version' : 'created',
    id: artifact.id,
    version: artifact.version,
    note: 'The user sees the document as a card in your answer. Do not repeat its content.',
  };
}

/**
 * "html" or "md". Small models write the type in many ways ("markdown", "text/html",
 * "Markdown document", "list"); anything that is not clearly one of them is decided by
 * the content: a page starts with a tag.
 */
export function documentType(value: unknown, content: string): 'html' | 'md' {
  const kind = String(value ?? '').toLowerCase();
  if (/htm/.test(kind)) return 'html';
  if (/\bmd\b|markdown/.test(kind)) return 'md';
  return /^\s*<(!doctype|html|head|body|div|section|main|h[1-6]|p|table|ul|ol)[\s>]/i.test(content) ? 'html' : 'md';
}

function edit(p: Record<string, unknown>, ctx: ToolContext): Result {
  const target = findArtifact(ctx.turns(), p.id ?? p.title);
  if (!target) {
    const list = [...latestArtifacts(ctx.turns()).values()].map((a) => `#${a.id} ${a.title}`);
    return { error: list.length ? `no such document; there are: ${list.join(', ')}` : 'there are no documents in this chat yet' };
  }
  const oldText = typeof p.old_text === 'string' ? p.old_text : '';
  const newText = typeof p.new_text === 'string' ? p.new_text : '';
  const changed = replaceOnce(target.content, oldText, newText);
  if ('error' in changed) return changed;
  if (changed.content.length > MAX_CONTENT) return { error: `the document would be longer than ${MAX_CONTENT} characters` };
  const artifact: Artifact = { ...target, content: changed.content, version: (target.version ?? 1) + 1 };
  ctx.addArtifact(artifact);
  return { status: 'edited', id: artifact.id, version: artifact.version, note: 'The user sees the new version as a card in your answer.' };
}

async function picture(p: Record<string, unknown>, ctx: ToolContext): Promise<Result> {
  const prompt = typeof p.prompt === 'string' ? p.prompt.trim() : '';
  if (!prompt) return { error: 'prompt is empty' };
  if (!ctx.makeImage) return { error: 'there is no image model' };
  await ctx.makeImage(prompt, ASPECTS.find((a) => a === p.aspect) ?? '1:1');
  return { status: 'created', note: 'The user sees the picture in your answer. Do not link to it and do not repeat the prompt.' };
}

async function fetchTool(p: Record<string, unknown>, ctx: ToolContext): Promise<Result> {
  let url = String(p.url ?? '').trim();
  if (!url) return { error: 'url is empty' };
  if (!/^[a-z]+:\/\//i.test(url)) url = `https://${url}`;
  const fetchPage = ctx.fetchPage ?? ((u: string) => invoke<WebPage>('web_fetch', { url: u }));
  let page: WebPage;
  try {
    page = await fetchPage(url);
  } catch (e) {
    const err = e as { code?: string; message?: string };
    return { error: err?.message ?? String(e), code: err?.code };
  }
  const html = /html|xml/i.test(page.content_type) || /^\s*<(!doctype|html)/i.test(page.body);
  const text = html ? pageToMarkdown(page.body, page.url) : page.body;
  const limit = ctx.webChars ?? MAX_WEB_CHARS;
  const cut = text.length > limit;
  return {
    url: page.url,
    content: cut ? `${text.slice(0, limit)}\n…` : text,
    truncated: cut || page.truncated,
  };
}

/** Removed from a web page before the model reads it: menus, footers, forms, pictures. */
const CHROME = 'script, style, noscript, nav, header, footer, aside, form, button, img, picture, svg, video, audio, iframe, [hidden], [aria-hidden="true"]';

/**
 * A web page as Markdown for the model: the main part only (`main`, `article`) when the
 * page marks it, links made absolute so the model can read them next.
 */
export function pageToMarkdown(html: string, url: string): string {
  const doc = new DOMParser().parseFromString(html, 'text/html');
  const title = doc.querySelector('title')?.textContent?.trim() ?? '';
  for (const el of Array.from(doc.querySelectorAll(CHROME))) el.remove();
  for (const a of Array.from(doc.querySelectorAll('a[href]'))) {
    const href = a.getAttribute('href') ?? '';
    try {
      const abs = new URL(href, url);
      if (abs.protocol === 'http:' || abs.protocol === 'https:') a.setAttribute('href', abs.href);
      else a.removeAttribute('href');
    } catch {
      a.removeAttribute('href');
    }
    if (href.startsWith('#')) a.removeAttribute('href');
  }
  // The page's main part when it marks one; a single article; else the whole body
  // (a list of article cards is the page itself, not its first card).
  const articles = doc.querySelectorAll('article');
  const root = doc.querySelector('main') ?? doc.querySelector('[role="main"]') ?? (articles.length === 1 ? articles[0] : null) ?? doc.body;
  const esc = title.replace(/</g, '&lt;');
  return htmlToMarkdown(`<title>${esc}</title>${root?.innerHTML ?? ''}`).trim();
}
