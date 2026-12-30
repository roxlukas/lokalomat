/** MCP servers state (M2b) and form templates. */
import { EVENTS, errorMessage, ipc, onEvent, type McpServerConfig, type McpServerStatus } from './ipc';
import { logToApp } from './errors';
import { studioIpc, STUDIO_EVENTS } from './ipc.studio';

class McpStore {
  list = $state<McpServerStatus[]>([]);
  loaded = $state(false);

  enabled = $derived(this.list.filter((s) => s.config.enabled));

  async load(): Promise<void> {
    try {
      this.list = await studioIpc.mcpList();
    } catch (e) {
      logToApp('warn', `mcp_list failed: ${errorMessage(e)}`);
    } finally {
      this.loaded = true;
    }
  }

  put(status: McpServerStatus): void {
    const i = this.list.findIndex((s) => s.config.id === status.config.id);
    if (i >= 0) this.list[i] = status;
    else this.list.push(status);
  }

  async listen(): Promise<void> {
    await onEvent<McpServerStatus>(STUDIO_EVENTS.mcpChanged, (s) => this.put(s));
  }
}

export const mcp = new McpStore();

export async function initMcp(): Promise<void> {
  await mcp.listen();
  await mcp.load();
}

export type TemplateId = 'grafana-local' | 'grafana-remote' | 'custom-local' | 'custom-remote';
export const TEMPLATES: TemplateId[] = ['grafana-local', 'grafana-remote', 'custom-local', 'custom-remote'];
/** Basic mode offers only what works without technical knowledge. */
export const BASIC_TEMPLATES: TemplateId[] = ['grafana-local'];

/** `command` of servers the app downloads itself, e.g. `builtin:mcp-grafana`. */
export const BUILTIN_PREFIX = 'builtin:';

export function isBuiltin(config: McpServerConfig): boolean {
  return config.transport.kind === 'stdio' && config.transport.command.startsWith(BUILTIN_PREFIX);
}

/** Starting configs for the "Add server" form. */
export function template(id: TemplateId): McpServerConfig {
  const base = { id: 0, enabled: true, policies: {} };
  switch (id) {
    case 'grafana-local':
      return {
        ...base,
        name: 'Grafana',
        transport: {
          kind: 'stdio',
          // Installed automatically on first connect (plug and play).
          command: `${BUILTIN_PREFIX}mcp-grafana`,
          args: [],
          env: [
            { key: 'GRAFANA_URL', value: '', secret: false },
            { key: 'GRAFANA_SERVICE_ACCOUNT_TOKEN', value: '', secret: true },
          ],
          cwd: null,
        },
      };
    case 'grafana-remote':
      return {
        ...base,
        name: 'Grafana',
        transport: {
          kind: 'http',
          url: 'http://localhost:8000/mcp',
          bearer: null,
          headers: [
            { key: 'X-Grafana-URL', value: '', secret: false },
            { key: 'X-Grafana-Service-Account-Token', value: '', secret: true },
          ],
        },
      };
    case 'custom-local':
      return { ...base, name: '', transport: { kind: 'stdio', command: '', args: [], env: [], cwd: null } };
    case 'custom-remote':
      return { ...base, name: '', transport: { kind: 'http', url: '', bearer: null, headers: [] } };
  }
}

/** Splits a command-line argument string, honouring double quotes. */
export function splitArgs(text: string): string[] {
  const out: string[] = [];
  const re = /"([^"]*)"|(\S+)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text))) out.push(m[1] ?? m[2]!);
  return out;
}

export function joinArgs(args: string[]): string {
  return args.map((a) => (/\s/.test(a) ? `"${a}"` : a)).join(' ');
}
