/**
 * Images in the phone's chats (ADR 0054). The app keeps each image as a file and
 * a turn stores only its name; outside the app (the browser preview) the turn
 * keeps the `data:` URI itself.
 */
import { invoke } from '@tauri-apps/api/core';
import { inApp, type Turn } from './api';
import type { WireTurn } from './chat';

/** Most images the computer takes in one request (`MAX_REQUEST_IMAGES` in the gateway). */
export const MAX_REQUEST_IMAGES = 16;

/** Keeps a scaled image; returns what the turn stores. */
export function keepImage(uri: string): Promise<string> {
  return inApp ? invoke<string>('chat_image_save', { uri }) : Promise.resolve(uri);
}

const cache = new Map<string, Promise<string>>();

/** A stored image as a `data:` URI (read once per file). */
export function readImage(ref: string): Promise<string> {
  if (ref.startsWith('data:')) return Promise.resolve(ref);
  let uri = cache.get(ref);
  if (!uri) {
    uri = invoke<string>('chat_image_read', { name: ref });
    uri.catch(() => cache.delete(ref));
    cache.set(ref, uri);
  }
  return uri;
}

/** Every image file the kept chats still use. */
export function usedImages(chats: { messages: Turn[] }[]): string[] {
  const names = new Set<string>();
  for (const c of chats) for (const m of c.messages) for (const i of m.images ?? []) if (!i.startsWith('data:')) names.add(i);
  return [...names];
}

/** Deletes the image files no kept chat uses. */
export function pruneImages(chats: { messages: Turn[] }[]): void {
  if (inApp) void invoke('chat_images_prune', { used: usedImages(chats) }).catch(() => undefined);
}

/**
 * Which turns send which images: the newest ones, at most `max` in all, so a long
 * chat with many pictures still fits one request. Older images stay in the chat.
 */
export function imagesToSend(turns: Turn[], max = MAX_REQUEST_IMAGES): Map<number, string[]> {
  const out = new Map<number, string[]>();
  let left = max;
  for (let i = turns.length - 1; i >= 0 && left > 0; i--) {
    const t = turns[i]!;
    if (t.role !== 'user' || !t.images?.length) continue;
    const take = t.images.slice(-left);
    out.set(i, take);
    left -= take.length;
  }
  return out;
}

/** The turns without their images, for a model that reads text only. */
export function withoutImages(turns: Turn[]): Turn[] {
  return turns.map((t) => {
    if (!t.images) return t;
    const { images: _, ...rest } = t;
    return rest;
  });
}

/** `wire` (one entry per turn after `offset` leading entries) with the images read in. */
export async function withImages(wire: WireTurn[], turns: Turn[], offset = 0): Promise<WireTurn[]> {
  const chosen = imagesToSend(turns);
  if (!chosen.size) return wire;
  const out = [...wire];
  for (const [i, refs] of chosen) {
    const entry = out[i + offset];
    if (entry) out[i + offset] = { ...entry, images: await Promise.all(refs.map(readImage)) };
  }
  return out;
}
