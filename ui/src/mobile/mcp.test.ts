import { describe, expect, it, vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));

import { callComputerTool, mcpOpenAi, mcpSpecs, MAX_RESULT_CHARS, type RemoteTool } from './mcp';

const tool = (over: Partial<RemoteTool> = {}): RemoteTool => ({
  name: 'grafana__search',
  description: 'Search dashboards',
  parameters: {},
  ask: false,
  remote: false,
  server: 'Grafana',
  ...over,
});

describe("the computer's MCP tools on the phone", () => {
  it('describes them for both kinds of model', () => {
    expect(mcpOpenAi([tool()])).toEqual([
      { type: 'function', function: { name: 'grafana__search', description: 'Search dashboards', parameters: { type: 'object', properties: {} } } },
    ]);
    expect(JSON.parse(mcpSpecs([tool()])[0]!)).toMatchObject({ name: 'grafana__search' });
  });

  it('runs an allowed tool without asking', async () => {
    const consent = vi.fn();
    const call = vi.fn().mockResolvedValue({ text: 'ok', is_error: false });
    const r = await callComputerTool([tool()], 'grafana__search', '{"q":"cpu"}', consent, call);
    expect(r).toEqual({ result: 'ok' });
    expect(consent).not.toHaveBeenCalled();
    expect(call).toHaveBeenCalledWith('grafana__search', { q: 'cpu' });
  });

  it('asks first for an "Ask" tool and does not run it after a no', async () => {
    const call = vi.fn();
    const r = await callComputerTool([tool({ ask: true })], 'grafana__search', '{}', async () => false, call);
    expect(r).toEqual({ error: 'the user did not allow this tool' });
    expect(call).not.toHaveBeenCalled();
  });

  it('runs an "Ask" tool after a yes and cuts a long answer', async () => {
    const call = vi.fn().mockResolvedValue({ text: 'x'.repeat(MAX_RESULT_CHARS + 10), is_error: false });
    const r = await callComputerTool([tool({ ask: true })], 'grafana__search', '{}', async () => true, call);
    expect(String(r.result).length).toBe(MAX_RESULT_CHARS + 2);
  });

  it('gives the model errors instead of throwing', async () => {
    const consent = async () => true;
    expect(await callComputerTool([tool()], 'other__x', '{}', consent)).toEqual({ error: 'no tool named other__x' });
    expect(await callComputerTool([tool()], 'grafana__search', 'nie json', consent)).toEqual({ error: 'arguments must be a JSON object' });
    const failing = vi.fn().mockRejectedValue({ code: 'offline', message: 'no computer' });
    expect(await callComputerTool([tool()], 'grafana__search', '{}', consent, failing)).toEqual({ error: 'no computer', code: 'offline' });
    const toolError = vi.fn().mockResolvedValue({ text: 'bad query', is_error: true });
    expect(await callComputerTool([tool()], 'grafana__search', '{}', consent, toolError)).toEqual({ error: 'bad query' });
  });
});
