/**
 * The phone's chat with the paired computer, streamed (ADR 0046): the Rust side
 * sends every piece of the answer through a Tauri channel while the computer writes it.
 */
import { Channel, invoke } from '@tauri-apps/api/core';
import { inApp, type MobileError, type Turn } from './api';

/** What the `chat_stream` command sends; the last one is always done, cancelled or error. */
export type ChatEvent =
  | { event: 'thinking' }
  | { event: 'token'; text: string }
  | { event: 'done' }
  | { event: 'cancelled' }
  | { event: 'error'; code: string; message: string };

/**
 * Answers `messages` on the computer; every piece goes to `onToken`. Resolves
 * with `cancelled` when `chatCancel()` stopped it (what was written stays),
 * rejects with a {@link MobileError} when it failed.
 */
export function chatStream(
  messages: Turn[],
  model: string | null,
  onToken: (text: string) => void,
  /** The model reasons before it answers (once, before the first piece). */
  onThinking: () => void = () => undefined,
): Promise<{ cancelled: boolean }> {
  if (!inApp) return Promise.reject({ code: 'not_in_app', message: 'chat_stream' } satisfies MobileError);
  return new Promise((resolve, reject) => {
    const channel = new Channel<ChatEvent>();
    channel.onmessage = (m) => {
      if (m.event === 'thinking') onThinking();
      else if (m.event === 'token') onToken(m.text);
      else if (m.event === 'done') resolve({ cancelled: false });
      else if (m.event === 'cancelled') resolve({ cancelled: true });
      else reject({ code: m.code, message: m.message } satisfies MobileError);
    };
    // A failure before the stream began (not paired…) comes as the command's own error.
    invoke('chat_stream', { messages, model, onEvent: channel }).catch(reject);
  });
}

/** Stops the answer that is streaming; the computer stops writing too. */
export function chatCancel(): Promise<void> {
  return inApp ? invoke<void>('chat_cancel') : Promise.resolve();
}
