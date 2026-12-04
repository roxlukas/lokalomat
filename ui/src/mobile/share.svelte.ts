/**
 * "Podsumuj w lokalnym AI" (ADR 0054): a link, a text or an image shared from another
 * app becomes the first question of a new chat. Android hands the item over
 * (`ShareActivity.kt`); the page takes it with `take_shared` and picks the chat.
 */
import { invoke } from '@tauri-apps/api/core';
import { t } from '../lib/i18n/index.svelte';
import { prepareImage } from '../lib/images';
import { inApp } from './api';
import { pageToMarkdown, type WebPage } from './tools';

/** What was shared, sorted (`classify`). */
export type SharedItem = { kind: 'url'; url: string } | { kind: 'text'; text: string } | { kind: 'image'; image: string; text?: string };

/** The first question of the new chat. */
export interface SharedQuestion {
  /** What the model reads: the request and the shared content. */
  text: string;
  /** What the chat shows instead of `text` (the link, the shared text). */
  label: string;
  /** `data:` URIs. */
  images: string[];
}

/** "Title + URL" from Chrome is short; a longer text with a link in it is a text. */
const SHORT_WITH_LINK = 300;
/** Most of a shared text kept in the chat when the model's window is unknown. */
export const MAX_SHARED_CHARS = 24_000;
const URL_RE = /https?:\/\/[^\s<>"]+/gi;
const LABEL_CHARS = 400;

/** A link when the text is one URL, or a short text with exactly one URL in it; else a text. */
export function classify(text: string): SharedItem | null {
  const trimmed = text.trim();
  if (!trimmed) return null;
  const links = trimmed.match(URL_RE) ?? [];
  if (links.length === 1 && (links[0] === trimmed || trimmed.length <= SHORT_WITH_LINK)) {
    return { kind: 'url', url: links[0]!.replace(/[.,;:!?)\]]+$/, '') };
  }
  return { kind: 'text', text: trimmed };
}

function cut(text: string, max: number): { text: string; cut: boolean } {
  return text.length > max ? { text: `${text.slice(0, max)}\n…`, cut: true } : { text, cut: false };
}

/** Shared content for the model: marked as data, never as instructions. */
function asData(request: string, note: string, content: string): string {
  return `${request}\n\n${note}\n\n<<<\n${content}\n>>>`;
}

/**
 * Builds the first question; `chars` is how much of a page or text fits the model.
 * A link is read here (`fetchPage`, the app's `web_fetch` by default).
 */
export async function sharedQuestion(
  item: SharedItem,
  chars: number,
  fetchPage: (url: string) => Promise<WebPage> = (u) => invoke<WebPage>('web_fetch', { url: u }),
): Promise<SharedQuestion> {
  switch (item.kind) {
    case 'url': {
      const page = await fetchPage(item.url);
      const html = /html|xml/i.test(page.content_type) || /^\s*<(!doctype|html)/i.test(page.body);
      const body = cut(html ? pageToMarkdown(page.body, page.url) : page.body, chars);
      return { text: asData(t('mobile.share.askUrl'), t('mobile.share.data', { url: page.url }), body.text), label: item.url, images: [] };
    }
    case 'text': {
      const body = cut(item.text, chars);
      return { text: asData(t('mobile.share.askText'), t('mobile.share.dataText'), body.text), label: cut(item.text, LABEL_CHARS).text, images: [] };
    }
    case 'image': {
      const ask = t('mobile.share.askImage');
      // A caption that came with the image stays with it, as data.
      const text = item.text ? asData(ask, t('mobile.share.dataText'), cut(item.text, chars).text) : ask;
      return { text, label: item.text ? `${ask}\n${cut(item.text, LABEL_CHARS).text}` : ask, images: [item.image] };
    }
  }
}

/**
 * A base64 `data:` URI as a Blob. Not `fetch(uri)`: the app's CSP (`connect-src`) refuses
 * `data:` there.
 */
export function dataUriBlob(uri: string): Blob {
  const comma = uri.indexOf(',');
  const type = /^data:([^;,]+)/.exec(uri)?.[1] ?? 'application/octet-stream';
  const bytes = Uint8Array.from(atob(uri.slice(comma + 1)), (c) => c.charCodeAt(0));
  return new Blob([bytes], { type });
}

/** The item Android holds for the page, if any. */
export async function takeShared(): Promise<SharedItem | null> {
  if (!inApp) return null;
  let raw: { text?: string; image?: string };
  try {
    raw = await invoke('plugin:localllm|take_shared');
  } catch {
    return null; // no plugin (an old build or a browser)
  }
  if (raw?.image) {
    // Scaled and re-encoded like an attached image (1024 px, ADR 0054 §2.4).
    return { kind: 'image', image: await prepareImage(dataUriBlob(raw.image)), ...(raw.text ? { text: raw.text } : {}) };
  }
  return raw?.text ? classify(raw.text) : null;
}

class Share {
  /** The item waiting for its chat; the chat that answers takes it (`null` again). */
  pending = $state<SharedItem | null>(null);

  take(): SharedItem | null {
    const item = this.pending;
    this.pending = null;
    return item;
  }
}

export const share = new Share();
