import { describe, expect, it } from 'vitest';
import type { Message } from './ipc';
import { latestAnswer, messageStats } from './chatStats';

function msg(over: Partial<Message> = {}): Message {
  return {
    id: 1,
    session_id: 1,
    role: 'assistant',
    content: 'x',
    reasoning: '',
    model_id: null,
    variant_id: null,
    status: 'done',
    error: null,
    tokens: 120,
    tokens_per_second: 42.5,
    created_at: 100,
    finished_at: 104,
    tool_calls: [],
    ...over,
  };
}

describe('desktop chat stats (ADR 0053)', () => {
  it('takes the newest finished answer', () => {
    const list = [msg({ id: 1 }), msg({ id: 2, role: 'user' }), msg({ id: 3, status: 'running' })];
    expect(latestAnswer(list)?.id).toBe(1);
    expect(latestAnswer([])).toBeNull();
  });

  it('uses the engine timings when there are some', () => {
    const s = messageStats(
      msg({
        context: { prompt_tokens: 900, completion_tokens: 120, ctx_size: 8192, messages: 600, system: 100, tools: 200, prompt_ms: 300, prompt_tps: 3000, answer_ms: 2800, memory_mb: 6144 },
      }),
      'cuda',
      12288,
    );
    expect(s.decodeTps).toBe(42.5);
    expect(s.prefillTps).toBe(3000);
    expect(s.firstS).toBe(0.3);
    expect(s.totalS).toBeCloseTo(3.1);
    expect([s.inTokens, s.outTokens]).toEqual([900, 120]);
    expect([s.memoryGb, s.memoryPct]).toEqual([6, 50]);
    expect([s.contextUsed, s.contextMax]).toEqual([1020, 8192]);
    expect(s.backend).toBe('gpu');
  });

  it('falls back to the message times for older answers', () => {
    const s = messageStats(msg(), 'cpu');
    expect(s.totalS).toBe(4);
    expect([s.firstS, s.prefillTps, s.memoryGb, s.contextMax]).toEqual([null, null, null, null]);
    expect(s.backend).toBe('cpu');
  });
});
