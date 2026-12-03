/**
 * The floating stats panel of the desktop chat (ADR 0053): the newest finished
 * answer turned into the numbers of the phone's panel (`mobile/StatsPanel`).
 */
import type { Message } from './ipc';
import type { StatsView } from '../mobile/stats';

const positive = (n: number | null | undefined): number | null => (typeof n === 'number' && Number.isFinite(n) && n > 0 ? n : null);

/** The newest assistant answer that finished; null without one. */
export function latestAnswer(messages: readonly Message[]): Message | null {
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i]!;
    if (m.role === 'assistant' && m.status === 'done') return m;
  }
  return null;
}

/**
 * `backend` is the installed engine build (`cuda`, `vulkan`, `cpu`…); `totalMemoryMb`
 * is the memory the models may use, for the share under the memory value.
 */
export function messageStats(m: Message, backend: string | null = null, totalMemoryMb: number | null = null): StatsView {
  const c = m.context ?? null;
  const promptMs = positive(c?.prompt_ms);
  const answerMs = positive(c?.answer_ms);
  const wall = m.finished_at !== null ? Math.max(0, m.finished_at - m.created_at) : 0;
  const inTokens = positive(c?.prompt_tokens);
  const outTokens = positive(m.tokens) ?? positive(c?.completion_tokens);
  const memoryMb = positive(c?.memory_mb);
  const total = positive(totalMemoryMb);
  return {
    decodeTps: positive(m.tokens_per_second),
    prefillTps: positive(c?.prompt_tps),
    firstS: promptMs === null ? null : promptMs / 1000,
    totalS: promptMs !== null || answerMs !== null ? ((promptMs ?? 0) + (answerMs ?? 0)) / 1000 : wall,
    inTokens,
    outTokens,
    memoryGb: memoryMb === null ? null : memoryMb / 1024,
    memoryPct: memoryMb !== null && total !== null ? Math.min(100, Math.round((memoryMb / total) * 100)) : null,
    contextUsed: c ? c.prompt_tokens + c.completion_tokens : null,
    contextMax: positive(c?.ctx_size),
    backend: backend === null ? null : backend === 'cpu' ? 'cpu' : 'gpu',
  };
}
