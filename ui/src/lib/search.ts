// The Search view's own source: the chats (ADR 0064). Pro adds the Library.
import { chat } from './chat.svelte';
import type { SearchHit } from './edition/registry';
import { getLocale, t } from './i18n/index.svelte';
import { ipc } from './ipc';
import { openMode } from './workshop.svelte';

/** Shortest query worth asking for: one letter finds almost everything. */
export const MIN_QUERY = 2;

/** The query to search for, or null when it is too short. */
export function cleanQuery(query: string): string | null {
  const q = query.trim();
  return q.length >= MIN_QUERY ? q : null;
}

export function shortDate(ts: number): string {
  return new Date(ts * 1000).toLocaleDateString(getLocale(), { day: 'numeric', month: 'short', year: 'numeric' });
}

/** Chats whose title or messages contain the query; a hit opens the chat. */
export async function searchChats(query: string): Promise<SearchHit[]> {
  const sessions = await ipc.listSessions(query);
  return sessions.map((s) => ({
    key: `chat:${s.id}`,
    title: s.title || t('chat.sessions.untitled'),
    detail: shortDate(s.updated_at),
    open: () => {
      openMode('chat');
      void chat.open(s.id);
    },
  }));
}
