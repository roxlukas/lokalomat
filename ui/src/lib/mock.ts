/**
 * Browser-only stand-ins for desktop commands (`npm run dev:ui`), so views
 * can be designed without the Tauri shell. Never used inside the app.
 */
import catalog from '../../../catalog/models.json';
import { registeredMocks } from './edition/registry';
import { readLocal, writeLocal } from './storage';
import { AUTO_MODEL_PARAMS } from './ipc';
import type {
  DecisionAnswer,
  DecisionForm,
  EnqueueOutcome,
  Job,
  Fit,
  FitReport,
  HardwareView,
  MemoryBudget,
  ModelParams,
  ExternalInfo,
  ExternalReport,
  ModelView,
  ParamPreset,
  SpeedReport,
  StarterPick,
  StorageOptions,
  VariantView,
} from './ipc';

export const UNSUPPORTED = Symbol('unsupported');

/** The local server in the preview (ADR 0025). */
export const mockServer: import('./ipc').ServerStatus = {
  enabled: false,
  port: 47822,
  lan: false,
  running: false,
  url: null,
  lan_url: null,
  error: null,
  keys: [],
};

/**
 * Models on the server in the preview (ADR 0058): the chat model goes through a
 * 20-second loop of reading the prompt, writing and waiting, so the cards move.
 * The loops answer a program, a phone and the chat in turn (ADR 0072).
 */
function mockBoard(): import('./ipc').BoardModel[] {
  const now = (Date.now() / 1000) % 60;
  const t = now % 20;
  const from = [
    { key: 'Claude Code', client: 'program' },
    { key: 'Pixel 8a', client: 'phone' },
    { key: null, client: 'desktop' },
  ][Math.floor(now / 20)];
  const chat: import('./ipc').BoardModel = {
    slot: 'chat', id: 'qwen4-35b-a3b:ud_iq4_xs', name: 'Qwen4 35B A3B IQ4_XS', memory_mb: 22547, ctx: 131072, ngram: 'disk',
    status: 'ready', tokens: 0, tokens_per_second: null, key: null, client: null, waiting: 0, last_tokens: 512, last_tokens_per_second: 38.4,
  };
  if (t < 2) Object.assign(chat, { status: 'prompt_processing', ...from, waiting: 1 });
  else if (t < 14) {
    const tokens = Math.floor((t - 2) * 38.4);
    Object.assign(chat, { status: 'generating', ...from, tokens, tokens_per_second: tokens > 1 ? 38.4 : null });
  }
  return [chat, {
    slot: 'decision', id: 'basal-2.0-4.5b:q8_0', name: 'Basal 2.0 4.5B Q8_0', memory_mb: 5800, ctx: 16384, ngram: null,
    status: t > 16 ? 'loading' : 'ready', tokens: 0, tokens_per_second: null, key: null, client: null, waiting: 0, last_tokens: null, last_tokens_per_second: null,
  }];
}

/** Decision models look installed in the preview, so the "Decyzje" mode can be designed. */
const MOCK_INSTALLED = new Set(['basal-2.0-4.5b/q8_0', ...readLocal<string[]>('lokalsi.mock-installed', [])]);
let mockJobId = 1000;

/** A finished decision with made-up probabilities (the first answer is the most likely). */
function mockDecision(form: DecisionForm): Job {
  const answers: DecisionAnswer[] = form.questions.map((q, k) => {
    const labels = q.type === 'yes_no' ? ['yes', 'no'] : q.type === 'choice' ? q.options : q.levels;
    const raw = labels.map((_, i) => 1 / (i + 1 + k) ** 2);
    const sum = raw.reduce((a, b) => a + b, 0);
    const probabilities = labels.map((label, i) => ({ label, p: raw[i]! / sum }));
    const top = probabilities[0]!;
    return {
      id: q.id,
      label: top.label,
      probabilities,
      confidence: Math.max(0, (top.p * labels.length - 1) / (labels.length - 1)),
      ...(q.type === 'score' ? { score: probabilities.reduce((s, p, i) => s + p.p * i, 0) } : {}),
    };
  });
  const now = Math.floor(Date.now() / 1000);
  return {
    id: ++mockJobId,
    kind: 'decision',
    status: 'done',
    progress: 1,
    model_id: 'basal-2.0-4.5b',
    variant_id: 'q8_0',
    model_name: 'Basal 2.0 4.5B Q8_0',
    engine: 'llama-cpp',
    params: { questions: form.questions },
    inputs: { chars: form.state.length },
    outputs: { answers, input_tokens: 300 },
    text: form.state,
    error: null,
    created_at: now,
    started_at: now,
    finished_at: now,
    duration_ms: 420,
  };
}

const GB = 1024 ** 3;

const hardware: HardwareView = {
  profile: {
    os: 'windows',
    os_version: 'Windows 11 (browser preview)',
    arch: 'x86_64',
    cpu: { brand: 'Example CPU', physical_cores: 8, logical_cores: 16, features: ['avx2'] },
    ram_mb: 32768,
    gpus: [{ vendor: 'nvidia', name: 'Example GPU 12 GB', vram_mb: 12288, driver: null, unified: false, source: 'mock' }],
    disks: [],
    backends: ['cuda', 'vulkan', 'cpu'],
    probed_at: 0,
  },
  budget: { kind: 'gpu', main_mb: 11776, offload_mb: 28672, device: 'Example GPU 12 GB' },
};

function fitFor(estimate: number, b: MemoryBudget): FitReport {
  const headroom = b.main_mb ? (b.main_mb - estimate) / b.main_mb : -1;
  let fit: Fit = 'wont_run';
  if (estimate <= b.main_mb) fit = headroom >= 0.15 ? 'fits' : 'tight';
  else if (b.offload_mb > 0 && estimate <= b.main_mb + b.offload_mb) fit = 'offload';
  return { fit, estimate_mb: estimate, budget_mb: b.main_mb, offload_mb: b.offload_mb, headroom };
}

/** Rough stand-in for the backend speed estimate (ADR 0016), derived from the fit. */
function speedFor(fit: FitReport, modality: string): SpeedReport {
  const speed = ({ fits: 'fast', tight: 'usable', offload: 'slow', wont_run: 'too_slow' } as const)[fit.fit];
  const unit = modality === 'llm' ? 'tokens_per_second' : modality === 'image' ? 'seconds_per_image' : 'realtime';
  const values = {
    tokens_per_second: { fast: 40, usable: 10, slow: 3, too_slow: 0 },
    seconds_per_image: { fast: 12, usable: 40, slow: 150, too_slow: 0 },
    realtime: { fast: 20, usable: 4, slow: 0.8, too_slow: 0 },
  } as const;
  const value = values[unit][speed];
  return {
    speed,
    value,
    unit,
    prompt_tokens_per_s: modality === 'llm' ? value * 40 : undefined,
    device: fit.fit === 'offload' ? 'mixed' : 'gpu',
    reason: fit.fit === 'wont_run' ? 'not_enough_memory' : undefined,
  };
}

/** Like the desktop app: the free edition offers only chat and decision models (ADR 0035). */
const FREE_MODALITIES = ['llm', 'decision'];

function models(): ModelView[] {
  const budget = hardware.budget!;
  const free = registeredMocks().length === 0;
  return catalog.models.filter((m) => !free || FREE_MODALITIES.includes(m.modality)).map((m) => ({
    ...(m as unknown as Omit<ModelView, 'custom' | 'variants' | 'default_variant' | 'scores'>),
    custom: false,
    default_variant: null,
    // the benchmark is fetched by the desktop app; the browser preview behaves as if the site were down
    scores: null,
    variants: m.variants.map(
      (v): VariantView => ({
        id: v.id,
        label: v.label,
        recommended: 'recommended' in v ? Boolean(v.recommended) : false,
        size: v.files.reduce((s, f) => s + f.size, 0),
        memory_estimate_mb: v.memory_estimate_mb,
        files: v.files.length,
        fit: fitFor(v.memory_estimate_mb, budget),
        speed: speedFor(fitFor(v.memory_estimate_mb, budget), m.modality),
        supported_here: v.platforms.includes('windows-x64'),
        state: MOCK_INSTALLED.has(`${m.id}/${v.id}`) ? 'installed' : 'not_installed',
        downloaded: 0,
      }),
    ),
  }));
}

const mockHidden = new Set<string>();

/** Models as if Ollama and LM Studio were installed too (ADR 0069). */
const EXTERNAL_MOCKS: [string, string, string, number, ExternalInfo][] = [
  ['qwen3:8b', '', 'Q4_K_M · Ollama', 5.2, { source: 'ollama', problem: null }],
  ['gemma3:27b', '', 'Q4_K_M · Ollama', 17, { source: 'ollama', problem: 'unsupported' }],
  ['Qwen3-4B-Instruct-2507-Q4_K_M', 'lmstudio-community', 'Q4_K_M · LM Studio', 2.5, { source: 'lm_studio', problem: null }],
  ['Qwen3-VL-8B-MLX-4bit', 'lmstudio-community', 'LM Studio', 5.8, { source: 'lm_studio', problem: 'format' }],
];

function allExternal(): ModelView[] {
  const budget = hardware.budget!;
  return EXTERNAL_MOCKS.map(([name, publisher, label, gb, external], i) => {
    const mb = Math.round(gb * 1200);
    const usable = external.problem === null;
    return {
      id: `ext-mock-${i}`,
      name,
      publisher,
      modality: 'llm',
      engine: 'llama-cpp',
      description_pl: '',
      description_en: '',
      languages: [],
      features: ['chat'],
      license: { name: '', url: '', commercial: 'conditions', eu_allowed: true, gated: false },
      tags: [],
      custom: true,
      default_variant: null,
      scores: null,
      external,
      variants: [
        {
          id: 'file',
          label,
          recommended: true,
          size: gb * GB,
          memory_estimate_mb: mb,
          files: 1,
          fit: fitFor(mb, budget),
          speed: speedFor(fitFor(mb, budget), 'llm'),
          supported_here: true,
          state: usable ? 'installed' : 'not_installed',
          downloaded: usable ? gb * GB : 0,
        },
      ],
    } satisfies ModelView;
  });
}

const externalModels = () => allExternal().filter((m) => !mockHidden.has(m.id));

function externalReport(): ExternalReport {
  const status = (source: ExternalInfo['source'], folder: string) => {
    const own = allExternal().filter((m) => m.external?.source === source);
    const hidden = own.filter((m) => mockHidden.has(m.id)).length;
    return { source, folders: [folder], models: own.length, skipped: 1, hidden, denied: false };
  };
  return {
    changed: false,
    sources: [status('ollama', 'C:\\Users\\you\\.ollama\\models'), status('lm_studio', 'C:\\Users\\you\\.lmstudio\\models')],
  };
}

function starterPack(): StarterPick[] {
  const picks: StarterPick[] = [];
  for (const modality of ['llm', 'image', 'stt', 'tts'] as const) {
    const m = models().find((x) => x.modality === modality && x.variants.some((v) => v.fit?.fit === 'fits'));
    const v = m?.variants.find((x) => x.recommended) ?? m?.variants[0];
    if (m && v)
      picks.push({
        modality,
        model_id: m.id,
        model_name: m.name,
        variant_id: v.id,
        variant_label: v.label,
        size: v.size,
        fit: v.fit,
        speed: v.speed,
        installed: false,
      });
  }
  return picks;
}

const storage: StorageOptions = {
  current: null,
  suggested: 'C:\\Users\\you\\AppData\\Local\\Studio Lokalsi\\data',
  disks: [
    { name: 'System', mount_point: 'C:\\', total_bytes: 500 * GB, available_bytes: 60 * GB, kind: 'ssd', removable: false, suggested_dir: 'C:\\Users\\you\\AppData\\Local\\Studio Lokalsi\\data' },
    { name: 'Data', mount_point: 'D:\\', total_bytes: 2000 * GB, available_bytes: 900 * GB, kind: 'hdd', removable: false, suggested_dir: 'D:\\Studio Lokalsi' },
  ],
};

const MODEL_PARAMS_KEY = 'lokalsi.mock-model-params';

function mockModelParams(): Record<string, ModelParams> {
  return readLocal<Record<string, ModelParams>>(MODEL_PARAMS_KEY, {});
}

const PRESETS_KEY = 'lokalsi.mock-presets';
const NOTES_KEY = 'lokalsi.mock-notes';

function mockPresets(): ParamPreset[] {
  return readLocal<ParamPreset[]>(PRESETS_KEY, []);
}

export async function mockCall(command: string, args?: Record<string, unknown>): Promise<unknown> {
  // The edition's own commands (Pro) first.
  for (const handler of registeredMocks()) {
    const result = await handler(command, args);
    if (result !== UNSUPPORTED) return result;
  }
  switch (command) {
    case 'get_edition':
      return 'free';
    case 'get_hardware':
      await new Promise((r) => setTimeout(r, 600));
      return hardware;
    case 'get_storage_options':
      return storage;
    case 'list_models':
      return [...models(), ...externalModels()];
    case 'sync_external_models':
      return externalReport();
    case 'show_external_models':
      mockHidden.clear();
      return null;
    case 'remove_custom_model':
      mockHidden.add(String(args?.id));
      return null;
    case 'get_starter_pack':
      return starterPack();
    case 'list_downloads':
      return [];
    case 'download_variant': {
      const m = models().find((x) => x.id === args?.modelId);
      const v = m?.variants.find((x) => x.id === args?.variantId);
      return { kind: 'queued', files: v?.files ?? 0, bytes: v?.size ?? 0, reused: 0 } satisfies EnqueueOutcome;
    }
    case 'get_hf_token_status':
      return false;
    case 'get_benchmark_meta':
      return null;
    case 'get_engines':
      return [
        {
          id: 'llama-cpp',
          name: 'llama.cpp',
          version: 'v1.1.1',
          capabilities: ['chat'],
          license: 'MIT',
          state: 'not_installed',
          installed: null,
          update_available: false,
          builds: [{ id: 'win-cuda13', backend: 'cuda', size: 592711011, recommended: true }],
          install_progress: null,
          loaded: null,
          error: null,
          log_path: '',
        },
        ...(['whisper-cpp', 'sd-cpp'] as const).map((id) => ({
          id,
          name: id === 'whisper-cpp' ? 'whisper.cpp' : 'stable-diffusion.cpp',
          version: id === 'whisper-cpp' ? 'v1.9.5' : 'master-1088-32d516c',
          capabilities: [id === 'whisper-cpp' ? 'stt' : 'image'],
          license: 'MIT',
          state: 'not_installed',
          installed: null,
          update_available: false,
          builds: [{ id: 'win-cuda12', backend: 'cuda', size: 600_000_000, recommended: true }],
          install_progress: null,
          loaded: null,
          error: null,
          log_path: '',
        })),
        ...(['piper', 'chatterbox'] as const).map((id) => ({
          id,
          name: id === 'piper' ? 'Piper' : 'Chatterbox',
          version: '0.1.0',
          capabilities: id === 'piper' ? ['tts'] : ['tts', 'voice_cloning'],
          license: id === 'piper' ? 'GPL-3.0' : 'MIT',
          state: 'not_installed',
          installed: null,
          update_available: false,
          builds: [{ id: id === 'piper' ? 'default' : 'cu126', backend: id === 'piper' ? 'cpu' : 'cuda', size: id === 'piper' ? 125_829_120 : 4_294_967_296, recommended: true }],
          install_progress: null,
          loaded: null,
          error: null,
          log_path: '',
          kind: 'python',
          stage: null,
          disk_size: null,
        })),
        {
          id: 'ace-step',
          name: 'ACE-Step',
          version: '0.1.0',
          capabilities: ['music'],
          license: 'MIT',
          state: 'not_installed',
          installed: null,
          update_available: false,
          builds: [{ id: 'cu128', backend: 'cuda', size: 6_442_450_944, recommended: true }],
          install_progress: null,
          loaded: null,
          error: null,
          log_path: '',
          kind: 'python',
          stage: null,
          disk_size: null,
        },
      ];
    case 'list_sessions':
    case 'list_jobs':
      return [];
    case 'get_memory':
      return { budget_mb: hardware.budget?.main_mb ?? null, used_mb: 0, keep_llm: false, items: [] };
    case 'ensure_engines':
      return null;
    case 'decide':
      return mockDecision(args?.form as DecisionForm);
    case 'check_update':
      return null;
    case 'get_server':
      return mockServer;
    case 'set_server':
      mockServer.enabled = Boolean(args?.enabled);
      if (typeof args?.lan === 'boolean') mockServer.lan = args.lan;
      mockServer.running = mockServer.enabled;
      mockServer.url = mockServer.enabled ? `http://127.0.0.1:${mockServer.port}/v1` : null;
      mockServer.lan_url = mockServer.enabled && mockServer.lan ? `http://192.168.1.250:${mockServer.port}/v1` : null;
      return mockServer;
    case 'create_api_key': {
      const id = Math.random().toString(16).slice(2, 14);
      const key = { id, name: String(args?.name ?? ''), agent: null, created_at: Math.floor(Date.now() / 1000), last_used_at: null, requests: 0 };
      mockServer.keys = [key, ...mockServer.keys];
      return { key, secret: `lk-${id}.${'0'.repeat(48)}` };
    }
    case 'api_key_secret':
      return `lk-${String(args?.id)}.${'0'.repeat(48)}`;
    case 'rename_api_key': {
      const name = String(args?.name ?? '').trim();
      if (!name) throw { code: 'no_name', message: 'key name' };
      mockServer.keys = mockServer.keys.map((k) => (k.id === args?.id ? { ...k, name } : k));
      return mockServer;
    }
    case 'revoke_api_key':
      mockServer.keys = mockServer.keys.filter((k) => k.id !== args?.id);
      return mockServer;
    case 'server_board':
      return mockServer.running ? mockBoard() : [];
    case 'server_log':
      return mockServer.running
        ? [{ at: Math.floor(Date.now() / 1000), key: 'Goose', method: 'POST', path: '/v1/chat/completions', model: 'qwen3.5-4b:q4_k_m', status: 200, duration_ms: 812, stream: true }]
        : [];
    case 'get_model_params':
      return { ...AUTO_MODEL_PARAMS, ...mockModelParams()[`${String(args?.modelId)}/${String(args?.variantId)}`] };
    case 'list_param_presets':
      return mockPresets();
    case 'create_param_preset': {
      const all = mockPresets();
      const name = String(args?.name ?? '').trim();
      if (!name || all.some((p) => p.name.toLowerCase() === name.toLowerCase())) {
        throw { code: 'preset_name', message: 'name' };
      }
      const preset: ParamPreset = { id: Date.now(), name, params: { ...(args?.params as ModelParams), preset_id: null } };
      writeLocal(PRESETS_KEY, [...all, preset]);
      return preset;
    }
    case 'update_param_preset':
      writeLocal(
        PRESETS_KEY,
        mockPresets().map((p) => (p.id === args?.id ? { ...p, params: { ...(args?.params as ModelParams), preset_id: null } } : p)),
      );
      return null;
    case 'rename_param_preset':
      writeLocal(
        PRESETS_KEY,
        mockPresets().map((p) => (p.id === args?.id ? { ...p, name: String(args?.name ?? p.name).trim() } : p)),
      );
      return null;
    case 'delete_param_preset':
      writeLocal(
        PRESETS_KEY,
        mockPresets().filter((p) => p.id !== args?.id),
      );
      return null;
    case 'get_session_notes':
      return readLocal<Record<string, string>>(NOTES_KEY, {})[String(args?.sessionId)] ?? '';
    case 'set_session_notes': {
      const notes = readLocal<Record<string, string>>(NOTES_KEY, {});
      notes[String(args?.sessionId)] = String(args?.notes ?? '');
      writeLocal(NOTES_KEY, notes);
      return null;
    }
    case 'list_draft_models':
      return [{ model_id: 'qwen3.5-0.8b', variant_id: 'q8_0', name: 'Qwen3.5 0.8B Q8_0', memory_estimate_mb: 1100 }];
    case 'get_model_layers':
      return 36;
    case 'set_model_params': {
      const all = mockModelParams();
      all[`${String(args?.modelId)}/${String(args?.variantId)}`] = args?.params as ModelParams;
      writeLocal(MODEL_PARAMS_KEY, all);
      return args?.params;
    }
    case 'get_network':
      return { enabled: false, port: 47821, running: false, address: null, error: null, devices: [], pairing: null };
    default:
      return UNSUPPORTED;
  }
}
