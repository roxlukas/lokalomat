import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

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
    await expect(done).resolves.toEqual({ cancelled: false });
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
    await expect(done).resolves.toEqual({ cancelled: true });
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
