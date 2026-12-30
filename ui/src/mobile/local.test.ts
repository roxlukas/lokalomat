import { beforeEach, describe, expect, it, vi } from 'vitest';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke, Channel: class {} }));

import { describe as say } from './api';
import { local } from './local';

describe('running an artifact on the phone', () => {
  beforeEach(() => {
    invoke.mockReset();
  });

  // What the page gets from `invoke.reject(message, code)` in the Kotlin plugin.
  const rejected = (code: string) => invoke.mockRejectedValue({ message: code, code });
  const failure = () => local.runArtifact('Gra', '<p>x</p>').then(() => undefined, (e: unknown) => e);

  it('says that the Android is too old', async () => {
    rejected('artifact_old_android');
    const e = await failure();
    expect(e).toMatchObject({ code: 'artifact_old_android' });
    expect(say(e)).toContain('Androida 11');
  });

  it('gives any other error the general text', async () => {
    rejected('artifact_run_failed');
    expect(await failure()).toMatchObject({ code: 'artifact_run_failed' });
    invoke.mockRejectedValue('jni error');
    expect(await failure()).toMatchObject({ code: 'artifact_run_failed', message: 'jni error' });
  });
});
