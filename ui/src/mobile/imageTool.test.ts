import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { JobView, Turn } from './api';
import { makeImage, pictureMaker, type ImageDeps } from './imageTool';
import { endTool, hasAnswer, settleTools, startTool } from './toolPills';
import { plainTurns } from '../lib/artifacts/artifacts';
import { chooseTools } from './local';
import { AUTO_PHONE_PARAMS } from './localParams';
import { runTool, toolSpecs } from './tools';

const job = (status: JobView['status'], extra: Partial<JobView> = {}): JobView => ({
  job_id: 7,
  kind: 'image',
  status,
  progress: null,
  error: null,
  model: 'm',
  files: [],
  answers: [],
  ...extra,
});

/** A computer whose job goes through `steps`, one per poll. */
function computer(steps: (JobView | { code: string })[]) {
  let at = 0;
  const deps = {
    start: vi.fn(async () => job('queued')),
    job: vi.fn(async () => {
      const step = steps[Math.min(at++, steps.length - 1)]!;
      if ('code' in step) throw step;
      return step;
    }),
    cancel: vi.fn(async () => undefined),
    file: vi.fn(async () => ({ content_type: 'image/png', data: 'AA==' })),
    keep: vi.fn(async () => 'a.jpg'),
  };
  return deps satisfies ImageDeps;
}

const done = job('done', { files: [{ index: 0, content_type: 'image/png' }] });
const call = { id: 'c1', name: 'image_create', arguments: '{"prompt":"a red fox"}' };

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe('a picture for the chat on the phone', () => {
  it('is made on the computer and kept with the answer', async () => {
    const deps = computer([job('loading_model'), job('running', { progress: 0.5 }), done]);
    const turn: Turn = { role: 'assistant', content: '' };
    startTool(turn, call);
    const saved = vi.fn();
    const making = pictureMaker(() => turn, new AbortController().signal, saved, deps)('a red fox', '16:9');
    await vi.advanceTimersByTimeAsync(0);
    expect(turn.tools?.[0]).toMatchObject({ state: 'running', stage: 'loading_model' });
    await vi.advanceTimersByTimeAsync(1500);
    expect(turn.tools?.[0]).toMatchObject({ stage: 'running', progress: 0.5 });
    await vi.advanceTimersByTimeAsync(1500);
    await making;
    expect(deps.start).toHaveBeenCalledWith({ prompt: 'a red fox', aspect: '16:9', model: null });
    expect(turn.images).toEqual(['a.jpg']);
    expect(saved).toHaveBeenCalledOnce();
    endTool(turn, 'c1', { status: 'created' });
    expect(turn.tools).toEqual([{ id: 'c1', name: 'image_create', state: 'done', detail: 'a red fox' }]);
  });

  it('stops the job on the computer when the user stops the answer', async () => {
    const deps = computer([job('running')]);
    const stop = new AbortController();
    const making = makeImage('x', '1:1', stop.signal, () => undefined, deps);
    const failed = expect(making).rejects.toMatchObject({ code: 'stopped' });
    await vi.advanceTimersByTimeAsync(10);
    stop.abort();
    await failed;
    expect(deps.cancel).toHaveBeenCalledWith(7);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(deps.job).toHaveBeenCalledOnce();
  });

  it('tells the model when the job fails', async () => {
    const deps = computer([job('failed', { error: 'out_of_memory' })]);
    const failed = expect(makeImage('x', '1:1', new AbortController().signal, () => undefined, deps)).rejects.toMatchObject({
      message: 'the picture could not be made (out_of_memory)',
    });
    await vi.advanceTimersByTimeAsync(0);
    await failed;
  });

  it('gives up when the computer stays away', async () => {
    const deps = computer([{ code: 'unreachable' }]);
    const failed = expect(makeImage('x', '1:1', new AbortController().signal, () => undefined, deps)).rejects.toMatchObject({ code: 'computer_away' });
    await vi.advanceTimersByTimeAsync(60_000);
    await failed;
  });

  it('makes at most four pictures in one answer and none for a closed chat', async () => {
    const deps = computer([done]);
    const full: Turn = { role: 'assistant', content: '', images: ['1', '2', '3', '4'] };
    await expect(pictureMaker(() => full, new AbortController().signal, () => undefined, deps)('x', '1:1')).rejects.toThrow('no more pictures');
    expect(deps.start).not.toHaveBeenCalled();
    const saved = vi.fn();
    await pictureMaker(() => undefined, new AbortController().signal, saved, deps)('x', '1:1');
    expect(saved).not.toHaveBeenCalled();
  });
});

describe('image_create', () => {
  const ctx = { turns: () => [], addArtifact: () => undefined };

  it('is offered only with the picture button on', () => {
    expect(chooseTools(AUTO_PHONE_PARAMS, false)).not.toContain('image_create');
    expect(chooseTools(AUTO_PHONE_PARAMS, false, false, true)).toContain('image_create');
    expect(chooseTools(AUTO_PHONE_PARAMS, false, true, true)).toEqual([]);
    expect(JSON.parse(toolSpecs(['image_create'])[0]!)).toMatchObject({ name: 'image_create' });
  });

  it('checks the arguments and gives failures to the model', async () => {
    const makeImage = vi.fn(async () => undefined);
    expect(await runTool('image_create', '{"prompt":" a fox ","aspect":"wide"}', { ...ctx, makeImage })).toMatchObject({ status: 'created' });
    expect(makeImage).toHaveBeenCalledWith('a fox', '1:1');
    expect(await runTool('image_create', '{}', { ...ctx, makeImage })).toEqual({ error: 'prompt is empty' });
    expect(await runTool('image_create', '{"prompt":"x"}', ctx)).toHaveProperty('error');
    const away = async () => Promise.reject({ code: 'computer_away', message: 'the computer cannot be reached' });
    expect(await runTool('image_create', '{"prompt":"x"}', { ...ctx, makeImage: away })).toEqual({ error: 'the computer cannot be reached' });
  });
});

describe('answers with tools', () => {
  it('stay in the chat without any text and tell the model what was made', () => {
    const turn: Turn = { role: 'assistant', content: '' };
    expect(hasAnswer(turn)).toBe(false);
    startTool(turn, call);
    expect(hasAnswer(turn)).toBe(true);
    endTool(turn, 'c1', { status: 'created' });
    expect(plainTurns([turn])).toEqual([{ role: 'assistant', content: '[IMG: a red fox]' }]);
    expect(plainTurns([{ ...turn, content: 'Proszę.' }])[0]?.content).toBe('Proszę.\n\n[IMG: a red fox]');
  });

  it('do not keep a tool running for ever', () => {
    const turn: Turn = { role: 'assistant', content: '' };
    startTool(turn, call);
    settleTools(turn);
    expect(turn.tools?.[0]?.state).toBe('error');
    expect(plainTurns([turn])[0]?.content).toBe('[image_create]');
  });
});
