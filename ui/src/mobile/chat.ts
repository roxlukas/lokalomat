/**
 * The phone's chat with the paired computer, streamed (ADR 0046): the Rust side
 * sends every piece of the answer through a Tauri channel while the computer writes it.
 * With tools (ADR 0051) the computer's model may call the phone's tools: the phone runs
 * them and asks again with their results.
 */
import { Channel, invoke } from '@tauri-apps/api/core';
import { inApp, type MobileError } from './api';

/** A call of one of the phone's tools by the computer's model. */
export interface ToolCall {
  id: string;
  name: string;
  arguments: string;
}

/** A turn as the computer reads it: the OpenAI shape, tool calls and results included. */
export interface WireTurn {
  role: 'system' | 'user' | 'assistant' | 'tool';
  content: string;
  tool_calls?: { id: string; type: 'function'; function: { name: string; arguments: string } }[];
  tool_call_id?: string;
  /** Images of a user turn as `data:` URIs (ADR 0054). */
  images?: string[];
}

/** What the `chat_stream` command sends; the last one is always done, cancelled or error. */
export type ChatEvent =
  | { event: 'thinking' }
  /** What the computer does before the answer (ADR 0071): `preparing`, `loading_model`, `running`. */
  | { event: 'status'; status: string }
  | { event: 'token'; text: string }
  | ({ event: 'tool_call' } & ToolCall)
  | { event: 'done' }
  | { event: 'cancelled' }
  | { event: 'error'; code: string; message: string };

/**
 * Answers `messages` on the computer; every piece goes to `onToken`. Resolves
 * with `cancelled` when `chatCancel()` stopped it (what was written stays),
 * rejects with a {@link MobileError} when it failed. `toolCalls` are the phone's
 * tools the model wants (only when `tools` were given).
 */
export function chatStream(
  messages: WireTurn[],
  model: string | null,
  onToken: (text: string) => void,
  /** The model reasons before it answers (once, before the first piece). */
  onThinking: () => void = () => undefined,
  /** OpenAI `tools` the phone runs itself (ADR 0051). */
  tools: object[] = [],
  onStatus: (status: string) => void = () => undefined,
): Promise<{ cancelled: boolean; toolCalls: ToolCall[] }> {
  if (!inApp) return Promise.reject({ code: 'not_in_app', message: 'chat_stream' } satisfies MobileError);
  return new Promise((resolve, reject) => {
    const toolCalls: ToolCall[] = [];
    const channel = new Channel<ChatEvent>();
    channel.onmessage = (m) => {
      if (m.event === 'thinking') onThinking();
      else if (m.event === 'status') onStatus(m.status);
      else if (m.event === 'token') onToken(m.text);
      else if (m.event === 'tool_call') toolCalls.push({ id: m.id, name: m.name, arguments: m.arguments });
      else if (m.event === 'done') resolve({ cancelled: false, toolCalls });
      else if (m.event === 'cancelled') resolve({ cancelled: true, toolCalls: [] });
      else reject({ code: m.code, message: m.message } satisfies MobileError);
    };
    // A failure before the stream began (not paired…) comes as the command's own error.
    invoke('chat_stream', { messages, model, tools: tools.length ? tools : null, onEvent: channel }).catch(reject);
  });
}

/** Model ↔ tool rounds in one answer, as on the computer (`MAX_TOOL_ROUNDS`). */
export const MAX_TOOL_ROUNDS = 6;

export interface ToolLoop {
  /** OpenAI `tools` offered to the model. */
  tools: object[];
  /** Runs one call; never throws (a failure is an `error` for the model). */
  run: (call: ToolCall) => Promise<Record<string, unknown>>;
  /** A tool started: its pill shows (ADR 0071). */
  onCall?: (call: ToolCall) => void;
  onResult?: (call: ToolCall, result: Record<string, unknown>) => void;
  /** The user stopped the answer: `chatCancel()` reaches only a running stream, not a tool. */
  signal?: AbortSignal;
}

/**
 * {@link chatStream} with the phone's tools (ADR 0051): while the model asks for tools,
 * they run here and the model is asked again with the results, at most
 * {@link MAX_TOOL_ROUNDS} times; the last round offers no tools.
 */
export async function chatWithTools(
  messages: WireTurn[],
  model: string | null,
  onToken: (text: string) => void,
  onThinking: () => void,
  loop: ToolLoop | null,
  onStatus?: (status: string) => void,
): Promise<{ cancelled: boolean }> {
  if (!loop?.tools.length) return chatStream(messages, model, onToken, onThinking, [], onStatus);
  const turns = [...messages];
  for (let round = 0; ; round++) {
    let text = '';
    const last = round >= MAX_TOOL_ROUNDS;
    const r = await chatStream(
      turns,
      model,
      (piece) => {
        text += piece;
        onToken(piece);
      },
      onThinking,
      last ? [] : loop.tools,
      onStatus,
    );
    if (r.cancelled || !r.toolCalls.length || last) return { cancelled: r.cancelled };
    turns.push({
      role: 'assistant',
      content: text,
      tool_calls: r.toolCalls.map((c) => ({ id: c.id, type: 'function', function: { name: c.name, arguments: c.arguments } })),
    });
    for (const call of r.toolCalls) {
      if (loop.signal?.aborted) return { cancelled: true };
      loop.onCall?.(call);
      const result = await loop.run(call);
      loop.onResult?.(call, result);
      turns.push({ role: 'tool', content: JSON.stringify(result), tool_call_id: call.id });
    }
    if (loop.signal?.aborted) return { cancelled: true };
  }
}

/** Stops the answer that is streaming; the computer stops writing too. */
export function chatCancel(): Promise<void> {
  return inApp ? invoke<void>('chat_cancel') : Promise.resolve();
}
