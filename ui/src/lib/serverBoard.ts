import type { BoardModel } from './ipc';

/** Whom a model on the Serwer view answers now, as a text key; `null` when nobody (ADR 0072). */
export function boardSource(
  m: Pick<BoardModel, 'status' | 'key' | 'client'>,
): { text: string; vars?: Record<string, string> } | null {
  if (m.status === 'loading' || m.status === 'ready') return null;
  if (m.client === 'desktop') return { text: 'server.board.fromChat' };
  if (m.client === 'phone') {
    return m.key
      ? { text: 'server.board.fromPhoneNamed', vars: { name: m.key } }
      : { text: 'server.board.fromPhone' };
  }
  return m.key ? { text: 'server.board.from', vars: { key: m.key } } : null;
}
