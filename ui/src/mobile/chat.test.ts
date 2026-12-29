import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';

type Handler = (m: unknown) => void;
let channel: { onmessage: Handler } | undefined;
let invoked: { command: string; args: Record<string, unknown> }[] = [];
let invokeResult: Promise<unknown> = Promise.resolve();

vi.mock('@tauri-apps/api/core', () => ({
  Channel: class {
    onmessage: Handler = () => undefined;
    constructor() {
      channel = this;
    }
  },
  invoke: (command: string, args: Record<string, unknown>) => {
    invoked.push({ command, args });
    return invokeResult;
  },
}));

async function load() {
  vi.stubGlobal('window', { __TAURI_INTERNALS__: {} });
  vi.resetModules();
  return import('./chat');
}

// The first import compiles the module and all it needs, which can take seconds on a cold
// disk. Done here, so it does not count towards the time limit of the first test.
beforeAll(async () => {
  await import('./chat');
}, 60_000);

beforeEach(() => {
  channel = undefined;
  invoked = [];
  invokeResult = Promise.resolve();
});

afterEach(() => vi.unstubAllGlobals());

describe('streamed chat with the computer', () => {
  it('gives every piece to the screen and ends with done', async () => {
    const { chatStream } = await load();
    const pieces: string[] = [];
    const done = chatStream([{ role: 'user', content: 'hej' }], 'm:v', (t) => pieces.push(t));
    expect(invoked[0]?.command).toBe('chat_stream');
    expect(invoked[0]?.args.model).toBe('m:v');
    channel?.onmessage({ event: 'token', text: 'Cze' });
    channel?.onmessage({ event: 'token', text: 'ść' });
    channel?.onmessage({ event: 'done' });
    await expect(done).resolves.toMatchObject({ cancelled: false });
    expect(pieces).toEqual(['Cze', 'ść']);
  });

  it('tells the screen that the model is thinking', async () => {
    const { chatStream } = await load();
    let thinking = 0;
    const done = chatStream([], null, () => undefined, () => thinking++);
    channel?.onmessage({ event: 'thinking' });
    channel?.onmessage({ event: 'done' });
    await done;
    expect(thinking).toBe(1);
  });

  it('keeps what was written when it is stopped', async () => {
    const { chatStream } = await load();
    const pieces: string[] = [];
    const done = chatStream([], null, (t) => pieces.push(t));
    channel?.onmessage({ event: 'token', text: 'a' });
    channel?.onmessage({ event: 'cancelled' });
    await expect(done).resolves.toMatchObject({ cancelled: true });
    expect(pieces).toEqual(['a']);
  });

  it('rejects with the code of an error from the computer', async () => {
    const { chatStream } = await load();
    const done = chatStream([], null, () => undefined);
    channel?.onmessage({ event: 'error', code: 'no_model', message: 'x' });
    await expect(done).rejects.toMatchObject({ code: 'no_model' });
  });

  it('rejects when the command cannot start', async () => {
    invokeResult = Promise.reject({ code: 'not_paired', message: 'not paired' });
    const { chatStream } = await load();
    await expect(chatStream([], null, () => undefined)).rejects.toMatchObject({ code: 'not_paired' });
  });

  it('runs the tools the model calls and asks again with their results', async () => {
    const { chatWithTools } = await load();
    const pieces: string[] = [];
    const ran: string[] = [];
    const tools = [{ type: 'function', function: { name: 'web_fetch' } }];
    const done = chatWithTools([{ role: 'user', content: 'hej' }], null, (t) => pieces.push(t), () => undefined, {
      tools,
      run: async (call) => {
        ran.push(call.name);
        return { content: 'strona' };
      },
    });
    expect(invoked[0]?.args.tools).toEqual(tools);
    channel?.onmessage({ event: 'token', text: 'Sprawdzam. ' });
    channel?.onmessage({ event: 'tool_call', id: 'c1', name: 'web_fetch', arguments: '{"url":"x.pl"}' });
    channel?.onmessage({ event: 'done' });
    await vi.waitFor(() => expect(invoked).toHaveLength(2));
    const turns = invoked[1]?.args.messages as { role: string; content: string; tool_call_id?: string }[];
    expect(turns.map((t) => t.role)).toEqual(['user', 'assistant', 'tool']);
    expect(turns[1]).toMatchObject({ content: 'Sprawdzam. ', tool_calls: [{ id: 'c1', function: { name: 'web_fetch' } }] });
    expect(turns[2]).toEqual({ role: 'tool', content: '{"content":"strona"}', tool_call_id: 'c1' });
    channel?.onmessage({ event: 'token', text: 'Gotowe' });
    channel?.onmessage({ event: 'done' });
    await expect(done).resolves.toEqual({ cancelled: false });
    expect(ran).toEqual(['web_fetch']);
    expect(pieces).toEqual(['Sprawdzam. ', 'Gotowe']);
  });

  it('says what the computer does before the answer', async () => {
    const { chatWithTools } = await load();
    const seen: string[] = [];
    const done = chatWithTools([], null, () => undefined, () => undefined, null, (s) => seen.push(s));
    channel?.onmessage({ event: 'status', status: 'preparing' });
    channel?.onmessage({ event: 'status', status: 'loading_model' });
    channel?.onmessage({ event: 'done' });
    await done;
    expect(seen).toEqual(['preparing', 'loading_model']);
  });

  it('does not ask again when the answer is stopped while a tool runs', async () => {
    const { chatWithTools } = await load();
    const stop = new AbortController();
    const results: unknown[] = [];
    const done = chatWithTools([], null, () => undefined, () => undefined, {
      tools: [{}],
      signal: stop.signal,
      run: async () => {
        stop.abort();
        return { error: 'stopped' };
      },
      onResult: (call, r) => results.push([call.id, r]),
    });
    channel?.onmessage({ event: 'tool_call', id: 'c1', name: 'image_create', arguments: '{}' });
    channel?.onmessage({ event: 'tool_call', id: 'c2', name: 'image_create', arguments: '{}' });
    channel?.onmessage({ event: 'done' });
    await expect(done).resolves.toEqual({ cancelled: true });
    expect(invoked).toHaveLength(1);
    expect(results).toEqual([['c1', { error: 'stopped' }]]);
  });

  it('keeps the text of an answer that ran out of room and says so', async () => {
    const { chatWithTools } = await load();
    const { describe: message } = await import('./api');
    const pieces: string[] = [];
    let ran = 0;
    const done = chatWithTools([{ role: 'user', content: 'tetris' }], null, (t) => pieces.push(t), () => undefined, {
      tools: [{ type: 'function', function: { name: 'artifact_create' } }],
      run: async () => ({ ran: ++ran }),
    });
    channel?.onmessage({ event: 'thinking' });
    channel?.onmessage({ event: 'token', text: 'Oto gra' });
    channel?.onmessage({ event: 'error', code: 'answer_cut', message: '' });
    const error = await done.catch((e: unknown) => e);
    expect(error).toMatchObject({ code: 'answer_cut' });
    expect(message(error)).not.toBe(message({ code: 'something_else' }));
    expect(pieces).toEqual(['Oto gra']);
    expect(ran).toBe(0);
    expect(invoked).toHaveLength(1);
  });

  it('asks the phone to stop the answer', async () => {
    const { chatCancel } = await load();
    await chatCancel();
    expect(invoked[0]?.command).toBe('chat_cancel');
  });
});

describe('outside the app', () => {
  it('cannot chat', async () => {
    vi.unstubAllGlobals();
    vi.resetModules();
    const { chatStream } = await import('./chat');
    await expect(chatStream([], null, () => undefined)).rejects.toMatchObject({ code: 'not_in_app' });
  });
});
