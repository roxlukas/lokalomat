/** Browser-only stand-ins for the media, MCP, agent and automation commands (`npm run dev:ui`). Never used inside the app. */
import agentsCatalog from '../../../catalog/agents.json';
import { UNSUPPORTED, mockServer } from './mock';
import { readLocal } from './storage';
import { inputSockets, layout, outputSocket, type Automation, type GraphNode, type NodeKind } from './automation';

/** The built-in templates as chains (`lokalsi_core::pipelines::templates("pl")`), made graphs by `mockGraph`. */
const MOCK_TEMPLATES = [
  {
    id: null,
    name: 'Nagranie → napisy → streszczenie',
    template: 'summary',
    steps: [
      { mode: 'transcribe', language: 'auto' },
      { mode: 'chat', prompt: 'Streść poniższe nagranie w kilku punktach, po polsku. Napisz tylko streszczenie.\n\n{{input}}' },
    ],
  },
  {
    id: null,
    name: 'Nagranie → tłumaczenie → lektor',
    template: 'voiceover',
    steps: [
      { mode: 'transcribe', language: 'auto' },
      { mode: 'chat', prompt: 'Przetłumacz poniższy tekst na język angielski. Odpowiedz wyłącznie tłumaczeniem, bez komentarzy.\n\n{{input}}' },
      { mode: 'speak', language: 'en' },
    ],
  },
  {
    id: null,
    name: 'Tekst → ilustracja + narracja',
    template: 'illustration',
    steps: [
      { mode: 'chat', prompt: 'Napisz jedno zdanie po angielsku opisujące ilustrację do poniższego tekstu.\n\n{{input}}' },
      { mode: 'image', aspect: '16:9' },
      { mode: 'chat', from: 0, prompt: 'Napisz krótką narrację do przeczytania przez lektora.\n\n{{input}}' },
      { mode: 'speak', language: 'pl' },
    ],
  },
  {
    id: null,
    name: 'Wiadomość głosowa → temat',
    template: 'topic',
    steps: [
      { mode: 'transcribe', language: 'auto' },
      {
        mode: 'decide',
        question: {
          id: 'topic',
          instructions: 'Czego dotyczy ta wiadomość?',
          type: 'choice',
          options: ['praca', 'rodzina i znajomi', 'zakupy', 'zdrowie', 'sprawy urzędowe', 'inne'],
        },
      },
    ],
  },
];

type MockStep = { mode: string; from?: number; [k: string]: unknown };

/** A template as a graph (`lokalsi_automations::from_pipeline`, without gates). */
function mockGraph(t: (typeof MOCK_TEMPLATES)[number]): Automation {
  const steps = t.steps as MockStep[];
  const first = steps[0]!.mode === 'transcribe' ? 'input_audio' : 'input_text';
  const nodes: GraphNode[] = [{ id: 'in', kind: first, label: null, pos: { x: 0, y: 0 }, params: {} }];
  const wires: Automation['graph']['wires'] = [];
  steps.forEach((step, i) => {
    const { mode, from, ...params } = step;
    const node: GraphNode = { id: `s${i + 1}`, kind: mode as NodeKind, label: null, pos: { x: 0, y: 0 }, params };
    const src = from ?? i;
    const srcNode = src === 0 ? nodes[0]! : nodes.find((n) => n.id === `s${src}`)!;
    wires.push({
      from: { node: srcNode.id, socket: outputSocket(srcNode.kind)!.name },
      to: { node: node.id, socket: inputSockets(node)[0]!.name },
    });
    nodes.push(node);
  });
  return { id: null, name: t.name, template: t.template, graph: layout({ version: 1, nodes, wires }) };
}

/** Automations saved in the preview. */
let mockAutomations: Automation[] = [];

/** MCP programs in the preview (ADR 0034). */
let mockMcpClients: import('./ipc').McpClient[] = [
  { key_id: 'demo', key_name: 'Laptop', name: 'claude-code', version: '2.1.0', allowed_at: Math.floor(Date.now() / 1000) - 86_400, last_seen_at: Math.floor(Date.now() / 1000) - 600 },
];

const mockVoice = {
  id: 1,
  name: 'Lektor (próbka)',
  language: 'pl',
  model_id: 'chatterbox-multilingual',
  sample_file: 'voice-1-ab.wav',
  sample_ms: 20_000,
  quality: { level: 'good', issues: [], duration_ms: 20_000, peak_db: -3, speech_db: -16, noise_db: -62, clipped: 0 },
  consent_text: 'To mój głos albo mam zgodę tej osoby.',
  consent_at: 1_794_472_677,
  source: 'recording',
  created_at: 1_794_472_677,
  updated_at: 1_794_472_677,
  sample_path: '/voices/voice-1-ab.wav',
  sample_exists: true,
};

export async function studioMockCall(command: string, args?: Record<string, unknown>): Promise<unknown> {
  switch (command) {
    case 'list_voices':
      return [mockVoice];
    case 'inspect_sample':
      return {
        path: String(args?.path ?? ''),
        duration_ms: 23_500,
        sample_rate: 22_050,
        peaks: Array.from({ length: 800 }, (_, i) => (i % 40 < 26 ? 0.25 + 0.5 * Math.abs(Math.sin(i / 7)) : 0.02)),
        quality: mockVoice.quality,
      };
    case 'sample_quality':
      return { ...mockVoice.quality, issues: ['noisy'], level: 'fair' };
    case 'mcp_list':
      return [];
    case 'list_automation_runs':
      return [];
    case 'automation_templates':
      return MOCK_TEMPLATES.map(mockGraph);
    case 'list_automations':
      return mockAutomations;
    case 'save_automation': {
      const a = structuredClone(args?.automation as Automation);
      if (a.id == null) a.id = Math.max(0, ...mockAutomations.map((x) => x.id ?? 0)) + 1;
      mockAutomations = [a, ...mockAutomations.filter((x) => x.id !== a.id)];
      return a;
    }
    case 'delete_automation':
      mockAutomations = mockAutomations.filter((x) => x.id !== args?.id);
      return true;
    case 'list_agents':
      return (agentsCatalog.agents as unknown as Omit<import('./ipc').AgentView, 'status'>[]).map((a) => ({
        ...a,
        status: { id: a.id, installed: a.id === 'goose', version: a.id === 'goose' ? '1.59.2' : null, installing: false, progress: null, error: null },
      }));
    case 'mcp_consents_pending':
      // `localStorage['lokalsi.demo-consent'] = '1'` shows the question in the preview and in tests.
      return String(readLocal<unknown>('lokalsi.demo-consent', '')) === '1'
        ? [{ id: 'demo', client: 'claude-code', version: '2.1.0', key_name: 'Laptop' }]
        : [];
    case 'answer_mcp_consent':
    case 'add_to_claude_code':
      return null;
    case 'list_mcp_clients':
      return mockMcpClients;
    case 'revoke_mcp_client':
      mockMcpClients = mockMcpClients.filter((c) => !(c.key_id === args?.keyId && c.name === args?.name));
      return mockMcpClients;
    case 'mcp_setup': {
      const key = mockServer.keys.find((k) => k.id === args?.keyId);
      const secret = `lk-${String(args?.keyId)}.${'0'.repeat(48)}`;
      const url = `http://127.0.0.1:${mockServer.port}/mcp`;
      return {
        url,
        key_name: key?.name ?? '',
        claude_found: true,
        bridge_path: null,
        http_command: `claude mcp add --transport http lokalomat ${url} --header "Authorization: Bearer ${secret}"`,
        stdio_command: null,
        http_json: JSON.stringify({ mcpServers: { lokalomat: { type: 'http', url, headers: { Authorization: `Bearer ${secret}` } } } }, null, 2),
        stdio_json: null,
      };
    }
    default:
      return UNSUPPORTED;
  }
}
