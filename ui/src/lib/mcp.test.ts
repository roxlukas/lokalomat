import { describe, expect, it } from 'vitest';
import { joinArgs, splitArgs, template } from './mcp.svelte';

describe('mcp helpers', () => {
  it('splits and joins arguments with quotes', () => {
    expect(splitArgs('-t streamable-http --address "localhost:8000"')).toEqual(['-t', 'streamable-http', '--address', 'localhost:8000']);
    expect(splitArgs('"C:\\Program Files\\x" -v')).toEqual(['C:\\Program Files\\x', '-v']);
    expect(joinArgs(['a b', 'c'])).toBe('"a b" c');
  });

  it('grafana template keeps the token secret', () => {
    const t = template('grafana-local');
    expect(t.transport.kind).toBe('stdio');
    if (t.transport.kind === 'stdio') {
      expect(t.transport.env.find((e) => e.key === 'GRAFANA_SERVICE_ACCOUNT_TOKEN')?.secret).toBe(true);
      expect(t.transport.env.find((e) => e.key === 'GRAFANA_URL')?.secret).toBe(false);
    }
  });
});
