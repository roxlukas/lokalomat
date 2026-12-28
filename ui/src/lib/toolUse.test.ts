import { describe, expect, it } from 'vitest';
import en from '../../locales/en.json';
import { fromRecord, messagePhase, pillText, toolDetail, type ToolUse } from './toolUse';
import type { ToolCallRecord } from './ipc';

const record = (extra: Partial<ToolCallRecord>): ToolCallRecord => ({
  id: 'c1',
  function_name: 'image_create',
  server_name: 'Lubito',
  tool: 'image_create',
  remote: false,
  arguments: '{"prompt":"a fox"}',
  status: 'running',
  result: null,
  duration_ms: null,
  ...extra,
});

/** Every key a pill can ask for must have a text. */
function text(key: string): unknown {
  return key.split('.').reduce<unknown>((o, k) => (o as Record<string, unknown> | undefined)?.[k], en);
}

describe('tool pills', () => {
  it('show what a picture waits for, then its progress', () => {
    const pill = (extra: Partial<ToolCallRecord>) => pillText(fromRecord(record(extra)));
    expect(pill({}).key).toBe('chat.tool.image_create.running');
    expect(pill({ stage: 'preparing' }).key).toBe('chat.tool.image_create.preparing');
    expect(pill({ stage: 'loading_model' }).key).toBe('chat.tool.image_create.loading_model');
    expect(pill({ stage: 'running', progress: 0.42 })).toEqual({ key: 'chat.tool.image_create.progress', params: { percent: 42 } });
    // The stage of a finished call no longer matters.
    expect(pill({ status: 'done', stage: 'running', progress: 0.9 }).key).toBe('chat.tool.image_create.done');
    expect(pill({ status: 'error' }).key).toBe('chat.tool.image_create.error');
  });

  it('show the host of a page and the name of a tool of the computer', () => {
    const page: ToolUse = { id: '1', name: 'web_fetch', state: 'done', detail: 'https://example.com/a?b=c' };
    expect(pillText(page).params).toEqual({ host: 'example.com' });
    const mcp: ToolUse = { id: '2', name: 'grafana__query', state: 'running', detail: toolDetail('grafana__query', '{}') };
    expect(pillText(mcp)).toEqual({ key: 'chat.tool.other.running', params: { name: 'grafana · query' } });
  });

  it('survive arguments that are not JSON', () => {
    expect(toolDetail('web_fetch', '{"url":')).toBe('');
    expect(toolDetail('web_fetch', 'null')).toBe('');
    expect(toolDetail('artifact_create', '{"title":"x"}')).toBe('');
  });

  it('have a text for every state', () => {
    for (const name of ['web_fetch', 'artifact_create', 'artifact_edit', 'image_create', 'x__y'])
      for (const state of ['running', 'done', 'error'] as const) expect(text(pillText({ id: '1', name, state }).key), `${name} ${state}`).toBeTypeOf('string');
    for (const stage of ['queued', 'preparing', 'loading_model', 'running'] as const)
      expect(text(pillText({ id: '1', name: 'image_create', state: 'running', stage }).key), stage).toBeTypeOf('string');
    for (const p of ['queued', 'preparing', 'loading_model', 'thinking', 'reading', 'waiting']) expect(text(`chat.phase.${p}`), p).toBeTypeOf('string');
  });
});

describe('the status pill on the computer', () => {
  it('follows the message until text comes', () => {
    expect(messagePhase({ status: 'preparing', content: '' })).toBe('preparing');
    expect(messagePhase({ status: 'loading_model', content: '' })).toBe('loading_model');
    expect(messagePhase({ status: 'running', content: '' })).toBe('thinking');
    expect(messagePhase({ status: 'running', content: 'Hej' })).toBeNull();
    expect(messagePhase({ status: 'done', content: '' })).toBeNull();
  });

  it('comes back when the chat model loads again after a picture', () => {
    expect(messagePhase({ status: 'loading_model', content: 'Oto obraz', tool_calls: [record({ status: 'done' })] })).toBe('loading_model');
  });

  it('leaves the word to the pill of a running tool', () => {
    expect(messagePhase({ status: 'running', content: '', tool_calls: [record({})] })).toBeNull();
    expect(messagePhase({ status: 'running', content: '', tool_calls: [record({ status: 'done' })] })).toBe('thinking');
  });
});
